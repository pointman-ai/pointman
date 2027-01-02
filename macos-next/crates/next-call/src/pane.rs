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
//! Shares (call-video.md): what's shared is on the stage above the faces, the one picked by ] large; yours is a card
//! saying everyone sees it, with Stop Sharing, and the red Sharing pill is in the status line while any is on. Share…
//! offers the screen or a window (S) and the camera (C), each saying what happens first, as Swift's first-use alerts do.
//!
//! Not here yet: what's shown drawn as its blocks (its words, with their markdown, for now), a video pane's share, your camera's own
//! preview (a card for now).
//!
//! Node ids 300_000 to 309_999.

use next_actions::hints::Hints;
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use gpui::{
    AnyElement, App, Context, Entity, EventEmitter, FocusHandle, Focusable, FontWeight, ImageSource, IntoElement, KeyDownEvent, ObjectFit, Render,
    RenderImage, SharedString, Window, div, img, prelude::*,
};
use next_actions::{Keys, Outcome, Stroke};
use next_board::call_room::{FeedNow, PathState, RoomMember, RoomShare, ShareKind, Shown};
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
/// the status line's dot
const A_DOT: u64 = 300_009;
const A_STAGE: u64 = 300_020;
const A_PILL: u64 = 300_021;
const A_SHARE_MENU: u64 = 300_022;
const A_EXPLAIN: u64 = 300_023;
const A_STAGE_STOP: u64 = 300_024;
/// the header's Transcribed tag
const A_BADGE: u64 = 300_025;
/// the room left on Live's line, before Transcribed: where the Sharing pill would go (VEL-119)
const A_ROOM: u64 = 300_026;
/// the words on your own share's card on the stage ("Everyone in the call sees …")
const A_SEES: u64 = 300_027;
/// a share on the stage: + its place (the large one first)
const A_SHARE0: u64 = 300_030;
const SHARES: usize = 16;
/// the controls, in `CONTROLS`' order
const A_CONTROL0: u64 = 300_010;
/// a face: + its place
const A_FACE0: u64 = 300_100;
/// a busy face's words ("Busy: finishing a run"): + the face's place
const A_BUSY0: u64 = 300_200;
/// a caption: + its place among those shown
const A_CAPTION0: u64 = 300_300;
/// an invite picker's row: + its place
const A_INVITE0: u64 = 300_600;
/// a face's name: + the face's place
const A_NAME0: u64 = 300_800;
const A_END: u64 = 310_000;
const FACES: usize = 100;
const CAPTIONS: usize = 200;
const INVITES: usize = 200;

/// keys.toml's place for these keys
pub const PLACE: &str = "call";
/// the `call.*` actions this panel does (share's are piece 8's)
pub const RUNS: [&str; 12] = [
    "call.mute",
    "call.hand",
    "call.leave",
    "call.end",
    "call.invite",
    "call.next_face",
    "call.previous_face",
    "call.force_invite",
    "call.share_screen",
    "call.share_camera",
    "call.stop_sharing",
    "call.next_share",
];

/// How often it looks at the call again: the faces' rings and the captions come this often, the clock each second.
const LOOK: Duration = Duration::from_millis(150);

// ---- Swift's words (PaneCallView.swift)

pub const NOT_JOINED_TITLE: &str = "Not in this call here";
pub const NOT_JOINED_NOTE: &str = "A call opens only when you start or join it on this device.";
pub const NO_CAPTIONS: &str = "Captions show here as people talk.";
pub const NOBODY_TO_INVITE: &str = "Every agent here is in the call or asked already.";
pub const INVITE_TITLE: &str = "Invite an agent";
pub const FORCE_NOTE: &str = "Its run stops as your Stop would, and its channel says why. It joins as soon as the run has ended.";
pub const TRANSCRIBED_HELP: &str = "Its words are kept in the channel when it ends. No sound is kept.";

pub const SHARE_TITLE: &str = "Share in the call";
pub const SHARE_SCREEN: &str = "Screen or Window…";
pub const SHARE_CAMERA: &str = "Camera";
pub const SHARE_NOTE: &str = "Everyone in the call sees what you share, and so do its agents. Nothing is kept.";
pub const WAITING_PICTURE: &str = "Waiting for the picture…";
/// what Share asks first (CallScreenShare.swift's alerts), the screen's and the camera's
pub const EXPLAIN_SCREEN: (&str, &str) = (
    "Share your screen or a window",
    "macOS shows its picker next: choose one display or one window. Everyone in the call sees it, and so do its agents, while the red Sharing pill is on. Nothing is recorded or kept. If macOS asks to let Pointman record the screen, that's for this.",
);
pub const EXPLAIN_CAMERA: (&str, &str) = (
    "Share your camera",
    "macOS asks next whether Pointman may use the camera. Everyone in the call sees it, and so do its agents, while the red Sharing pill is on. Nothing is recorded or kept.",
);
/// each is said once a run, the first time it's picked
static TOLD_SCREEN: AtomicBool = AtomicBool::new(false);
static TOLD_CAMERA: AtomicBool = AtomicBool::new(false);

/// "Everyone in the call sees Display 1": your own share on the stage
pub fn sees(title: &str) -> String {
    if title.is_empty() { "Everyone in the call sees it".into() } else { format!("Everyone in the call sees {title}") }
}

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
    /// their picture on this Mac; None: their initials
    pub picture: Option<std::path::PathBuf>,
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
    /// the pictures of those the call names and yours, by handle (calls::pictures)
    pub pictures: HashMap<String, std::path::PathBuf>,
}

impl Look {
    /// Read from the board, for `call`.
    pub fn of(board: &SharedBoard, call: &str) -> (Look, Option<Arc<dyn CallFeed>>) {
        let b = board.borrow();
        let store = b.calls().unwrap_or_default();
        let feed = b.call_feed(call);
        let (me, members) = (b.me(), b.members());
        let pictures = store.call(call).map(|c| calls::pictures(&*b, c, &members, &me)).unwrap_or_default();
        let look = Look { call: store.call(call).cloned(), feed: feed.as_ref().map(|f| f.now()), me, members, pictures, store };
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
            out.push(Face { handle: self.me.clone(), name: "You".into(), me: true, agent: false, speaking: false, hand, muted, busy: None, picture: self.pictures.get(&self.me).cloned() });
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
                picture: self.pictures.get(&m.handle).cloned(),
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
                out.push(Face { name: self.name(&handle), picture: self.pictures.get(&handle).cloned(), handle, me: false, agent: true, speaking: false, hand: false, muted: false, busy: Some(Busy { agent, words, forceable }) });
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

/// A shown text's markdown as words, its bold, italic, code and links drawn as a post's are (next-posts' md and text),
/// so "**Round-u**" reads as Round-u in bold.
fn shown_text(src: &str, me: &str, p: &Palette) -> gpui::StyledText {
    let inl = next_posts::md::inline(src);
    let runs = next_posts::text::runs(&inl, &next_posts::text::Base::new(p), p, me);
    gpui::StyledText::new(inl.text).with_runs(runs)
}

/// "You showed", "Velocity is showing"
pub fn shown_by(look: &Look, s: &Shown) -> String {
    match s.handle.as_deref() {
        Some(h) if h == look.me => "You showed".into(),
        Some(h) => format!("{} is showing", look.name(h)),
        None => "Shown".into(),
    }
}

/// A share's caption on the stage (PaneCallStage.swift): "Your camera", "James's screen · Display 1", "Loupe's video ·
/// Kitchen camera".
pub fn share_caption(look: &Look, s: &RoomShare) -> String {
    let owner = if s.handle == look.me { "Your".to_string() } else { format!("{}'s", look.name(&s.handle)) };
    let what = match s.kind {
        ShareKind::Camera => return format!("{owner} camera"),
        ShareKind::Screen => "screen",
        ShareKind::Pane => "video",
    };
    if s.title.is_empty() { format!("{owner} {what}") } else { format!("{owner} {what} · {}", s.title) }
}

/// The share drawn large: the one picked by ] while it's on, else the newest.
pub fn on_stage<'a>(shares: &'a [RoomShare], picked: Option<&str>) -> Option<&'a RoomShare> {
    picked.and_then(|id| shares.iter().find(|s| s.id == id)).or_else(|| shares.last())
}

/// ]: the next share large, round the end; None with fewer than two.
pub fn next_share(shares: &[RoomShare], picked: Option<&str>) -> Option<String> {
    if shares.len() < 2 {
        return None;
    }
    let now = on_stage(shares, picked)?;
    let i = shares.iter().position(|s| s.id == now.id)?;
    Some(shares[(i + 1) % shares.len()].id.clone())
}

/// A control under the call.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Control {
    Mute,
    Hand,
    Share,
    StopSharing,
    Invite,
    Leave,
    End,
}

const CONTROLS: [Control; 7] = [Control::Mute, Control::Hand, Control::Share, Control::StopSharing, Control::Invite, Control::Leave, Control::End];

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
            Control::Share => ("Share…", "rectangle.on.rectangle", "call-share", "call.share_screen"),
            Control::StopSharing => ("Stop Sharing", "stop.circle", "call-stop-sharing", "call.stop_sharing"),
            Control::Invite => ("Invite", "person.badge.plus", "call-invite", "call.invite"),
            Control::Leave if ended => ("Close", "xmark", "call-close", "call.leave"),
            Control::Leave => ("Leave", "phone.down.fill", "call-leave", "call.leave"),
            Control::End => ("End for All", "phone.down.circle", "call-end", "call.end"),
        }
    }

    /// shown now: once it has ended, only Close; Stop Sharing while you share
    fn shown(self, look: &Look) -> bool {
        match self {
            Control::Leave => true,
            Control::StopSharing => look.phase() != Phase::Ended && !look.store.my_shares().is_empty(),
            _ => look.phase() != Phase::Ended,
        }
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
    /// Share…'s menu is open
    pub share_menu: bool,
    /// what Share asks first is up, for this kind
    pub explaining: Option<ShareKind>,
    /// the share picked by ] to show large, by id
    pub staged: Option<String>,
    /// the status line drew as one row last frame (status_one_row), not with the Sharing pill under it
    status_one_row: bool,
    /// the faces to a row beside the share last frame (stage_across), kept while a tile isn't measured yet
    stage_across: usize,
    /// each share's newest picture as drawn, by its `no`: the picture's seq and its image
    pictures: RefCell<HashMap<u16, (u64, Arc<RenderImage>)>>,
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
        CallView {
            board,
            call,
            keys,
            focus: cx.focus_handle(),
            rects: Rects::default(),
            picked: None,
            inviting: false,
            asking: None,
            said: None,
            share_menu: false,
            explaining: None,
            staged: None,
            status_one_row: true,
            stage_across: 1,
            pictures: RefCell::default(),
            now: None,
            seen: (0, 0, 0),
            _look: look,
        }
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

    /// Share…'s menu, open or shut.
    pub fn toggle_share_menu(&mut self, cx: &mut Context<Self>) {
        if !self.look().live() {
            return;
        }
        self.share_menu = !self.share_menu;
        cx.notify();
    }

    /// A screen or the camera, picked: said first the first time in a run, then shared.
    pub fn share(&mut self, kind: ShareKind, cx: &mut Context<Self>) {
        self.share_menu = false;
        if !self.look().live() {
            return;
        }
        let told = match kind {
            ShareKind::Camera => &TOLD_CAMERA,
            _ => &TOLD_SCREEN,
        };
        if told.load(Ordering::Relaxed) {
            self.share_now(kind, cx);
        } else {
            self.explaining = Some(kind);
            cx.notify();
        }
    }

    /// What Share says first, answered: Continue shares, Cancel doesn't.
    pub fn answer_explain(&mut self, go: bool, cx: &mut Context<Self>) {
        let Some(kind) = self.explaining.take() else { return };
        if go {
            match kind {
                ShareKind::Camera => TOLD_CAMERA.store(true, Ordering::Relaxed),
                _ => TOLD_SCREEN.store(true, Ordering::Relaxed),
            }
            self.share_now(kind, cx);
        }
        cx.notify();
    }

    fn share_now(&mut self, kind: ShareKind, cx: &mut Context<Self>) {
        let done = match kind {
            ShareKind::Camera => self.board.borrow_mut().share_camera(),
            _ => self.board.borrow_mut().share_screen(),
        };
        if let Err(e) = done {
            self.say(e, cx);
        }
        cx.notify();
    }

    /// Stop Sharing: every one of yours, at once.
    pub fn stop_sharing(&mut self, cx: &mut Context<Self>) {
        self.board.borrow_mut().stop_sharing();
        cx.notify();
    }

    /// ]: the next share large.
    pub fn next_share(&mut self, cx: &mut Context<Self>) {
        let shares = self.look().feed.map(|f| f.room.shares().to_vec()).unwrap_or_default();
        if let Some(id) = next_share(&shares, self.staged.as_deref()) {
            self.staged = Some(id);
            cx.notify();
        }
    }

    /// keys.toml's `call.*` it does. False: not one of its own, or a question's open.
    pub fn run(&mut self, id: &str, _window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.asking.is_some() || self.explaining.is_some() {
            return false;
        }
        match id {
            "call.share_screen" => self.share(ShareKind::Screen, cx),
            "call.share_camera" => self.share(ShareKind::Camera, cx),
            "call.stop_sharing" if !self.look().store.my_shares().is_empty() => self.stop_sharing(cx),
            "call.next_share" => self.next_share(cx),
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
        // what Share says first: ↩ Continue, Esc Cancel
        if self.explaining.is_some() {
            match e.keystroke.key.as_str() {
                "enter" => self.answer_explain(true, cx),
                "escape" => self.answer_explain(false, cx),
                _ => return,
            }
            cx.stop_propagation();
            return;
        }
        if (self.inviting || self.share_menu) && e.keystroke.key == "escape" {
            self.inviting = false;
            self.share_menu = false;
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

impl CallView {
    /// The keys that work here now, for the window's hints bar (MB-1254).
    pub fn key_hints<'k>(&self, keys: &'k Keys) -> Hints<'k> {
        let h = Hints::new("Call", keys);
        if self.asking.is_some() {
            return h.key_said(&["enter"], "Force invite").key(&["escape"], "Cancel");
        }
        if self.explaining.is_some() {
            return h.key(&["enter"], "Continue").key(&["escape"], "Cancel");
        }
        if self.inviting || self.share_menu {
            return h.key(&["escape"], "Close");
        }
        let look = self.look();
        if !look.live() {
            return h;
        }
        let (muted, hand) = look.feed.as_ref().map(|f| (f.muted, f.hand)).unwrap_or_default();
        let (faces, sharing) = (look.faces(), !look.store.my_shares().is_empty());
        h.act(&["call.mute"], if muted { "Unmute" } else { "Mute" })
            .act(&["call.hand"], if hand { "Lower hand" } else { "Raise hand" })
            .when(sharing, |h| h.act(&["call.stop_sharing"], "Stop sharing"))
            .when(!sharing, |h| h.act(&["call.share_screen"], "Share screen"))
            .act(&["call.invite"], "Invite")
            .when(force_target(&faces, self.picked.as_deref()).is_ok(), |h| h.act_said(&["call.force_invite"], "Force invite"))
            .when(faces.len() > 1, |h| h.act(&["call.next_face", "call.previous_face"], "Face"))
            .act_said(&["call.end"], "End for everyone")
    }
}

/// Whether a key is the panel's own while it has the keys, so the window lets it through: one of the `call.*` it does
/// (as you've set them), or ↩ and Esc while it asks.
pub fn owns(ks: &gpui::Keystroke, v: &CallView, window: &Window, cx: &App) -> bool {
    if !v.has_keys(window, cx) {
        return false;
    }
    let asks = v.asking.is_some() || v.explaining.is_some();
    if (asks || v.inviting || v.share_menu) && (ks.key == "escape" || (asks && ks.key == "enter")) {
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

/// Where the stage goes and how tall it is (CallStageFit.swift, which the Mac shares with the iPad and the iPhone): the
/// faces beside the share in a panel 520 wide or more, in a row under it in a narrower one; in a wide short one, the
/// stage the whole height and the captions beside it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StageFit {
    /// the faces (and the other shares) in a column beside the share, not in rows under it
    pub beside: bool,
    /// the stage's height, its faces and other shares included
    pub height: f32,
    /// the captions and what's shown in a column beside the stage, not under it
    pub captions_beside: bool,
}

/// under the share: the other shares' row and the faces' row, with their gaps (CallStageFit.belowRows)
const BELOW_ROWS: f32 = 63. + 64. + 2. * 8.;
/// beside the share: the column of other shares and faces (CallStageFit.besideColumn)
const BESIDE_COLUMN: f32 = 132.;
/// the status line, the controls and the gaps around the stage (CallStageFit.around)
const AROUND: f32 = 150.;
/// what the captions keep under the stage, at least (CallStageFit.captions)
const CAPTIONS_LEAST: f32 = 120.;
/// the captions' column beside a stage the whole height (CallStageFit.captionsWidth)
const CAPTIONS_WIDTH: f32 = 280.;
/// a face on the stage (PaneCallStage.swift's `CallFace(size: 40)`)
const STAGE_FACE: f32 = 40.;
/// a face's tile on the stage: as wide as a full face's (68 + 24), so its name stays whole and the faces wrap as the
/// full stage's do, three to a row in a narrow panel (loupe, VEL-119)
const STAGE_TILE: f32 = 68. + 24.;
/// from this wide, what's shown sits beside the captions, not under them (PaneCallView.swift's `wide`)
const SHOWN_BESIDE: f32 = 640.;

/// The stage in a call view `w` by `h` points, for a share whose picture is `aspect` wide to 1 high (None: no picture
/// yet), as CallStageFit.fit.
pub fn stage_fit(w: f32, h: f32, aspect: Option<f32>) -> StageFit {
    let room = (h - AROUND).max(160.);
    if h < 480. && w >= 560. {
        return StageFit { beside: true, height: room, captions_beside: true };
    }
    let aspect = aspect.filter(|a| *a > 0.);
    if w >= 520. {
        let most = (room - CAPTIONS_LEAST).min((h * 0.58).max(200.));
        let height = match aspect {
            None => most,
            Some(a) => most.min((w - 2. * 16. - BESIDE_COLUMN - 12.) / a).max(200.),
        };
        return StageFit { beside: true, height, captions_beside: false };
    }
    let most = (room - CAPTIONS_LEAST).min(h * 0.68).max(220.);
    let height = match aspect {
        None => most.min(h * 0.6).max(220.),
        Some(a) => most.min((w - 2. * 16.) / a + BELOW_ROWS).max(220.),
    };
    StageFit { beside: false, height, captions_beside: false }
}

/// a small share (share_el's 112 by 63) with its caption line under it
const SMALL_SHARE: f32 = 63. + 16. + Space::XXS;
/// a small share's height and its gap: what the large share keeps at least when the faces under it need the room
/// (VEL-119)
const SHARE_LEAST: f32 = SMALL_SHARE + Space::S;
/// the large share's least width beside the faces: what it keeps before they take a second column (loupe, VEL-127)
const SHARE_NARROWEST: f32 = 160.;

/// How tall the faces under the share may be, in a stage `height` tall (with the other shares' row or not): half the
/// stage, or more while the large share keeps a small one's height.
fn faces_most(height: f32, others: bool) -> f32 {
    let others = if others { 63. + Space::S } else { 0. };
    (height - SHARE_LEAST - others).max(height * 0.5)
}

/// The column beside the share with the faces `across` to a row: Swift's 132 for one, else the tiles and their gaps.
fn column_w(across: usize) -> f32 {
    match across {
        0 | 1 => BESIDE_COLUMN,
        n => n as f32 * STAGE_TILE + (n - 1) as f32 * Space::M,
    }
}

/// How many faces to a row in the column beside the share (loupe, VEL-127), in a stage `w` by `h`, with `others` small
/// shares above the faces and each face's tile `tiles` tall, in order: one while they all fit the height, as Swift's
/// column; else more, two across and up, until they fit, while the share keeps `SHARE_NARROWEST`. Past that the faces
/// give way, never the share: the most it leaves room for, and the column scrolls. No tile measured yet: one.
fn stage_across(w: f32, h: f32, tiles: &[f32], others: usize) -> usize {
    let above = others as f32 * (SMALL_SHARE + Space::M);
    let tall = |n: usize| above + tiles.chunks(n).map(|row| row.iter().copied().fold(0., f32::max) + Space::M).sum::<f32>() - Space::M;
    let mut n = 1;
    while n < tiles.len() && tall(n) > h + 0.5 && w - Space::M - column_w(n + 1) >= SHARE_NARROWEST {
        n += 1;
    }
    n
}

/// Each face's tile height on the stage as drawn last frame, in order, for `stage_across`: none until every one of the
/// `count` was drawn on the stage (a tile drawn before the share, wider, would say the wrong height).
fn stage_tiles(rects: &HashMap<u64, gpui::Bounds<gpui::Pixels>>, count: usize) -> Vec<f32> {
    let tiles: Option<Vec<f32>> = (0..count.min(FACES))
        .map(|i| rects.get(&(A_FACE0 + i as u64)).filter(|b| (f32::from(b.size.width) - STAGE_TILE).abs() < 0.5).map(|b| f32::from(b.size.height)))
        .collect();
    tiles.unwrap_or_default()
}

/// Whether the status line draws as one row (CallStatus.swift's ViewThatFits), from where it went last frame: drawn as
/// one row, it stays one while nothing wrapped under Live's dot; drawn with the Sharing pill under, it goes back to one
/// row once the room left on Live's line takes the pill and a gap. Before anything's drawn, or with no pill: one row.
fn status_one_row(rects: &HashMap<u64, gpui::Bounds<gpui::Pixels>>, was: bool) -> bool {
    let (Some(dot), Some(pill)) = (rects.get(&A_DOT), rects.get(&A_PILL)) else { return true };
    let under = |b: &gpui::Bounds<gpui::Pixels>| b.top() > dot.bottom();
    if was {
        !under(pill) && !rects.get(&A_BADGE).is_some_and(under)
    } else {
        rects.get(&A_ROOM).is_some_and(|room| f32::from(room.size.width) >= f32::from(pill.size.width) + Space::S + 0.5)
    }
}

/// The Sharing pill's own line under the status line, while it's drawn there (VEL-119): the stage gives it up, so the
/// captions keep their room (CallStageFit's `around` counts the status line as one). 0 on one row.
fn pill_line(rects: &HashMap<u64, gpui::Bounds<gpui::Pixels>>, one_row: bool) -> f32 {
    match rects.get(&A_PILL) {
        Some(pill) if !one_row => f32::from(pill.size.height) + Space::XS,
        _ => 0.,
    }
}

/// the first letters of a name, for a face with no picture
fn initials(name: &str) -> String {
    name.trim_start_matches('@').split(|c: char| c.is_whitespace() || c == '-' || c == '_').filter_map(|w| w.chars().next()).take(2).collect::<String>().to_uppercase()
}

impl CallView {
    fn status_el(&self, look: &Look, one_row: bool, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let (word, dot) = look.status();
        let mine = look.store.my_shares();
        let pill = (!mine.is_empty() && look.phase() != Phase::Ended).then(|| {
            let words = calls::sharing_words(mine);
            let help: SharedString = format!("{words}: click to stop").into();
            div()
                .id("call-sharing")
                .relative()
                .flex_none()
                .flex()
                .items_center()
                .gap(pt(Space::XS))
                .px(pt(Space::S))
                .py(pt(Space::XXS))
                .rounded_full()
                .bg(p.alert)
                .text_color(p.alert_ink)
                .typed(TypeStyle::Caption, p)
                .font_weight(FontWeight::SEMIBOLD)
                .cursor_pointer()
                .on_click(cx.listener(|v, _, _, cx| v.stop_sharing(cx)))
                .tooltip(next_ui::tip::tip(help))
                .child(track(&self.rects, A_PILL))
                .child(div().flex_none().w(pt(6.)).h(pt(6.)).rounded_full().bg(p.alert_ink))
                .child(words)
                .child(icon("xmark").size(9.).color(p.alert_ink))
        });
        let badge = div()
            .relative()
            .flex_none()
            .px(pt(Space::S))
            .py(pt(Space::XXS))
            .rounded(pt(Radius::CHIP))
            .bg(alpha(p.alert, Fill::CHIP))
            .typed(TypeStyle::Caption2, p)
            .text_color(p.alert)
            .child(track(&self.rects, A_BADGE))
            .child("Transcribed");
        // Live's line: its dot, its word and the clock's line (cut last), then the room before what follows it
        let row = div()
            .relative()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_x(pt(Space::S))
            .gap_y(pt(Space::XS))
            // flex_none: an empty box shrinks first, and the Sharing pill would squeeze it away
            .child(div().relative().flex_none().w(pt(8.)).h(pt(8.)).rounded_full().bg(dot_color(dot, p)).child(track(&self.rects, A_DOT)))
            .child(div().flex_none().typed(TypeStyle::Headline, p).child(word))
            .child(div().min_w_0().truncate().typed(TypeStyle::Caption, p).text_color(p.dim).child(look.line(self.now())))
            .child(div().relative().flex_1().child(track(&self.rects, A_ROOM)));
        // Swift's order (CallStatus.swift): one row, the pill then Transcribed, while it all fits; else Transcribed
        // stays on Live's line and the pill goes under on a line of its own, whole, before anything reaches the
        // panel's edge (loupe, VEL-119)
        match pill {
            Some(pill) if one_row => row.child(track(&self.rects, A_STATUS)).child(pill).child(badge).into_any_element(),
            Some(pill) => div()
                .relative()
                .flex()
                .flex_col()
                .gap(pt(Space::XS))
                .child(track(&self.rects, A_STATUS))
                .child(row.child(badge))
                .child(div().flex().child(pill))
                .into_any_element(),
            None => row.child(track(&self.rects, A_STATUS)).child(badge).into_any_element(),
        }
    }

    fn face_el(&self, i: usize, f: &Face, size: f32, staged: bool, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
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
            .child(match &f.picture {
                Some(path) => gpui::img(path.clone()).size_full().rounded_full().object_fit(gpui::ObjectFit::Cover).into_any_element(),
                None => initials(&f.name).into_any_element(),
            });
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
            // on the stage, every tile one width (the faces wrap, three to a row in a narrow panel); else a busy agent's
            // words get Swift's wider line (CallBusyLine's size + 72) where the row has room
            .map(|d| match (staged, &f.busy) {
                (true, _) => d.w(pt(STAGE_TILE)).flex_none(),
                (false, Some(_)) => d.w(pt(size + 72.)).min_w(pt(size + 24.)).flex_shrink(),
                (false, None) => d.w(pt(size + 24.)).flex_none(),
            })
            .when(f.busy.is_some(), |d| d.opacity(0.45))
            .cursor_pointer()
            .on_click(cx.listener(move |v, _, window, cx| {
                v.picked = Some(handle.clone());
                window.focus(&v.focus);
                cx.notify();
            }))
            .when(i < FACES, |d| d.child(track(&self.rects, A_FACE0 + i as u64)))
            .child(disc)
            // as wide as it is, at most the tile: a name cut short fills it
            .child(
                div()
                    .relative()
                    .max_w_full()
                    .truncate()
                    .typed(TypeStyle::Caption, p)
                    .when(f.speaking, |d| d.font_weight(FontWeight::SEMIBOLD))
                    .when(i < FACES, |d| d.child(track(&self.rects, A_NAME0 + i as u64)))
                    .child(f.name.clone()),
            );
        if let Some(b) = &f.busy {
            col = col.child(
                // at most two lines under its tile, cut with an ellipsis after that
                div()
                    .relative()
                    .w_full()
                    .text_center()
                    .line_clamp(2)
                    .typed(TypeStyle::Caption2, p)
                    .text_color(p.dim)
                    .when(i < FACES, |d| d.child(track(&self.rects, A_BUSY0 + i as u64)))
                    .child(b.words.clone()),
            );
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
                    .child(div().typed(TypeStyle::Callout, p).child(shown_text(&shown_words(s), &look.me, p))),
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
            let red = matches!(c, Control::Leave | Control::End | Control::StopSharing) && look.phase() != Phase::Ended;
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
                                Control::Share => v.toggle_share_menu(cx),
                                Control::StopSharing => v.stop_sharing(cx),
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

    /// A share's newest picture as an image to draw: made again only when a newer one has come; the one it replaces
    /// leaves GPUI's atlas at once.
    fn picture_of(&self, feed: Option<&Arc<dyn CallFeed>>, no: u16, window: &mut Window) -> Option<Arc<RenderImage>> {
        let pic = feed?.picture(no)?;
        let mut cache = self.pictures.borrow_mut();
        if let Some((seq, made)) = cache.get(&no)
            && *seq == pic.seq
        {
            return Some(made.clone());
        }
        let buffer = image::ImageBuffer::<image::Rgba<u8>, Vec<u8>>::from_raw(pic.width, pic.height, pic.bgra.clone())?;
        let made = Arc::new(RenderImage::new(vec![image::Frame::new(buffer)]));
        if let Some((_, old)) = cache.insert(no, (pic.seq, made.clone())) {
            let _ = window.drop_image(old);
        }
        Some(made)
    }

    /// One share on the stage: yours a card with Stop Sharing; someone else's its newest picture, or a wait for it.
    #[allow(clippy::too_many_arguments)]
    fn share_el(&self, i: usize, s: &RoomShare, large: bool, look: &Look, feed: Option<&Arc<dyn CallFeed>>, window: &mut Window, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        // the large one fills what the stage gives it (StageFit); a small one is 112 by 63
        let small = (!large).then_some((112., 63.));
        let id = s.id.clone();
        let mut frame = div()
            .id(SharedString::from(format!("call-share-{}", s.no)))
            .relative()
            .flex()
            .items_center()
            .justify_center()
            .rounded(pt(Radius::CARD))
            .bg(alpha(p.text, 0.06))
            .overflow_hidden()
            .when(!large, |d| d.cursor_pointer().on_click(cx.listener(move |v, _, _, cx| {
                v.staged = Some(id.clone());
                cx.notify();
            })));
        frame = match small {
            Some((w, h)) => frame.w(pt(w)).h(pt(h)),
            None => frame.w_full().flex_1().min_h_0(),
        };
        if i < SHARES {
            frame = frame.child(track(&self.rects, A_SHARE0 + i as u64));
        }
        let inner: AnyElement = if s.handle == look.me {
            // as wide as the share, so its words wrap in a narrow one rather than run past its edges (VEL-127)
            let words = div().relative().w_full().typed(TypeStyle::Callout, p).text_center().when(large, |d| d.child(track(&self.rects, A_SEES))).child(sees(&s.title));
            let mut card = div().flex().flex_col().items_center().w_full().gap(pt(Space::S)).p(pt(Space::S)).child(words);
            if large {
                let share = s.id.clone();
                card = card.child(
                    div()
                        .id("call-stage-stop")
                        .relative()
                        .px(pt(Space::M))
                        .py(pt(Space::XS))
                        .rounded(pt(Radius::CONTROL))
                        .bg(alpha(p.alert, Fill::CHIP * 1.6))
                        .text_color(p.alert)
                        .typed(TypeStyle::Callout, p)
                        .cursor_pointer()
                        .on_click(cx.listener(move |v, _, _, cx| {
                            v.board.borrow_mut().stop_share(&share);
                            cx.notify();
                        }))
                        .child(track(&self.rects, A_STAGE_STOP))
                        .child("Stop Sharing"),
                );
            }
            card.into_any_element()
        } else {
            match self.picture_of(feed, s.no, window) {
                Some(image) => img(ImageSource::Render(image)).size_full().object_fit(ObjectFit::Contain).into_any_element(),
                None => div().typed(TypeStyle::Caption, p).text_color(p.dim).child(WAITING_PICTURE).into_any_element(),
            }
        };
        div()
            .flex()
            .flex_col()
            .gap(pt(Space::XXS))
            .when(large, |d| d.size_full())
            .child(frame.child(inner))
            .child(div().typed(TypeStyle::Caption, p).text_color(p.dim).child(share_caption(look, s)))
            .into_any_element()
    }

    /// The stage (PaneCallStage.swift), `fit.height` tall: the share picked by ] (else the newest) large, and the other
    /// shares and the faces small, in a column beside it (the faces `across` to a row) or in rows under it. It takes
    /// `faces` only when it's drawn.
    #[allow(clippy::too_many_arguments)]
    fn stage_el(&self, look: &Look, feed: Option<&Arc<dyn CallFeed>>, fit: StageFit, across: usize, faces: &mut Vec<AnyElement>, window: &mut Window, p: &Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let shares = look.feed.as_ref().map(|f| f.room.shares().to_vec()).unwrap_or_default();
        if shares.is_empty() || look.phase() == Phase::Ended {
            return None;
        }
        let big = on_stage(&shares, self.staged.as_deref())?.clone();
        let mut others = vec![];
        for (i, s) in shares.iter().filter(|s| s.id != big.id).enumerate() {
            others.push(self.share_el(i + 1, s, false, look, feed, window, p, cx));
        }
        let big = self.share_el(0, &big, true, look, feed, window, p, cx);
        let others_row = !others.is_empty();
        let faces = div().id("call-faces").relative().flex().gap(pt(Space::M)).child(track(&self.rects, A_FACES)).children(std::mem::take(faces));
        let stage = div().id("call-stage").relative().flex().flex_none().h(pt(fit.height)).child(track(&self.rects, A_STAGE));
        Some(if fit.beside {
            stage
                .gap(pt(Space::M))
                .child(div().flex_1().min_w_0().h_full().child(big))
                .child(
                    div()
                        .id("call-stage-column")
                        .flex()
                        .flex_col()
                        .flex_none()
                        .w(pt(column_w(across)))
                        .h_full()
                        .gap(pt(Space::M))
                        .overflow_y_scroll()
                        .children(others)
                        // one across, as Swift's column; more, rows of `across` tiles, the last one centred (VEL-127)
                        .child(if across > 1 { faces.flex_wrap().justify_center() } else { faces.flex_col().items_center() }),
                )
                .into_any_element()
        } else {
            stage
                .flex_col()
                .gap(pt(Space::S))
                .child(div().flex_1().min_h_0().w_full().child(big))
                .when(others_row, |d| d.child(div().id("call-stage-others").flex().flex_none().gap(pt(Space::S)).overflow_x_scroll().children(others)))
                // wrapped as the full stage's faces are, whole: the large share gives them the height, down to a small
                // share's (VEL-119); more than that scroll rather than take the rest of the share's room
                .child(faces.flex_none().flex_wrap().justify_center().max_h(pt(faces_most(fit.height, others_row))).overflow_y_scroll())
                .into_any_element()
        })
    }

    /// The captions, and what's shown in the call (PaneCallView.swift): beside the captions in a view `SHOWN_BESIDE`
    /// wide or more, at most 420 wide; else under them, at most 0.4 of the view's height. Each scrolls on its own, so
    /// neither runs under the controls or past the panel's edge.
    fn talk_el(&self, look: &Look, (w, h): (f32, f32), p: &Palette) -> AnyElement {
        let captions = self.captions_el(look, p);
        match self.shown_el(look, p) {
            Some(shown) if w >= SHOWN_BESIDE => div()
                .flex()
                .flex_1()
                .min_h_0()
                .gap(pt(Space::M))
                .child(captions)
                .child(div().w(pt(1.)).bg(p.edge))
                .child(div().id("call-shown").flex_none().w(pt((w * 0.45).min(420.))).h_full().overflow_y_scroll().child(shown))
                .into_any_element(),
            Some(shown) => div()
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .gap(pt(Space::S))
                .child(captions)
                .child(div().h(pt(1.)).bg(p.edge))
                .child(div().id("call-shown").flex_none().max_h(pt(h * 0.4)).overflow_y_scroll().child(shown))
                .into_any_element(),
            None => div().flex().flex_col().flex_1().min_h_0().child(captions).into_any_element(),
        }
    }

    /// Share…'s menu (CallScreenShare.swift's picker): the screen or a window, the camera, and what's kept.
    fn share_menu_el(&self, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let row = |id: &'static str, words: &'static str, key: String, kind: ShareKind, cx: &mut Context<Self>| {
            div()
                .id(id)
                .flex()
                .items_center()
                .gap(pt(Space::S))
                .px(pt(Space::S))
                .py(pt(Space::XS))
                .rounded(pt(Radius::CONTROL))
                .typed(TypeStyle::Callout, p)
                .cursor_pointer()
                .on_click(cx.listener(move |v, _, _, cx| v.share(kind, cx)))
                .child(words)
                .child(div().flex_1())
                .child(div().text_color(p.dim).child(key))
        };
        let (s_key, c_key) = (self.keys.label("call.share_screen"), self.keys.label("call.share_camera"));
        div()
            .id("call-share-picker")
            .relative()
            .flex()
            .flex_col()
            .gap(pt(Space::XXS))
            .p(pt(Space::S))
            .rounded(pt(Radius::CARD))
            .bg(p.surface)
            .border_1()
            .border_color(p.edge)
            .child(track(&self.rects, A_SHARE_MENU))
            .child(div().typed(TypeStyle::Headline, p).child(SHARE_TITLE))
            .child(row("call-share-screen", SHARE_SCREEN, s_key, ShareKind::Screen, cx))
            .child(row("call-share-camera", SHARE_CAMERA, c_key, ShareKind::Camera, cx))
            .child(div().typed(TypeStyle::Caption, p).text_color(p.dim).child(SHARE_NOTE))
            .into_any_element()
    }

    /// What Share says first: what macOS asks next, and that nothing is kept.
    fn explain_el(&self, kind: ShareKind, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let (title, words) = if kind == ShareKind::Camera { EXPLAIN_CAMERA } else { EXPLAIN_SCREEN };
        let button = |id: &'static str, label: &'static str, go: bool, cx: &mut Context<Self>| {
            div()
                .id(id)
                .px(pt(Space::M))
                .py(pt(Space::XS))
                .rounded(pt(Radius::CONTROL))
                .bg(if go { p.accent } else { alpha(p.accent, Fill::CHIP) })
                .text_color(if go { p.ink } else { p.text })
                .typed(TypeStyle::Callout, p)
                .cursor_pointer()
                .on_click(cx.listener(move |v, _, _, cx| v.answer_explain(go, cx)))
                .child(label)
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
            .child(track(&self.rects, A_EXPLAIN))
            .child(div().typed(TypeStyle::Headline, p).child(title))
            .child(div().typed(TypeStyle::Callout, p).text_color(p.dim).child(words))
            .child(div().flex().justify_end().gap(pt(Space::S)).child(button("call-share-cancel", "Cancel", false, cx)).child(button("call-share-continue", "Continue", true, cx)))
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
        // the view's size as it was last drawn, read before its rects go (before its first frame: a Mac panel's
        // usual), for where the stage goes
        let size = self.rects.borrow().get(&A_ROOT).map(|b| (f32::from(b.size.width), f32::from(b.size.height))).unwrap_or((360., 720.));
        let one_row = status_one_row(&self.rects.borrow(), self.status_one_row);
        self.status_one_row = one_row;
        let pill_line = pill_line(&self.rects.borrow(), one_row);
        // the faces' tiles as drawn, for how many go to a row beside the share (stage_across)
        let drawn: HashMap<u64, gpui::Bounds<gpui::Pixels>> = self.rects.borrow().iter().filter(|(id, _)| (A_FACE0..A_FACE0 + FACES as u64).contains(id)).map(|(id, b)| (*id, *b)).collect();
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
        let fit = stage_fit(size.0, size.1 - pill_line, None);
        let staged = look.feed.as_ref().is_some_and(|f| !f.room.shares().is_empty()) && look.phase() != Phase::Ended;
        let faces = look.faces();
        let face = if staged { STAGE_FACE } else { face_size(faces.len()) };
        let mut face_els: Vec<AnyElement> = faces.iter().enumerate().map(|(i, f)| self.face_el(i, f, face, staged, &p, cx)).collect();
        let note = self.said.clone().or_else(|| look.note());
        // beside the share, the faces two across or more when one column won't hold them (VEL-127): by the stage's width
        // (the captions' column beside it, or the view's) and the tiles as last drawn there; a tile not drawn there yet
        // keeps last frame's, and the next frame measures it
        let across = if !staged || !fit.beside {
            1
        } else {
            let tiles = stage_tiles(&drawn, faces.len());
            if tiles.is_empty() && !faces.is_empty() {
                window.request_animation_frame();
                self.stage_across
            } else {
                let w = if fit.captions_beside { size.0 - 4. * Space::M - 1. - CAPTIONS_WIDTH } else { size.0 - 2. * Space::M };
                let others = look.feed.as_ref().map_or(0, |f| f.room.shares().len().saturating_sub(1));
                stage_across(w, fit.height, &tiles, others)
            }
        };
        self.stage_across = across;
        // something's shared: the stage, with the faces small in it, and the captions get the rest (CallStageFit)
        let stage = if staged { self.stage_el(&look, feed.as_ref(), fit, across, &mut face_els, window, &p, cx) } else { None };
        let root = root.child(self.status_el(&look, one_row, &p, cx));
        let root = match stage {
            Some(stage) if fit.captions_beside => root.child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .gap(pt(Space::M))
                    .child(div().flex_1().min_w_0().child(stage))
                    .child(div().w(pt(1.)).bg(p.edge))
                    .child(div().flex().flex_col().flex_none().w(pt(CAPTIONS_WIDTH)).child(self.talk_el(&look, (CAPTIONS_WIDTH, size.1), &p))),
            ),
            Some(stage) => root.child(stage).child(div().h(pt(1.)).bg(p.edge)).child(self.talk_el(&look, size, &p)),
            None => root
                .child(div().id("call-faces").relative().flex().flex_wrap().justify_center().gap(pt(Space::M)).child(track(&self.rects, A_FACES)).children(face_els))
                .child(div().h(pt(1.)).bg(p.edge))
                .child(self.talk_el(&look, size, &p)),
        };
        root.children(note.map(|n| div().relative().child(track(&self.rects, A_NOTE)).typed(TypeStyle::Caption, &p).text_color(p.dim).child(n)))
            .children(self.inviting.then(|| self.invite_el(&look, &p, cx)))
            .children(self.share_menu.then(|| self.share_menu_el(&p, cx)))
            .children(self.explaining.map(|k| self.explain_el(k, &p, cx)))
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
            let mine = look.store.my_shares();
            if !mine.is_empty() && look.phase() != Phase::Ended {
                let mut n = label(Role::Button, calls::sharing_words(mine), "call-sharing");
                n.set_description("Stops sharing");
                n.add_action(A11yAction::Click);
                kids.extend(put(&mut nodes, A_PILL, n));
            }
            let shares = look.feed.as_ref().map(|f| f.room.shares().to_vec()).unwrap_or_default();
            if !shares.is_empty() && look.phase() != Phase::Ended {
                let mut ids = vec![];
                if let Some(big) = on_stage(&shares, self.staged.as_deref()) {
                    let order: Vec<&RoomShare> = std::iter::once(big).chain(shares.iter().filter(|s| s.id != big.id)).collect();
                    for (i, s) in order.iter().enumerate().take(SHARES) {
                        let mut n = label(Role::Image, share_caption(&look, s), &format!("call-share-{}", s.no));
                        if i > 0 {
                            n.add_action(A11yAction::Click);
                        }
                        ids.extend(put(&mut nodes, A_SHARE0 + i as u64, n));
                    }
                    if big.handle == look.me {
                        let mut stop = label(Role::Button, "Stop Sharing".into(), "call-stage-stop");
                        stop.add_action(A11yAction::Click);
                        ids.extend(put(&mut nodes, A_STAGE_STOP, stop));
                    }
                }
                let mut st = label(Role::Group, "Stage".into(), "call-stage");
                st.set_children(ids);
                kids.extend(put(&mut nodes, A_STAGE, st));
            }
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
            if self.share_menu {
                kids.extend(put(&mut nodes, A_SHARE_MENU, label(Role::Menu, SHARE_TITLE.into(), "call-share-picker")));
            }
            if let Some(k) = self.explaining {
                let (title, words) = if k == ShareKind::Camera { EXPLAIN_CAMERA } else { EXPLAIN_SCREEN };
                let mut n = label(Role::Dialog, title.into(), "call-share-explain");
                n.set_description(words);
                kids.extend(put(&mut nodes, A_EXPLAIN, n));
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
                Control::Share => self.toggle_share_menu(cx),
                Control::StopSharing => self.stop_sharing(cx),
                Control::Invite => self.invite(cx),
                Control::Leave => self.leave(cx),
                Control::End => self.end(cx),
            }
            return true;
        }
        if id == A_PILL {
            self.stop_sharing(cx);
            return true;
        }
        if id == A_STAGE_STOP {
            let mine: Vec<String> = self.look().store.my_shares().iter().map(|s| s.id.clone()).collect();
            let shares = self.look().feed.map(|f| f.room.shares().to_vec()).unwrap_or_default();
            if let Some(big) = on_stage(&shares, self.staged.as_deref()).filter(|b| mine.contains(&b.id)) {
                let id = big.id.clone();
                self.board.borrow_mut().stop_share(&id);
                cx.notify();
                return true;
            }
            return false;
        }
        if (A_SHARE0 + 1..A_SHARE0 + SHARES as u64).contains(&id) {
            let shares = self.look().feed.map(|f| f.room.shares().to_vec()).unwrap_or_default();
            let Some(big) = on_stage(&shares, self.staged.as_deref()).map(|b| b.id.clone()) else { return false };
            let others: Vec<String> = shares.iter().filter(|s| s.id != big).map(|s| s.id.clone()).collect();
            let Some(pick) = others.get((id - A_SHARE0 - 1) as usize) else { return false };
            self.staged = Some(pick.clone());
            cx.notify();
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
    fn your_share_is_on_the_stage_with_its_pill_and_stop_sharing() {
        let b = joined();
        b.borrow_mut().share_screen().unwrap();
        let (look, _) = Look::of(&b, LIVE_CALL);
        let shares = look.feed.as_ref().unwrap().room.shares().to_vec();
        assert_eq!(shares.len(), 1);
        assert_eq!(share_caption(&look, &shares[0]), "Your screen · Display 1");
        assert_eq!(on_stage(&shares, None).map(|s| s.id.as_str()), Some("share_1"));
        assert_eq!(next_share(&shares, None), None, "one share: nothing to go round");
        assert!(Control::StopSharing.shown(&look) && Control::Share.shown(&look));
        assert_eq!(calls::sharing_words(look.store.my_shares()), "Sharing Display 1");
        b.borrow_mut().share_camera().unwrap();
        let (look, _) = Look::of(&b, LIVE_CALL);
        let shares = look.feed.as_ref().unwrap().room.shares().to_vec();
        assert_eq!(on_stage(&shares, None).map(|s| s.title.as_str()), Some("FaceTime HD Camera"), "the newest large");
        assert_eq!(share_caption(&look, &shares[1]), "Your camera");
        assert_eq!(next_share(&shares, None).as_deref(), Some("share_1"), "] goes round to the first");
        assert_eq!(on_stage(&shares, Some("share_1")).map(|s| s.title.as_str()), Some("Display 1"));
        b.borrow_mut().stop_sharing();
        let (look, _) = Look::of(&b, LIVE_CALL);
        assert!(!Control::StopSharing.shown(&look));
        // someone else's: their name, what and its title
        let other = RoomShare { id: "share_9".into(), no: 9, handle: "velocity".into(), kind: ShareKind::Pane, title: "Kitchen camera".into() };
        assert_eq!(share_caption(&look, &other), "Velocity's video · Kitchen camera");
        assert_eq!(sees("Display 1"), "Everyone in the call sees Display 1");
    }

    #[test]
    fn what_is_shown_says_who_showed_it_and_its_words() {
        let b = joined();
        let (look, _) = Look::of(&b, LIVE_CALL);
        let s = look.feed.as_ref().unwrap().room.shown()[0].clone();
        assert_eq!((shown_by(&look, &s), shown_words(&s)), ("Velocity is showing".into(), "**Round-u** eef859fc · 1612 pass, 0 fail".into()));
        // drawn as markdown: Round-u in bold, no stars
        let inl = next_posts::md::inline(&shown_words(&s));
        assert_eq!(inl.text, "Round-u eef859fc · 1612 pass, 0 fail");
        let chart = Shown { handle: Some("james".into()), block: json!({"id": "b", "chart": {}}).as_object().unwrap().clone() };
        assert_eq!((shown_by(&look, &chart), shown_words(&chart)), ("You showed".into(), "A chart".into()));
        assert_eq!(initials("James Briggs"), "JB");
        assert_eq!(initials("@vel29-reply"), "VR");
        assert_eq!(force_title("loupe"), "Stop @loupe's run and bring it into the call?");
    }

    /// The stage's room, as CallStageFit.fit gives it for the same view and picture.
    #[test]
    fn the_stage_fits_the_view_as_swifts_does() {
        let near = |a: f32, b: f32| (a - b).abs() < 0.01;
        // a Mac panel beside a thread, upright: the faces in a row under the share; no picture yet, 0.6 of the height
        let f = stage_fit(350., 737., None);
        assert!(!f.beside && !f.captions_beside && near(f.height, 442.2), "{f:?}");
        // a 16:10 picture: as tall as it is at that width, and the rows under it
        let f = stage_fit(350., 737., Some(1.6));
        assert!(!f.beside && near(f.height, 318. / 1.6 + BELOW_ROWS), "{f:?}");
        // a wide panel: the faces in a column beside the share, the captions under
        let f = stage_fit(700., 900., None);
        assert!(f.beside && !f.captions_beside && near(f.height, 522.), "{f:?}");
        // wide and short: the stage the whole height, the captions beside it
        assert_eq!(stage_fit(700., 400., None), StageFit { beside: true, height: 250., captions_beside: true });
        // small: never under 220
        assert!(near(stage_fit(300., 300., None).height, 220.));
    }

    /// How many faces to a row beside the share (loupe, VEL-127): one while the column holds them all, as Swift's; more
    /// when it doesn't, while the share keeps its least width; past that the faces scroll, never the share.
    #[test]
    fn the_faces_beside_the_share_go_two_across_only_while_the_share_keeps_its_width() {
        // three faces and the busy agent's (its words and Force Invite under it), as the stills measure them
        let four = [58., 58., 58., 107.];
        // the 1280 by 800 stills' stage (the call under its thread): one column needs 317, it has 182; two across, 177
        assert_eq!(stage_across(389., 182., &four, 0), 2);
        // tall enough for one column: Swift's
        assert_eq!(stage_across(389., 320., &four, 0), 1);
        // two across only while the share keeps its least width; a point less, one, and the column scrolls
        let two = SHARE_NARROWEST + Space::M + column_w(2);
        assert_eq!((column_w(1), column_w(2)), (BESIDE_COLUMN, 2. * STAGE_TILE + Space::M));
        assert_eq!(stage_across(two, 182., &four, 0), 2);
        assert_eq!(stage_across(two - 1., 182., &four, 0), 1);
        // five at 800: three across would take the share's room, so two, and the third row scrolls; wider, three fit
        let five = [58., 58., 58., 58., 107.];
        assert_eq!(stage_across(389., 182., &five, 0), 2);
        assert_eq!(stage_across(SHARE_NARROWEST + Space::M + column_w(3), 182., &five, 0), 3);
        // another share above the faces takes its height from the column
        assert_eq!(stage_across(600., 320., &four, 1), 2);
        // nothing measured yet, or all in one row already: no more
        assert_eq!(stage_across(389., 182., &[], 0), 1);
        assert_eq!(stage_across(2000., 40., &four, 0), 4);
    }

    /// dd-calls' stills (VEL-109): while you share, the stage, its faces, the captions and what's shown all sit
    /// between the status line and the controls, and what's shown stays inside the panel.
    #[gpui::test]
    fn sharing_keeps_everything_between_the_status_and_the_controls(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| next_theme::install(cx, "day"));
        let b = joined();
        b.borrow_mut().share_screen().unwrap();
        let (view, cx) = cx.add_window_view(|_, cx| CallView::new(b.clone(), LIVE_CALL.into(), cx));
        cx.simulate_resize(gpui::size(gpui::px(350.), gpui::px(737.)));
        // the second frame lays out by the first one's size
        cx.update(|window, cx| window.draw(cx).clear());
        cx.update(|window, cx| window.draw(cx).clear());
        let r = view.read_with(cx, |v, _| v.rects.borrow().clone());
        let at = |id: u64| *r.get(&id).unwrap_or_else(|| panic!("{id} drawn: {:?}", r.keys().collect::<Vec<_>>()));
        let (root, stage, faces, captions, shown) = (at(A_ROOT), at(A_STAGE), at(A_FACES), at(A_CAPTIONS), at(A_SHOWN));
        let controls = r.iter().filter(|(id, _)| (A_CONTROL0..A_CONTROL0 + CONTROLS.len() as u64).contains(id)).map(|(_, b)| b.top()).min_by(|a, b| a.partial_cmp(b).unwrap()).expect("the controls");
        // as tall as it fits in the view, less the Sharing pill's own line when the pill went under (VEL-119)
        let under = at(A_PILL).top() > at(A_DOT).bottom();
        let fit = stage_fit(f32::from(root.size.width), f32::from(root.size.height) - pill_line(&r, !under), None);
        assert!((f32::from(stage.size.height) - fit.height).abs() < 1., "the stage as tall as it fits: {stage:?} {fit:?}");
        assert!(faces.top() >= stage.top() && faces.bottom() <= stage.bottom() + gpui::px(0.5), "the faces in the stage: {faces:?} in {stage:?}");
        assert!(captions.top() >= stage.bottom(), "the captions under the stage: {captions:?}");
        assert!(shown.top() >= captions.top() && shown.bottom() <= controls, "what's shown above the controls: {shown:?}, controls at {controls:?}");
        assert!(shown.right() <= root.right(), "what's shown inside the panel: {shown:?} in {root:?}");
        // the Sharing pill in the status line leaves Live its dot, round, not squeezed to nothing
        let dot = at(A_DOT);
        assert!(dot.size.height > gpui::px(0.) && (dot.size.width - dot.size.height).abs() < gpui::px(0.5), "Live's dot beside the Sharing pill: {dot:?}");
    }

    /// The call view `w` by `h` while this device shares its screen, drawn twice (the second frame lays out by the
    /// first one's size): where everything went, and the faces.
    fn sharing_at(cx: &mut gpui::TestAppContext, w: f32, h: f32) -> (HashMap<u64, gpui::Bounds<gpui::Pixels>>, Vec<Face>) {
        sharing_with(cx, w, h, &[])
    }

    /// As `sharing_at`, with these agents (members' ids) asked in first: one that isn't finishing a run joins at once.
    fn sharing_with(cx: &mut gpui::TestAppContext, w: f32, h: f32, invite: &[&str]) -> (HashMap<u64, gpui::Bounds<gpui::Pixels>>, Vec<Face>) {
        cx.update(|cx| next_theme::install(cx, "day"));
        let b = joined();
        if !invite.is_empty() {
            b.borrow_mut().invite_to_call(&invite.iter().map(|a| a.to_string()).collect::<Vec<_>>(), false).unwrap();
        }
        b.borrow_mut().share_screen().unwrap();
        let (view, cx) = cx.add_window_view(|_, cx| CallView::new(b.clone(), LIVE_CALL.into(), cx));
        cx.simulate_resize(gpui::size(gpui::px(w), gpui::px(h)));
        cx.update(|window, cx| window.draw(cx).clear());
        cx.update(|window, cx| window.draw(cx).clear());
        view.read_with(cx, |v, _| (v.rects.borrow().clone(), v.look().faces()))
    }

    /// While sharing, the small faces wrap as the full stage's do (loupe, VEL-119): every tile one width, three to a row
    /// in a panel as narrow as the stills' with the fourth centred under them, names whole, and the busy agent's words
    /// (two lines at most) and Force Invite under its own tile, inside the panel's padding.
    #[gpui::test]
    fn sharing_wraps_the_faces_as_the_full_stage_does(cx: &mut gpui::TestAppContext) {
        let (r, faces) = sharing_at(cx, 350., 737.);
        let at = |id: u64| *r.get(&id).unwrap_or_else(|| panic!("{id} drawn: {:?}", r.keys().collect::<Vec<_>>()));
        assert_eq!(faces.len(), 4, "the fixture's three in the call and its busy agent");
        let tiles: Vec<_> = (0..4).map(|j| at(A_FACE0 + j)).collect();
        assert!(tiles.iter().all(|t| (t.size.width - tiles[0].size.width).abs() < gpui::px(0.5)), "one width: {tiles:?}");
        assert!(tiles[..3].iter().all(|t| (t.top() - tiles[0].top()).abs() < gpui::px(0.5)), "three in the first row: {tiles:?}");
        assert!(tiles[3].top() > tiles[0].bottom(), "the fourth under them: {tiles:?}");
        let (row_mid, fourth_mid) = ((tiles[0].left() + tiles[2].right()) / 2., tiles[3].left() + tiles[3].size.width / 2.);
        assert!((row_mid - fourth_mid).abs() < gpui::px(1.), "the fourth centred under the three: {row_mid:?} {fourth_mid:?}");
        for (j, f) in faces.iter().enumerate() {
            let (name, tile) = (at(A_NAME0 + j as u64), tiles[j]);
            assert!(name.size.width + gpui::px(0.5) < tile.size.width, "{}'s name whole, narrower than its tile: {name:?} in {tile:?}", f.name);
        }
        let root = at(A_ROOT);
        let inside = root.right() - gpui::px(Space::M) + gpui::px(0.5);
        assert!(tiles.iter().all(|t| t.right() <= inside), "every tile inside the panel's padding: {tiles:?} in {root:?}");
        let i = faces.iter().position(|f| f.busy.is_some()).expect("the busy agent") as u64;
        let (words, tile) = (at(A_BUSY0 + i), tiles[i as usize]);
        let line = f32::from(words.size.height);
        assert!(line > 0. && line < 3. * TypeStyle::Caption2.size(), "the busy words two lines at most: {words:?}");
        assert!(words.left() >= tile.left() - gpui::px(0.5) && words.right() <= tile.right() + gpui::px(0.5), "under its own tile: {words:?} in {tile:?}");
        assert!(words.top() >= at(A_NAME0 + i).bottom(), "under its name: {words:?}");
    }

    /// The Sharing pill's own line comes off the stage, not the captions (VEL-119): in a call view the size of the
    /// stills' (a panel beside its thread in a 1280 by 740 window), the first caption stays whole under the stage, as it
    /// was before the pill went under.
    #[gpui::test]
    fn the_pill_under_takes_its_line_from_the_stage_not_the_captions(cx: &mut gpui::TestAppContext) {
        let (r, _) = sharing_at(cx, 352., 620.);
        let at = |id: u64| *r.get(&id).unwrap_or_else(|| panic!("{id} drawn: {:?}", r.keys().collect::<Vec<_>>()));
        let (dot, pill, stage, captions) = (at(A_DOT), at(A_PILL), at(A_STAGE), at(A_CAPTIONS));
        assert!(pill.top() > dot.bottom(), "the pill under, on its own line: {pill:?} {dot:?}");
        let first = at(A_CAPTION0);
        assert!(first.size.height > gpui::px(0.), "a caption drawn: {first:?}");
        assert!(first.top() >= stage.bottom() && first.bottom() <= captions.bottom() + gpui::px(0.5), "the first caption whole, under the stage: {first:?} in {captions:?}, stage {stage:?}");
        // and the share gives the faces their height: all four whole, the busy one's words and Force Invite too
        let faces = at(A_FACES);
        for j in 0..4 {
            let tile = at(A_FACE0 + j);
            assert!(tile.bottom() <= faces.bottom() + gpui::px(0.5), "face {j} whole in the faces' box: {tile:?} in {faces:?}");
        }
    }

    /// The call under its thread in a 1280 by 800 window (loupe, VEL-127): a view 717 by 333, the captions beside the
    /// stage. One column held two faces; now they go two across, all four whole in the stage (names, the busy agent's
    /// words and Force Invite too) and the share keeps its least width. In the view of the 1280 by 740 stills (the call
    /// beside its thread) nothing changes: the faces under the share, three to a row and the fourth under them.
    #[gpui::test]
    fn the_wide_short_stage_puts_the_faces_two_across_and_the_narrow_one_is_as_it_was(cx: &mut gpui::TestAppContext) {
        let (r, faces) = sharing_at(cx, 717., 333.);
        let at = |id: u64| *r.get(&id).unwrap_or_else(|| panic!("{id} drawn: {:?}", r.keys().collect::<Vec<_>>()));
        assert_eq!(faces.len(), 4, "the fixture's three in the call and its busy agent");
        let (stage, share, captions) = (at(A_STAGE), at(A_SHARE0), at(A_CAPTIONS));
        assert!(captions.left() >= stage.right(), "the captions beside the stage: {captions:?} {stage:?}");
        let tiles: Vec<_> = (0..4).map(|j| at(A_FACE0 + j)).collect();
        let row = |a: usize, b: usize| (tiles[a].top() - tiles[b].top()).abs() < gpui::px(0.5);
        assert!(row(0, 1) && row(2, 3) && tiles[2].top() > tiles[0].bottom(), "two across, two rows: {tiles:?}");
        for (j, f) in faces.iter().enumerate() {
            let (tile, name) = (tiles[j], at(A_NAME0 + j as u64));
            assert!(tile.top() >= stage.top() && tile.bottom() <= stage.bottom() + gpui::px(0.5), "{} whole in the stage: {tile:?} in {stage:?}", f.name);
            assert!(tile.left() >= share.right() && tile.right() <= captions.left(), "{} beside the share: {tile:?}", f.name);
            assert!(name.size.width + gpui::px(0.5) < tile.size.width, "{}'s name whole: {name:?} in {tile:?}", f.name);
        }
        let i = faces.iter().position(|f| f.busy.is_some()).expect("the busy agent");
        let words = at(A_BUSY0 + i as u64);
        assert!(words.left() >= tiles[i].left() - gpui::px(0.5) && words.right() <= tiles[i].right() + gpui::px(0.5), "the busy words under its own tile: {words:?}");
        assert!(f32::from(share.size.width) >= SHARE_NARROWEST - 0.5, "the share keeps its least width: {share:?}");

        // the 740 stills' view: the faces under the share, as they were (VEL-119)
        let (r, _) = sharing_at(cx, 352., 620.);
        let at = |id: u64| *r.get(&id).unwrap_or_else(|| panic!("{id} drawn at 352: {:?}", r.keys().collect::<Vec<_>>()));
        let (share, tiles) = (at(A_SHARE0), (0..4).map(|j| at(A_FACE0 + j)).collect::<Vec<_>>());
        assert!(tiles.iter().all(|t| t.top() >= share.bottom()), "the faces under the share: {tiles:?} {share:?}");
        assert!(tiles[..3].iter().all(|t| (t.top() - tiles[0].top()).abs() < gpui::px(0.5)) && tiles[3].top() > tiles[0].bottom(), "three to a row, the fourth under: {tiles:?}");
    }

    /// Your share's card keeps its words inside the share (loupe, VEL-127): two across, the share narrows to 180 pt in the
    /// 800 stills' view and to its 160 pt floor or near it in a slightly narrower one, and "Everyone in the call sees
    /// Display 1" wraps there rather than run past both its edges. In the 740 stills' view it's one line, as it was.
    #[gpui::test]
    fn the_share_cards_words_wrap_inside_a_narrow_share(cx: &mut gpui::TestAppContext) {
        let line = TypeStyle::Callout.size();
        for (w, h, wraps) in [(717., 333., true), (699., 333., true), (352., 620., false)] {
            let (r, _) = sharing_at(cx, w, h);
            let at = |id: u64| *r.get(&id).unwrap_or_else(|| panic!("{id} drawn at {w}: {:?}", r.keys().collect::<Vec<_>>()));
            let (share, words) = (at(A_SHARE0), at(A_SEES));
            if wraps {
                assert!(f32::from(share.size.width) >= SHARE_NARROWEST - 0.5 && f32::from(share.size.width) < 200., "at {w}: a narrow share: {share:?}");
            }
            assert!(words.left() >= share.left() - gpui::px(0.5) && words.right() <= share.right() + gpui::px(0.5), "at {w}: the words inside the share: {words:?} in {share:?}");
            assert_eq!(f32::from(words.size.height) > 1.5 * line, wraps, "at {w}: the words on {} line(s): {words:?}", if wraps { "two" } else { "one" });
        }
    }

    /// Five faces in the same wide, short view (loupe, VEL-127): three across would leave the share under its least
    /// width, so two across, the busy agent's tile in a third row, and the column scrolls to it; the share keeps its width.
    #[gpui::test]
    fn five_faces_in_the_wide_short_stage_scroll_rather_than_take_the_shares_width(cx: &mut gpui::TestAppContext) {
        let (r, faces) = sharing_with(cx, 717., 333., &["mem_21"]);
        let at = |id: u64| *r.get(&id).unwrap_or_else(|| panic!("{id} drawn: {:?}", r.keys().collect::<Vec<_>>()));
        assert_eq!(faces.len(), 5, "@vel23 asked in and joined: {faces:?}");
        let (stage, share) = (at(A_STAGE), at(A_SHARE0));
        let tiles: Vec<_> = (0..5).map(|j| at(A_FACE0 + j)).collect();
        let row = |a: usize, b: usize| (tiles[a].top() - tiles[b].top()).abs() < gpui::px(0.5);
        assert!(row(0, 1) && row(2, 3) && tiles[2].top() > tiles[0].bottom() && tiles[4].top() > tiles[2].bottom(), "two across: {tiles:?}");
        assert!(tiles[..4].iter().all(|t| t.bottom() <= stage.bottom() + gpui::px(0.5)), "the first two rows whole: {tiles:?} in {stage:?}");
        assert!(f32::from(share.size.width) >= SHARE_NARROWEST - 0.5, "the share keeps its least width: {share:?}");
    }

    /// The header while sharing (loupe, VEL-119): nothing reaches past the panel's padding. In a panel as narrow as the
    /// stills' the Sharing pill goes under, whole, on a line of its own (CallStatus.swift); in a wide one it's one line.
    #[gpui::test]
    fn the_header_puts_the_sharing_pill_under_before_anything_reaches_the_edge(cx: &mut gpui::TestAppContext) {
        for (w, one_line) in [(350., false), (900., true)] {
            let (r, _) = sharing_at(cx, w, 737.);
            let at = |id: u64| *r.get(&id).unwrap_or_else(|| panic!("{id} drawn at {w}: {:?}", r.keys().collect::<Vec<_>>()));
            let (root, dot, badge, pill) = (at(A_ROOT), at(A_DOT), at(A_BADGE), at(A_PILL));
            let inside = root.right() - gpui::px(Space::M) + gpui::px(0.5);
            assert!(badge.right() <= inside && pill.right() <= inside, "at {w}: Transcribed {badge:?} and the pill {pill:?} inside {root:?}");
            let mid = |b: gpui::Bounds<gpui::Pixels>| b.top() + b.size.height / 2.;
            assert!((mid(badge) - mid(dot)).abs() < gpui::px(2.), "at {w}: Transcribed on Live's line: {badge:?} {dot:?}");
            if one_line {
                assert!((mid(pill) - mid(dot)).abs() < gpui::px(2.), "at {w}: one line: {pill:?} {dot:?}");
                assert!(pill.right() <= badge.left(), "at {w}: Swift's order, the pill then Transcribed: {pill:?} {badge:?}");
            } else {
                assert!(pill.top() > badge.bottom(), "at {w}: the pill under, on its own line: {pill:?} {badge:?}");
                assert!(pill.size.width > pill.size.height * 3., "at {w}: the pill whole: {pill:?}");
            }
        }
    }

    /// The status line follows the panel's width both ways (VEL-119): narrowed, the pill goes under; widened again, it
    /// comes back up beside Transcribed, in Swift's order.
    #[gpui::test]
    fn the_header_comes_back_to_one_row_when_the_panel_widens(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| next_theme::install(cx, "day"));
        let b = joined();
        b.borrow_mut().share_screen().unwrap();
        let (view, cx) = cx.add_window_view(|_, cx| CallView::new(b.clone(), LIVE_CALL.into(), cx));
        for (w, one_row) in [(900., true), (350., false), (900., true), (350., false)] {
            cx.simulate_resize(gpui::size(gpui::px(w), gpui::px(737.)));
            cx.update(|window, cx| window.draw(cx).clear());
            cx.update(|window, cx| window.draw(cx).clear());
            let r = view.read_with(cx, |v, _| v.rects.borrow().clone());
            let (dot, pill, badge) = (r[&A_DOT], r[&A_PILL], r[&A_BADGE]);
            assert_eq!(pill.top() > dot.bottom(), !one_row, "at {w}: the pill under only when it doesn't fit: {pill:?} {dot:?}");
            assert!(badge.top() <= dot.bottom(), "at {w}: Transcribed on Live's line: {badge:?} {dot:?}");
            if one_row {
                assert!(pill.right() <= badge.left(), "at {w}: the pill then Transcribed: {pill:?} {badge:?}");
            }
        }
    }
}
