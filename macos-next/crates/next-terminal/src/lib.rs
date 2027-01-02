//! Mac only: Ghostty is hosted as an NSView. On other platforms this crate is empty, so the workspace builds
//! and tests there without it (`next-terminal` has no users in the app yet).
#![cfg(target_os = "macos")]

//! The terminal pane: Ghostty's own view (libghostty, the GhosttyKit the SwiftUI app links) hosted in a GPUI element,
//! under the pane's header. host.rs has the hosting (placement, focus, ⌘ keys, overlays); engine.rs the one Ghostty
//! app; pty.rs the demo's local shell; ghostty.rs the C API.
//!
//! What the pane gives the app:
//!   - `view(board, cx)`: the first terminal the board lists; `pane(board, terminal, window, cx)`: one terminal's pane,
//!     the same one wherever it's shown (the Terminals screen, beside a thread). Its bytes are the board's
//!     (`Board::terminal_stream`); a shell the board has no stream for runs on a local pty.
//!   - `terminals_view(board, cx)`: the Terminals screen (view.rs): the list, and the one picked.
//!   - `actions()`: its own actions; `TerminalPane::run(id)` does them, and the app's keys and menus reach it while it
//!     has the focus (its key context is "Terminal": the app takes only ⌘ keys there, as keys.toml says).
//!   - `cover()`: an element any overlay puts in itself so the terminal is masked out under it; `sweep()`: the window
//!     puts it last in its frame, so a terminal not drawn this frame is hidden.
//!   - an agent let read or type in a shell this Mac opened (Terminals.swift's TerminalDriver): Let an agent in's picker
//!     over the terminal (`ask_agent`, ⌃⌘A; the app gives the agents, the thread's first), the strip "@x is typing ·
//!     until 16:20 · Take back" while one is, and `terminal.take_back`. The control goes sealed; the node's word is the
//!     strip's.
//!   - an accessibility tree in 140000–149999.
//!
//! Without AppKit's main thread (GPUI's tests) there's no native view: the pane draws, focuses and keeps the board's
//! bytes (`received`) as it would, with nothing behind it.

pub mod engine;
pub mod folders;
pub mod ghostty;
pub mod host;
pub mod panel;
pub mod pty;
pub mod view;

pub use panel::{PanelEvent, Spec, TerminalPanelView, terminal_panel};
pub use view::{TerminalsView, terminals_view};

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures::StreamExt;
use gpui::{
    AnyElement, App, Bounds, Context, Entity, FocusHandle, Focusable, Hsla, IntoElement, KeyDownEvent, MouseButton, Pixels,
    Render, SharedString, Window, WindowId, canvas, deferred, div, prelude::*, rems,
};
use next_actions::Action;
use next_board::terminal_apps::Outside;
use next_board::{DriverMode, SharedBoard, TermDriver, TermFrame, TermInput, Terminal, pb};
use next_theme::tokens::{Parts, Radius, Space, TypeStyle, Typed, alpha, pt};
use next_theme::{icon, palette};
use next_theme::settings::Settings;
use next_ui::a11y::{self, Fragment, Screen};
use next_ui::accesskit::{self, Action as A11yAction, Node, NodeId, Role};
use next_ui::{Rects, arect, forget, track};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

pub use host::Event;

/// this pane's node ids (VEL-29's range for the terminal: 140000–149999)
pub const A_PANE: u64 = 140_000;
pub const A_TITLE: u64 = 140_001;
pub const A_SCREEN: u64 = 140_002;
pub const A_BUTTON0: u64 = 140_010;
pub const A_CLOSED: u64 = 140_100;
pub const A_CLOSED_BUTTON0: u64 = 140_110;
/// the strip while an agent is let in, and its Take back
pub const A_DRIVER: u64 = 140_200;
pub const A_TAKE_BACK: u64 = 140_201;
/// why Take back didn't go, under the strip while it says so
pub const A_STRIP_NOTE: u64 = 140_202;
/// Let an agent in's picker: the dialog, its field, its rows (up to 40)
pub const A_LET: u64 = 140_300;
pub const A_LET_FIELD: u64 = 140_301;
pub const A_LET_ROW0: u64 = 140_310;
const LET_ROWS: usize = 40;
/// VEL-105 step 5b: the placeholder of a terminal open in your own app, and its buttons (at most 10). 140_200–140_399
/// are the agent strip's and Let an agent in's (VEL-103).
pub const A_OUTSIDE: u64 = 140_400;
pub const A_OUTSIDE_BUTTON0: u64 = 140_410;
pub const A_OUTSIDE_END: u64 = 140_420;
pub const A_END: u64 = 150_000;

/// Take Back's word where an agent is in but the control can't go now (the shell is reattaching): the strip says it
/// under itself, and the app's status for the menu's and ⌃⌘'s Take Back
pub const STILL_CONNECTING: &str = "Can't take the terminal back yet: the shell is still connecting. Try again in a moment.";
/// how long the strip says why Take back didn't go, unless a key or the node's word clears it first
pub const STRIP_NOTE_FOR: Duration = Duration::from_secs(5);

/// The header's buttons, in order: (action id, label).
fn buttons(kind: Kind, keys_on: bool) -> Vec<(&'static str, &'static str)> {
    let mut b = vec![];
    if kind == Kind::Session {
        b.push(if keys_on { ("terminal.give_back", "Give back") } else { ("terminal.take_over", "Take over") });
    }
    b.extend([
        ("terminal.let_agent", "Let an agent in…"),
        ("terminal.clear", "Clear"),
        ("terminal.font_smaller", "A−"),
        ("terminal.font_bigger", "A+"),
        ("terminal.close", "Close"),
    ]);
    b
}

/// Its own actions (the app registers them; `terminal.let_agent` and `terminal.take_back` are keys.toml's already).
pub fn actions() -> Vec<Action> {
    vec![
        Action::custom("terminal.take_over", "Take Over the Terminal", &[]),
        Action::custom("terminal.give_back", "Give the Terminal Back", &[]),
        Action::custom("terminal.clear", "Clear the Terminal", &[]),
        Action::custom("terminal.font_bigger", "Terminal Font Bigger", &[]),
        Action::custom("terminal.font_smaller", "Terminal Font Smaller", &[]),
        Action::custom("terminal.font_reset", "Terminal Font Actual Size", &[]),
        Action::custom("terminal.copy", "Copy from the Terminal", &[]),
        Action::custom("terminal.paste", "Paste into the Terminal", &[]),
        Action::custom("terminal.close", "Close the Terminal", &[]),
        Action::custom("terminal.open_again", "Open the Terminal Again", &[]),
    ]
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Shell,
    Session,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Phase {
    Live,
    /// the program ended: its exit code
    Closed(i32),
    /// Done: the pane has nothing in it
    Done,
    /// nothing to show: the board has no stream for it, and it isn't a shell this Mac can run
    Unavailable,
}

/// Let an agent into the terminal (⌃⌘A; TerminalPane.swift's LetAgentSheet): each agent the app offers, in its order (the
/// thread's first), to type or to read for an hour, by keys as KeyPicker. `only`: one of the two (the panel menu's Let an
/// Agent Read… or Type…, Swift's two menus).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LetAgent {
    pub agents: Vec<String>,
    pub only: Option<DriverMode>,
    pub query: String,
    pub at: usize,
    /// why the last pick didn't let its agent in (the control couldn't go yet), until the next key
    pub note: Option<String>,
}

impl LetAgent {
    /// Its rows for what's typed: (who, how, "Let @x type"), each agent's type then read, as LetAgentSheet's.
    pub fn rows(&self) -> Vec<(String, DriverMode, String)> {
        let words: Vec<String> = self.query.split_whitespace().map(str::to_lowercase).collect();
        self.agents
            .iter()
            .flat_map(|a| [DriverMode::Type, DriverMode::Read].map(|m| (a.clone(), m)))
            .filter(|(_, m)| self.only.is_none_or(|o| o == *m))
            .map(|(a, m)| {
                let title = format!("Let @{a} {}", m.word());
                (a, m, title)
            })
            .filter(|(_, _, t)| words.iter().all(|w| t.to_lowercase().contains(w.as_str())))
            .collect()
    }
}

/// This Mac's offset from UTC at `secs`, in seconds east (the strip's "until 16:20").
fn tz_offset(secs: i64) -> i64 {
    // SAFETY: localtime_r writes only into the `tm` it's given
    unsafe {
        let t = secs as libc::time_t;
        let mut tm: libc::tm = std::mem::zeroed();
        if libc::localtime_r(&t, &mut tm).is_null() {
            return 0;
        }
        tm.tm_gmtoff as i64
    }
}

/// What the strip says: "@panels is typing · until 16:20".
pub fn driver_words(d: &TermDriver) -> String {
    format!("{} · until {}", d.words(), next_board::awake::clock(d.until, tz_offset(d.until)))
}

/// the inset between the terminal's edge and its text, in rems (the SwiftUI app's Space.s, 8 points)
pub const INSET: f32 = 0.5;

/// how far the terminal's own view stays in from its slot, in points: clear of the panel's edge and the keys' mark on it
/// (Parts::KEYS_EDGE_INSET), the rest of `INSET` Ghostty's padding
pub const EDGE: f32 = next_theme::tokens::Parts::KEYS_EDGE_INSET;

/// Whether terminals are native views here: AppKit's main thread. GPUI's tests run elsewhere, with no window behind
/// them.
pub fn native() -> bool {
    objc2::MainThreadMarker::new().is_some()
}

/// What the self-test and the tests read.
#[derive(Clone, Debug, Default)]
pub struct Stats {
    pub keys: Vec<(u16, String, u32)>,
    pub focus_events: Vec<bool>,
    pub bells: u32,
    pub last_action: Option<String>,
    pub cell: (u32, u32),
    pub grid: (u16, u16),
}

/// What you type into a terminal on the board's stream: an agent's session takes it only after Take over.
struct StreamIo {
    input: Arc<dyn TermInput>,
    keys_on: Arc<AtomicBool>,
}

impl host::Io for StreamIo {
    fn write(&self, bytes: &[u8]) {
        if self.keys_on.load(Ordering::Acquire) {
            self.input.write(bytes);
        }
    }

    fn resize(&self, cols: u16, rows: u16, _w: u32, _h: u32) {
        // a session you only watch stays at its agent's size
        if self.keys_on.load(Ordering::Acquire) {
            self.input.resize(cols, rows);
        }
    }
}

/// Reads a stream's frames into `feed` in order: what's there already at once (so a test sees it), the rest on a
/// thread of its own until the stream ends or `stop` says its terminal has gone. `closed` gets the exit code, `driver`
/// the node's word on who may read or type.
fn pump(
    frames: std::sync::mpsc::Receiver<TermFrame>,
    feed: impl Fn(Vec<u8>) + Send + 'static,
    stop: impl Fn() -> bool + Send + 'static,
    closed: impl FnOnce(i32) + Send + 'static,
    driver: impl Fn(Option<TermDriver>) + Send + 'static,
) {
    let mut closed = Some(closed);
    for f in frames.try_iter() {
        match f {
            TermFrame::Bytes(b) => feed(b),
            TermFrame::Driver(d) => driver(d),
            TermFrame::Closed(code) => {
                if let Some(c) = closed.take() {
                    c(code);
                }
                return;
            }
        }
    }
    let _ = std::thread::Builder::new().name("next-terminal stream".into()).spawn(move || {
        while let Ok(f) = frames.recv() {
            if stop() {
                return;
            }
            match f {
                TermFrame::Bytes(b) => feed(b),
                TermFrame::Driver(d) => driver(d),
                TermFrame::Closed(code) => {
                    if let Some(c) = closed.take() {
                        c(code);
                    }
                    return;
                }
            }
        }
    });
}

pub struct TerminalPane {
    board: SharedBoard,
    terminal: Terminal,
    kind: Kind,
    host: Option<Rc<host::Host>>,
    pty: Option<Arc<pty::Pty>>,
    phase: Phase,
    /// what the program set (OSC 0/2) and where the shell is (OSC 7)
    title: Option<String>,
    pwd: Option<String>,
    /// an agent's session takes your typing only after Take over
    keys_on: bool,
    keys_flag: Arc<AtomicBool>,
    /// the board's bytes it has had, and (with no native view) the bytes themselves
    bytes_in: Arc<AtomicUsize>,
    received: Arc<Mutex<Vec<u8>>>,
    /// whether its bytes are the board's stream (else a local shell)
    streamed: bool,
    focus: FocusHandle,
    rects: Rects,
    started: bool,
    /// GPUI's focus as the last paint saw it: the keys follow its changes (GPUI's own focus callbacks fire only while
    /// the window is active, gpui window.rs `draw`; this sees a change made while it isn't, too)
    had_focus: Rc<std::cell::Cell<bool>>,
    /// which terminal the pane shows now: events from one it closed (late, from Ghostty's queue) are dropped
    generation: u64,
    /// shown in a panel (TerminalPanel.swift's TerminalPane): no bar or border of its own, the panel's strip says it
    bare: bool,
    /// in a panel with no bar over it: its top is the panel's, so its top corners are rounded as the panel's (VEL-206)
    top_round: bool,
    /// VEL-105 step 5b: open in your own terminal app (Settings › Terminals › Open terminals in), as the board has it
    /// at the last frame; the pane is its placeholder then (TerminalPane.swift's OutsideTerminalPlaceholder)
    outside: Option<Outside>,
    /// the board's stream's way in, while it shows one: what's typed goes through Ghostty, the driver from here
    input: Option<Arc<dyn TermInput>>,
    /// the agent let read or type in it now: set once the control went, then as its node says
    driver: Option<TermDriver>,
    /// Let an agent in's picker, while it's up over the terminal
    letting: Option<LetAgent>,
    /// why the strip's Take back didn't go, under the strip until the next key, the node's word or STRIP_NOTE_FOR
    strip_note: Option<&'static str>,
    /// notes said on the strip so far: a note's timer clears only its own
    strip_notes: u64,
    pub stats: Stats,
}

/// The pane, on the first terminal the board lists.
pub fn view(board: SharedBoard, cx: &mut App) -> Entity<TerminalPane> {
    let terminal = board.borrow().terminals().into_iter().next().unwrap_or_default();
    cx.new(|cx| TerminalPane::new(board, terminal, cx))
}

/// Every terminal's pane, by its id: one each, kept while the app runs (a terminal is a session that goes on when you
/// look elsewhere), and given to its window's accessibility tree once.
#[derive(Default)]
struct Panes(HashMap<String, Entity<TerminalPane>>);

impl gpui::Global for Panes {}

/// The pane for a terminal, made the first time it's asked for.
pub fn pane(board: &SharedBoard, terminal: &Terminal, window: WindowId, cx: &mut App) -> Entity<TerminalPane> {
    if let Some(p) = cx.try_global::<Panes>().and_then(|p| p.0.get(&terminal.id)).cloned() {
        // one you said Done to opens again when it's asked for
        p.update(cx, |p, cx| p.revive(cx));
        return p;
    }
    let (b, t) = (board.clone(), terminal.clone());
    let p = cx.new(|cx| TerminalPane::new(b, t, cx));
    a11y::add_screen_for(cx, window, &p);
    cx.default_global::<Panes>().0.insert(terminal.id.clone(), p.clone());
    p
}

/// How many terminals are open here with their program still going: a quit closes them.
pub fn live(cx: &App) -> usize {
    cx.try_global::<Panes>().map_or(0, |p| p.0.values().filter(|p| *p.read(cx).phase() == Phase::Live).count())
}

/// The pane that has the keyboard now, if a terminal has it.
pub fn focused(window: &Window, cx: &App) -> Option<Entity<TerminalPane>> {
    cx.try_global::<Panes>()?.0.values().find(|p| p.read(cx).focus.is_focused(window)).cloned()
}

impl TerminalPane {
    /// The ⌘ keys that act on a terminal while it has the keys; the rest are the shell's (MB-1254).
    pub fn key_hints<'k>(&self, keys: &'k next_actions::Keys) -> next_actions::hints::Hints<'k> {
        let h = next_actions::hints::Hints::new("Terminal", keys);
        let h = if self.driver().is_some() { h.act(&["terminal.take_back"], "Take back") } else { h.act(&["terminal.let_agent"], "Let an agent in") };
        h.act(&["view.zoom_in", "view.zoom_out"], "Text size")
    }
}

/// Your terminal settings (font, size, ⌥ key), for every pane's look.
#[derive(Default)]
struct TermSettings(Settings);

impl gpui::Global for TermSettings {}

/// The window's settings, as they are now: the panes' look follows on their next frame.
pub fn set_settings(s: &Settings, cx: &mut App) {
    cx.set_global(TermSettings(s.clone()));
}

/// Your terminal panes' settings (`app.panes.terminal.*`), with the theme `theme` names, found once here rather than on
/// every frame.
#[derive(Default)]
struct TermConfig {
    config: next_board::TerminalConfig,
    theme: Option<next_theme::Palette>,
}

impl gpui::Global for TermConfig {}

/// Your terminal panes' settings as the board has them now (`Board::terminal_config`): every pane's colours and
/// opacity follow on their next frame.
pub fn set_terminal_config(cfg: &next_board::TerminalConfig, cx: &mut App) {
    cx.set_global(TermConfig { config: cfg.clone(), theme: engine::terminal_theme(&cfg.theme) });
}

/// The look terminals have here now: the colours of your terminal theme (the theme showing's, for Automatic), your
/// terminal opacity, your settings' font.
pub fn look(cx: &App) -> engine::Look {
    let default = Settings::default();
    let s = cx.try_global::<TermSettings>().map_or(&default, |s| &s.0);
    match cx.try_global::<TermConfig>() {
        Some(c) => engine::Look::with(palette(cx), c.theme.as_ref(), s, c.config.opacity),
        None => engine::Look::of(palette(cx), s),
    }
}

/// Put it last in the window's frame: a terminal that frame didn't draw is taken off the window, and gives the keys
/// back.
pub fn sweep() -> impl IntoElement {
    deferred(
        canvas(
            |_, _, _| (),
            |_, _, window, _| {
                if native()
                    && let Some(v) = gpui_view(window)
                {
                    host::sweep(v);
                }
            },
        )
        .absolute()
        .size_0(),
    )
    .with_priority(0)
}

impl TerminalPane {
    pub fn new(board: SharedBoard, terminal: Terminal, cx: &mut Context<Self>) -> Self {
        let kind = if terminal.kind == pb::terminal::Kind::KIND_SESSION { Kind::Session } else { Kind::Shell };
        TerminalPane {
            board,
            terminal,
            kind,
            host: None,
            pty: None,
            phase: Phase::Live,
            title: None,
            pwd: None,
            keys_on: kind == Kind::Shell,
            keys_flag: Arc::new(AtomicBool::new(kind == Kind::Shell)),
            bytes_in: Arc::default(),
            received: Arc::default(),
            streamed: false,
            focus: cx.focus_handle(),
            rects: Rects::default(),
            started: false,
            had_focus: Rc::default(),
            generation: 0,
            bare: false,
            top_round: false,
            outside: None,
            input: None,
            driver: None,
            letting: None,
            strip_note: None,
            strip_notes: 0,
            stats: Stats::default(),
        }
    }

    /// Whether it's drawn in a panel, the panel's strip its bar (TerminalPane.swift: no box of its own), or on its own.
    /// Whoever shows it says so as it draws it.
    pub fn set_bare(&mut self, bare: bool) {
        self.bare = bare;
    }

    /// Whether its top is its panel's (no bar over it), so its top corners are the panel's rounded ones (VEL-206).
    pub fn set_top_round(&mut self, on: bool) {
        self.top_round = on;
    }

    /// What a panel's strip says under its title, as its bar would (PanelTitles.subtitle's terminal): the path its bytes
    /// take, and an agent's session's keys; "closed" once it's ended.
    pub fn subtitle(&self) -> Option<String> {
        if let (Some(o), Phase::Live) = (&self.outside, &self.phase) {
            return Some(format!("in {}", o.app.name()));
        }
        match self.phase {
            Phase::Live => {
                let path = if self.streamed { "via core" } else { "this Mac" };
                let keys = (self.kind == Kind::Session).then_some(if self.keys_on { "you have the keys" } else { "read-only" });
                Some([Some(path), keys].into_iter().flatten().collect::<Vec<_>>().join(" · "))
            }
            Phase::Closed(_) => Some("closed".into()),
            Phase::Done | Phase::Unavailable => None,
        }
    }

    /// An agent's session's Take Over or Give Back, for a panel's strip (TerminalKeysButton): its action and label.
    pub fn keys_button(&self) -> Option<(&'static str, &'static str)> {
        // your own app has the keys of one open there (Swift shows no Take over then)
        (self.kind == Kind::Session && self.phase == Phase::Live && self.outside.is_none())
            .then_some(if self.keys_on { ("terminal.give_back", "Give back") } else { ("terminal.take_over", "Take over") })
    }

    /// the agent let read or type in it now, if one is
    pub fn driver(&self) -> Option<&TermDriver> {
        self.driver.as_ref()
    }

    /// Let an agent in's picker, while it's up
    pub fn letting(&self) -> Option<&LetAgent> {
        self.letting.as_ref()
    }

    /// why the strip's Take back didn't go, while the strip says it
    pub fn strip_note(&self) -> Option<&'static str> {
        self.strip_note
    }

    /// Whether it can be handed to an agent (Swift's canHandOver): a live shell on the board's stream that this Mac
    /// opened, so signed, since the grant is a sealed control core can't make.
    pub fn can_hand_over(&self) -> bool {
        self.kind == Kind::Shell
            && self.phase == Phase::Live
            && self.input.is_some()
            && self.board.borrow().holds_terminal(&self.terminal.id)
    }

    /// Let @handle read or type for an hour (Swift's hand(to:)). The strip says so only once the control went.
    pub fn hand_to(&mut self, handle: &str, mode: DriverMode, cx: &mut Context<Self>) -> bool {
        if !self.can_hand_over() {
            return false;
        }
        let d = TermDriver::new(handle, mode, next_board::unix_now(), TermDriver::GRANT);
        let went = self.input.as_ref().is_some_and(|i| i.driver(Some(&d)));
        if went {
            self.driver = Some(d);
            self.strip_note = None;
            cx.notify();
        }
        went
    }

    /// Take back: the agent stops reading or typing here at once (Swift's takeBack). One that can't go now, with the
    /// agent still in (the shell is reattaching), says so under the strip, whichever way it was asked for.
    pub fn take_back(&mut self, cx: &mut Context<Self>) -> bool {
        if self.driver.is_none() || self.phase != Phase::Live {
            return false;
        }
        let went = self.input.as_ref().is_some_and(|i| i.driver(None));
        if went {
            self.driver = None;
            self.strip_note = None;
        } else {
            self.say_on_strip(STILL_CONNECTING, cx);
        }
        cx.notify();
        went
    }

    /// `note` under the strip, for STRIP_NOTE_FOR (a later note keeps its own time)
    fn say_on_strip(&mut self, note: &'static str, cx: &mut Context<Self>) {
        self.strip_note = Some(note);
        self.strip_notes += 1;
        let n = self.strip_notes;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(STRIP_NOTE_FOR).await;
            let _ = this.update(cx, |p, cx| {
                if p.strip_notes == n && p.strip_note.take().is_some() {
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Let an agent in's picker over the terminal (⌃⌘A), offering `agents` in that order; `only` one way in. False where
    /// it can't be handed over, or there's nobody to offer.
    pub fn ask_agent(&mut self, agents: Vec<String>, only: Option<DriverMode>, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.can_hand_over() || agents.is_empty() {
            return false;
        }
        self.letting = Some(LetAgent { agents, only, query: String::new(), at: 0, note: None });
        // its keys are GPUI's while it's up: the pane keeps the focus, the terminal gives AppKit's back (render)
        window.focus(&self.focus);
        cx.notify();
        true
    }

    /// A key while Let an agent in is up: ↑↓ (⌃P ⌃N) move, ↩ lets the row's agent in, its number does while nothing's
    /// typed, typing finds, ⌫ takes a letter back, Esc clears what's typed, then puts it away. False: not its own (⌘ keys
    /// go on to the window's).
    pub fn let_key(&mut self, k: &gpui::Keystroke, cx: &mut Context<Self>) -> bool {
        let Some(mut l) = self.letting.clone() else { return false };
        if k.modifiers.platform || k.modifiers.alt || k.modifiers.function {
            return false;
        }
        l.note = None;
        let ctrl = k.modifiers.control;
        let n = l.rows().len().max(1);
        let mut pick = None;
        match k.key.as_str() {
            "down" if !ctrl => l.at = (l.at + 1) % n,
            "n" if ctrl => l.at = (l.at + 1) % n,
            "up" if !ctrl => l.at = (l.at + n - 1) % n,
            "p" if ctrl => l.at = (l.at + n - 1) % n,
            _ if ctrl => return false,
            "enter" => pick = Some(l.at),
            "escape" if l.query.is_empty() => {
                self.letting = None;
                cx.notify();
                return true;
            }
            "escape" => {
                l.query.clear();
                l.at = 0;
            }
            "backspace" => {
                l.query.pop();
                l.at = 0;
            }
            _ => {
                let typed = k.key_char.clone().unwrap_or_default();
                match typed.parse::<usize>() {
                    Ok(d) if (1..=9).contains(&d) && l.query.is_empty() => pick = Some(d - 1),
                    _ if typed.is_empty() || typed.chars().any(char::is_control) => return false,
                    _ => {
                        l.query.push_str(&typed);
                        l.at = 0;
                    }
                }
            }
        }
        self.letting = Some(l);
        if let Some(at) = pick {
            self.let_pick(at, cx);
        }
        cx.notify();
        true
    }

    /// The picker's row `at`: that agent let in that way, and the picker gone. A row that isn't there does nothing. A
    /// control that couldn't go (the node hasn't opened the shell yet, or it's reattaching) leaves the picker up, saying
    /// so, rather than shutting it on nothing.
    fn let_pick(&mut self, at: usize, cx: &mut Context<Self>) {
        let Some((who, mode, _)) = self.letting.as_ref().and_then(|l| l.rows().into_iter().nth(at)) else { return };
        if self.hand_to(&who, mode, cx) {
            self.letting = None;
        } else if let Some(l) = self.letting.as_mut() {
            l.note = Some(format!("@{} wasn't let in: the shell is still connecting. Try again in a moment.", who.trim_start_matches('@')));
        }
        cx.notify();
    }

    /// where one of its accessibility nodes was drawn last frame (window points)
    pub fn tracked(&self, node: u64) -> Option<Bounds<Pixels>> {
        self.rects.borrow().get(&node).copied()
    }

    pub fn host(&self) -> Option<&Rc<host::Host>> {
        self.host.as_ref()
    }

    pub fn pty(&self) -> Option<&Arc<pty::Pty>> {
        self.pty.as_ref()
    }

    pub fn phase(&self) -> &Phase {
        &self.phase
    }

    pub fn kind(&self) -> Kind {
        self.kind
    }

    pub fn id(&self) -> &str {
        &self.terminal.id
    }

    pub fn keys_on(&self) -> bool {
        self.keys_on
    }

    /// whether its bytes come from the board's stream (else a local shell, or nothing)
    pub fn streamed(&self) -> bool {
        self.streamed
    }

    /// how many of the board's bytes it has had
    pub fn bytes_in(&self) -> usize {
        self.bytes_in.load(Ordering::Acquire)
    }

    /// the bytes it had, where there's no native view to have them (tests)
    pub fn received(&self) -> Vec<u8> {
        self.received.lock().unwrap().clone()
    }

    /// Done with it: it starts again on its next frame.
    fn revive(&mut self, cx: &mut Context<Self>) {
        if self.phase == Phase::Done {
            self.started = false;
            self.phase = Phase::Live;
            cx.notify();
        }
    }

    /// The program ended (its stream closed, or the shell exited) with its code: the pane says so.
    pub fn ended(&mut self, code: i32, cx: &mut Context<Self>) {
        if let Some(h) = &self.host {
            h.exited(code as u32, 0);
        }
        self.phase = Phase::Closed(code);
        self.driver = None;
        self.strip_note = None;
        self.letting = None;
        cx.notify();
    }

    /// Done with it from outside (its panel moved on when it ended): as Done in its bar, it starts again when it's next
    /// asked for.
    pub fn dismiss(&mut self, cx: &mut Context<Self>) {
        self.host = None;
        self.pty = None;
        self.phase = Phase::Done;
        cx.notify();
    }

    /// the board's terminal it shows
    pub fn terminal(&self) -> &Terminal {
        &self.terminal
    }

    fn set_keys_on(&mut self, on: bool) {
        self.keys_on = on;
        self.keys_flag.store(on, Ordering::Release);
    }

    /// What the accessibility tree calls it: its title and where it is.
    pub fn name(&self) -> String {
        format!("Terminal: {} on {}", self.title(), self.machine())
    }

    /// What the header says: the program's title, else the shell's folder or the agent's session.
    pub fn title(&self) -> String {
        if let Some(t) = self.title.as_ref().filter(|t| !t.is_empty()) {
            return t.clone();
        }
        match self.kind {
            Kind::Shell => self.pwd.clone().or_else(|| self.terminal.folder.clone()).unwrap_or_else(|| "Shell".into()),
            Kind::Session => match self.terminal.agent.as_option() {
                Some(a) => format!("@{}'s session", a.name),
                None => "Session".into(),
            },
        }
    }

    pub fn machine(&self) -> String {
        self.terminal.machine.name.clone()
    }

    /// Starts the terminal: its Ghostty view, and the bytes (here a local shell), once the pane has a window.
    fn start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.started {
            return;
        }
        self.started = true;
        self.open(window, cx);
    }

    /// A new terminal in the pane: its bytes (the board's stream, else a local shell) and Ghostty's view for them.
    fn open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (tx, mut rx) = futures::channel::mpsc::unbounded();
        let native = native();
        self.host = None;
        self.pty = None;
        self.had_focus.set(false);
        self.phase = Phase::Live;
        self.title = None;
        self.driver = None;
        self.strip_note = None;
        self.letting = None;
        self.input = None;
        self.generation += 1;
        let stream = self.board.borrow().terminal_stream(&self.terminal.id);
        self.streamed = stream.is_some();
        // VEL-105 step 5b: open in your own app, its stream brings only its end; no Ghostty here
        self.outside = self.board.borrow().terminal_outside(&self.terminal.id);
        match stream {
            Some(st) if self.outside.is_some() => {
                let exit_tx = tx.clone();
                // no driver here: its keys are the app's, so this pane has no input for an agent's strip
                pump(
                    st.frames,
                    |_| {},
                    || false,
                    move |code: i32| {
                        let _ = exit_tx.unbounded_send(Event::Exited(code));
                    },
                    |_| {},
                );
            }
            Some(st) => {
                self.input = Some(st.input.clone());
                let io: Arc<dyn host::Io> = Arc::new(StreamIo { input: st.input.clone(), keys_on: self.keys_flag.clone() });
                let count = self.bytes_in.clone();
                let exit_tx = tx.clone();
                let closed = move |code: i32| {
                    let _ = exit_tx.unbounded_send(Event::Exited(code));
                };
                let driver_tx = tx.clone();
                let driver = move |d: Option<TermDriver>| {
                    let _ = driver_tx.unbounded_send(Event::Driver(d));
                };
                if native {
                    let host = host::Host::new(io, tx.clone(), 0.0);
                    let (feeder, stop) = (host.feeder(), host.feeder());
                    pump(
                        st.frames,
                        move |b| {
                            count.fetch_add(b.len(), Ordering::AcqRel);
                            feeder.feed(b)
                        },
                        move || stop.is_gone(),
                        closed,
                        driver,
                    );
                    self.host = Some(host);
                } else {
                    let keep = self.received.clone();
                    pump(
                        st.frames,
                        move |b| {
                            count.fetch_add(b.len(), Ordering::AcqRel);
                            keep.lock().unwrap().extend_from_slice(&b)
                        },
                        || false,
                        closed,
                        driver,
                    );
                }
            }
            None if native && self.kind == Kind::Shell => {
                let pty = match pty::Pty::spawn(self.terminal.folder.as_deref()) {
                    Ok(p) => Arc::new(p),
                    Err(e) => {
                        eprintln!("next-terminal: no shell: {e}");
                        self.phase = Phase::Closed(-1);
                        return;
                    }
                };
                let host = host::Host::new(pty.clone() as Arc<dyn host::Io>, tx.clone(), 0.0);
                let feeder = host.feeder();
                let exit_tx = tx.clone();
                pty.pump(feeder, move |code, _ms| {
                    let _ = exit_tx.unbounded_send(Event::Exited(code));
                });
                self.host = Some(host);
                self.pty = Some(pty);
            }
            None => {
                self.phase = Phase::Unavailable;
            }
        }
        let generation = self.generation;
        cx.spawn_in(window, async move |this, cx| {
            while let Some(e) = rx.next().await {
                let gone = this.update_in(cx, |p, window, cx| {
                    if p.generation == generation {
                        p.on_event(e, window, cx);
                    }
                });
                if gone.is_err() {
                    return;
                }
            }
        })
        .detach();
        cx.notify();
    }

    fn on_event(&mut self, e: Event, window: &mut Window, cx: &mut Context<Self>) {
        match e {
            Event::Focused(on) => {
                self.stats.focus_events.push(on);
                let has = self.host.as_ref().is_some_and(|h| h.has_keys());
                // a click in the terminal: GPUI's focus follows; AppKit's moved elsewhere (another native view): GPUI's too
                if on && has && !self.focus.is_focused(window) {
                    window.focus(&self.focus);
                } else if !on && !has && self.focus.is_focused(window) && self.letting.is_none() {
                    // (Let an agent in's picker took AppKit's keys back for GPUI: the pane keeps the focus)
                    window.blur();
                }
                // a click in the terminal puts Let an agent in away, as one outside a sheet does
                if on && has {
                    self.letting = None;
                }
            }
            Event::Driver(d) => {
                // the node says someone else, or nobody: the note was about the one before
                if d.as_ref().map(|d| &d.handle) != self.driver.as_ref().map(|d| &d.handle) {
                    self.strip_note = None;
                }
                self.driver = d;
            }
            Event::Title(t) => self.title = Some(t),
            Event::Pwd(p) => self.pwd = Some(p.strip_prefix("file://").map(|s| s.to_string()).unwrap_or(p)),
            Event::Cell(w, h) => self.stats.cell = (w, h),
            Event::Grid(c, r) => self.stats.grid = (c, r),
            Event::Bell => self.stats.bells += 1,
            Event::Url(u) => {
                if u.starts_with("http://") || u.starts_with("https://") {
                    cx.open_url(&u);
                }
            }
            Event::Exited(code) => self.ended(code, cx),
            Event::Key { keycode, text, mods } => self.stats.keys.push((keycode, text, mods)),
        }
        cx.notify();
    }

    /// Does one of its actions; false if it isn't one of its, or can't now.
    pub fn run(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.stats.last_action = Some(id.to_string());
        let host = self.host.clone();
        let bind = |a: &str| host.as_ref().is_some_and(|h| h.binding(a));
        let done = match id {
            "terminal.take_over" if self.kind == Kind::Session => {
                self.set_keys_on(true);
                window.focus(&self.focus);
                true
            }
            "terminal.give_back" if self.kind == Kind::Session => {
                self.set_keys_on(false);
                true
            }
            "terminal.clear" => bind("clear_screen"),
            "terminal.font_bigger" => bind("increase_font_size:1"),
            "terminal.font_smaller" => bind("decrease_font_size:1"),
            "terminal.font_reset" => bind("reset_font_size"),
            "terminal.copy" => bind("copy_to_clipboard"),
            "terminal.paste" => bind("paste_from_clipboard"),
            // VEL-105 step 5b: one open in your own app closes there and at its node (closing either closes both); its
            // end comes back on its stream
            "terminal.close" if self.outside.is_some() => {
                self.board.borrow().close_outside(&self.terminal.id);
                true
            }
            "terminal.outside" => {
                // as the board has it now, not at the last frame: attach may have linked since
                self.outside = self.board.borrow().terminal_outside(&self.terminal.id);
                if self.outside.as_ref().is_some_and(|o| o.linked) {
                    self.board.borrow().bring_outside_forward(&self.terminal.id);
                }
                cx.notify();
                true
            }
            "terminal.close" => {
                match &self.pty {
                    Some(p) => p.hang_up(),
                    // the board's terminal: this pane lets it go (the node keeps it, as Done does)
                    None => {
                        self.host = None;
                        self.phase = Phase::Done;
                    }
                }
                true
            }
            "terminal.open_again" => {
                // as the board has it now (its folder may have changed)
                let fresh = self.board.borrow().terminals().into_iter().find(|t| t.id == self.terminal.id);
                if let Some(t) = fresh {
                    self.terminal = t;
                }
                self.open(window, cx);
                window.focus(&self.focus);
                true
            }
            "terminal.done" => {
                self.host = None;
                self.pty = None;
                self.phase = Phase::Done;
                true
            }
            "terminal.take_back" => self.take_back(cx),
            // keys.toml's: the agent picker is the app's (the thread's agents come first: `ask_agent`)
            "terminal.let_agent" => false,
            _ => false,
        };
        cx.notify();
        done
    }

    /// Its bar's buttons: one open in your own app has only Close there (its keys, font and screen are the app's).
    fn header_buttons(&self) -> Vec<(&'static str, &'static str)> {
        if self.outside.is_some() {
            return vec![("terminal.close", "Close")];
        }
        buttons(self.kind, self.keys_on)
    }

    /// The placeholder's buttons (TerminalPane.swift's OutsideTerminalPlaceholder): "In Ghostty", which brings it
    /// forward once attach is there, and Close; one that couldn't open there, Done.
    fn outside_buttons(&self) -> Vec<(&'static str, String)> {
        match &self.outside {
            Some(o) if o.failed.is_some() => vec![("terminal.done", "Done".into())],
            Some(o) => vec![("terminal.outside", format!("In {}", o.app.name())), ("terminal.close", "Close".into())],
            None => vec![],
        }
    }

    /// What the placeholder says: opening the app, then the terminal's title, or why it couldn't open there.
    fn outside_words(&self, o: &Outside) -> String {
        match &o.failed {
            Some(why) => why.clone(),
            None if o.linked => format!("{} on {}", self.title(), self.machine()),
            None => format!("Opening {}…", o.app.name()),
        }
    }

    /// One open in your own app (P9): the pane keeps its place and says where it is; "In Ghostty ↗" brings that window
    /// forward, and Close closes both. As TerminalPane.swift's OutsideTerminalPlaceholder: on black at 90%, its mark,
    /// its words, then the white button (dim until attach is there) and Close.
    fn outside_view(&self, o: &Outside, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx).clone();
        let linked = o.linked;
        let mut row = div().flex().flex_row().gap(pt(Space::M));
        for (ix, (id, label)) in self.outside_buttons().into_iter().enumerate() {
            let prominent = id == "terminal.outside";
            row = row.child(
                div()
                    .id(SharedString::from(id))
                    .relative()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(pt(Space::XS))
                    .px(pt(Space::M))
                    .py(pt(Space::XS))
                    .rounded(pt(Radius::CHIP))
                    .when(prominent, |d| d.bg(gpui::rgb(0xffffff)).text_color(gpui::rgb(0x000000)).when(!linked, |d| d.opacity(0.5)))
                    .when(!prominent, |d| d.bg(gpui::rgba(0xffffff33)).text_color(gpui::rgb(0xffffff)))
                    .typed(TypeStyle::Callout, &p)
                    .cursor_pointer()
                    .child(track(&self.rects, A_OUTSIDE_BUTTON0 + ix as u64))
                    .when(prominent, |d| d.child(icon("arrow.up.forward.app").size(TypeStyle::Callout.size()).color(gpui::rgba(0x000000ff))))
                    .child(label)
                    .on_click(cx.listener(move |v, _, window, cx| {
                        v.run(id, window, cx);
                    })),
            );
        }
        div()
            .absolute()
            .inset_0()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(pt(Space::M))
            .p(pt(Space::XL))
            .bg(gpui::rgba(0x000000e6))
            .text_color(gpui::rgb(0xffffff))
            .child(track(&self.rects, A_OUTSIDE))
            .child(icon("macwindow.on.rectangle").size(TypeStyle::LargeTitle.size()).color(gpui::rgba(0xffffffb3)))
            .child(div().typed(TypeStyle::Callout, &p).text_center().opacity(0.85).child(self.outside_words(o)))
            .child(row)
            .into_any_element()
    }

    fn header(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx).clone();
        let live = self.phase == Phase::Live;
        let dot: Hsla = if live { p.done.into() } else { p.dim.into() };
        let mut row = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(rems(0.5))
            .px(rems(0.75))
            .h(rems(2.25))
            .flex_none()
            .bg(p.surface)
            .border_b_1()
            .border_color(p.edge)
            .child(div().size(rems(0.5)).rounded_full().bg(dot))
            .child(
                div()
                    .relative()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_ellipsis()
                    .child(track(&self.rects, A_TITLE))
                    .child(self.title()),
            )
            .child(div().text_xs().text_color(p.dim).child(self.machine()))
            .child(div().flex_1());
        for (ix, (id, label)) in self.header_buttons().into_iter().enumerate() {
            row = row.child(
                div()
                    .id(SharedString::from(id))
                    .relative()
                    .px(rems(0.5))
                    .py(rems(0.125))
                    .rounded_md()
                    .text_xs()
                    .cursor_pointer()
                    .hover(|d| d.bg(p.edge))
                    .child(track(&self.rects, A_BUTTON0 + ix as u64))
                    .child(label)
                    .on_click(cx.listener(move |v, _, window, cx| {
                        v.run(id, window, cx);
                    })),
            );
        }
        row.into_any_element()
    }

    /// The program ended: over the terminal, so it covers it (and proves an overlay can). As TerminalPane.swift:46-61
    /// has it: the terminal dimmed at 55% black, its mark, why, then Open again (white, the one to press) and Done.
    fn closed(&self, code: i32, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx).clone();
        let what = if self.kind == Kind::Session { "session" } else { "shell" };
        let why = if code == 0 { format!("The {what} has ended.") } else { format!("The {what} ended (exit {code}).") };
        // on the terminal's dark in any theme: white on it, as Swift's `.tint(.white)`; Done a bordered button there
        let button = |ix: u64, id: &'static str, label: &'static str, prominent: bool, cx: &mut Context<Self>| {
            div()
                .id(SharedString::from(id))
                .relative()
                .px(pt(Space::M))
                .py(pt(Space::XS))
                .rounded(pt(Radius::CHIP))
                .when(prominent, |d| d.bg(gpui::rgb(0xffffff)).text_color(gpui::rgb(0x000000)))
                .when(!prominent, |d| d.bg(gpui::rgba(0xffffff33)).text_color(gpui::rgb(0xffffff)))
                .typed(TypeStyle::Callout, &p)
                .cursor_pointer()
                .child(track(&self.rects, A_CLOSED_BUTTON0 + ix))
                .child(label)
                .on_click(cx.listener(move |v, _, window, cx| {
                    v.run(id, window, cx);
                }))
        };
        div()
            .absolute()
            .inset_0()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(pt(Space::M))
            .p(pt(Space::XL))
            .bg(gpui::rgba(0x0000008c))
            .text_color(gpui::rgb(0xffffff))
            .child(cover())
            .child(track(&self.rects, A_CLOSED))
            .child(icon("apple.terminal").size(TypeStyle::LargeTitle.size()).color(gpui::rgba(0xffffff99)))
            .child(div().typed(TypeStyle::Callout, &p).text_center().child(why))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap(pt(Space::M))
                    .child(button(0, "terminal.open_again", "Open again", true, cx))
                    .child(button(1, "terminal.done", "Done", false, cx)),
            )
            .into_any_element()
    }
}

impl TerminalPane {
    /// "@panels is typing · until 16:20 · Take back", over the shell at its top right while an agent is let in
    /// (Terminals.swift's TerminalDriverLine): white on 72% black, in a capsule.
    fn driver_strip(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx).clone();
        let Some(d) = &self.driver else { return div().into_any_element() };
        let symbol = if d.mode == DriverMode::Type { "keyboard" } else { "eye" };
        let strip = div()
            .relative()
            .flex()
            .flex_row()
            .items_center()
            .gap(pt(Space::S))
            .pl(pt(Space::M))
            .pr(pt(Space::S))
            .py(pt(Space::XS))
            .rounded_full()
            .bg(gpui::rgba(0x000000b8))
            .text_color(gpui::rgb(0xffffff))
            .typed(TypeStyle::Callout, &p)
            .child(cover())
            .child(track(&self.rects, A_DRIVER))
            .child(icon(symbol).size(TypeStyle::Callout.size()).color(gpui::rgb(0xffffff)))
            .child(div().whitespace_nowrap().text_ellipsis().child(driver_words(d)))
            .child(
                div()
                    .id("terminal-take-back")
                    .relative()
                    .px(pt(Space::S))
                    .py(pt(2.))
                    .rounded(pt(Radius::CHIP))
                    .border_1()
                    .border_color(gpui::rgba(0xffffff66))
                    .bg(gpui::rgba(0xffffff1f))
                    .cursor_pointer()
                    .whitespace_nowrap()
                    .child(track(&self.rects, A_TAKE_BACK))
                    .child("Take back")
                    .on_click(cx.listener(|v, _, window, cx| {
                        v.run("terminal.take_back", window, cx);
                    })),
            );
        // why Take back didn't go, under the strip, in its look
        let note = self.strip_note.map(|note| {
            div()
                .relative()
                .max_w(pt(320.))
                .px(pt(Space::M))
                .py(pt(Space::XS))
                .rounded(pt(Radius::CONTROL))
                .bg(gpui::rgba(0x000000b8))
                .text_color(gpui::rgb(0xffffff))
                .typed(TypeStyle::Callout, &p)
                .child(cover())
                .child(track(&self.rects, A_STRIP_NOTE))
                .child(note)
        });
        div()
            .absolute()
            .top(pt(Space::S))
            .right(pt(Space::S))
            .flex()
            .flex_col()
            .items_end()
            .gap(pt(Space::XS))
            .child(strip)
            .children(note)
            .into_any_element()
    }

    /// Let an agent into the terminal (⌃⌘A): KeyPicker's look over the terminal, its title, a field, then a row for each
    /// agent's type and read, the first nine numbered while nothing's typed; the row Return picks in the accent.
    fn let_agent_picker(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx).clone();
        let Some(l) = &self.letting else { return div().into_any_element() };
        let rows = l.rows();
        let mut list = div().flex().flex_col().gap(pt(Space::XS));
        for (pos, (_, mode, title)) in rows.iter().enumerate() {
            let on = pos == l.at;
            let symbol = if *mode == DriverMode::Type { "keyboard" } else { "eye" };
            list = list.child(
                div()
                    .id(("let-agent-row", pos))
                    .relative()
                    .flex()
                    .items_center()
                    .gap(pt(Space::S))
                    .px(pt(Space::S))
                    .min_h(pt(Parts::PANEL_STRIP))
                    .rounded(pt(Radius::CHIP))
                    .border_1()
                    .border_color(alpha(p.accent, if on { 0.6 } else { 0. }))
                    .bg(if on { alpha(p.accent, 0.22) } else { alpha(p.text, 0.05) })
                    .cursor_pointer()
                    .when(pos < LET_ROWS, |d| d.child(track(&self.rects, A_LET_ROW0 + pos as u64)))
                    .when(pos < 9 && l.query.is_empty(), |d| {
                        d.child(
                            div()
                                .flex()
                                .flex_none()
                                .items_center()
                                .justify_center()
                                .size(pt(18.))
                                .rounded(pt(4.))
                                .bg(alpha(p.text, 0.08))
                                .typed(TypeStyle::Caption, &p)
                                .text_color(p.dim)
                                .child(format!("{}", pos + 1)),
                        )
                    })
                    .child(div().flex().flex_none().justify_center().w(pt(18.)).child(icon(symbol).color(p.text)))
                    .child(div().flex_1().min_w_0().whitespace_nowrap().text_ellipsis().child(title.clone()))
                    .on_click(cx.listener(move |v, _, _, cx| {
                        v.let_pick(pos, cx);
                    })),
            );
        }
        if rows.is_empty() {
            list = list.child(div().px(pt(Space::S)).text_color(p.dim).child("No agent matches"));
        }
        let field = div()
            .relative()
            .flex()
            .items_center()
            .gap(pt(Space::S))
            .px(pt(Space::S))
            .h(pt(Parts::PANEL_STRIP))
            .rounded(pt(Radius::CHIP))
            .bg(alpha(p.text, 0.05))
            .child(track(&self.rects, A_LET_FIELD))
            .child(icon("magnifyingglass").color(p.faint))
            .child(if l.query.is_empty() {
                div().text_color(p.dim).child("Find an agent")
            } else {
                div().text_color(p.text).child(l.query.clone())
            });
        div()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .p(pt(Space::L))
            .bg(gpui::rgba(0x0000008c))
            .child(cover())
            .child(
                div()
                    .id("let-agent")
                    .relative()
                    .flex()
                    .flex_col()
                    .gap(pt(Space::M))
                    .w_full()
                    .max_w(pt(440.))
                    .max_h_full()
                    .p(pt(Space::L))
                    .rounded(pt(Radius::CARD))
                    .bg(p.surface)
                    .text_color(p.text)
                    .typed(TypeStyle::Body, &p)
                    .occlude()
                    .child(track(&self.rects, A_LET))
                    .child(div().typed(TypeStyle::Headline, &p).child(format!("Let an agent into {}", self.title())))
                    .child(field)
                    .when_some(l.note.clone(), |d, note| d.child(div().text_color(p.alert).child(note)))
                    .child(div().id("let-agent-rows").flex_shrink().min_h_0().overflow_y_scroll().child(list)),
            )
            .into_any_element()
    }
}

impl Focusable for TerminalPane {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

/// GPUI's own NSView: the terminal's parent.
fn gpui_view(window: &Window) -> Option<&'static objc2_app_kit::NSView> {
    let h = HasWindowHandle::window_handle(window).ok()?;
    match h.as_raw() {
        RawWindowHandle::AppKit(a) => Some(unsafe { &*(a.ns_view.as_ptr() as *const objc2_app_kit::NSView) }),
        _ => None,
    }
}

impl Render for TerminalPane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.start(window, cx);
        // VEL-105 step 5b: whether attach is there yet, or why it couldn't open, as the board has it now
        if self.outside.is_some() {
            self.outside = self.board.borrow().terminal_outside(&self.terminal.id);
        }
        forget(&self.rects, A_PANE..A_END);
        a11y::request(window, cx);
        let p = palette(cx).clone();
        let look = look(cx);
        if native() {
            engine::use_look(&look);
        }
        let bg: Hsla = look.background_rgba().into();
        let see_through = look.see_through();
        let host = self.host.clone();
        let host2 = self.host.clone();
        let wid = gpui::Window::window_handle(window).window_id();
        let focused = self.focus.is_focused(window);
        // Let an agent in's picker up over it: its keys are GPUI's, so the terminal doesn't take AppKit's
        let keys = focused && self.letting.is_none();
        let had_focus = self.had_focus.clone();
        let (corner_top, corner_foot) = (self.bare && self.top_round, self.bare);
        let screen = div()
            .id("terminal-screen")
            .relative()
            .flex_1()
            // solid: the slot is the terminal's colour under it too; see-through: Ghostty's own fill only (its padding is
            // the inset round the text), so nothing here adds to it (VEL-206: GPUI's ring and Ghostty's frame blended the
            // same colour differently, a darker band)
            .when(!see_through, |d| d.bg(bg))
            // in a panel: its dark ends at the panel's rounded corners, its foot's and, with no strip over it, its top's
            // (James [80874]: square, it showed past them)
            .when(self.bare, |d| d.rounded_b(pt(Radius::CARD)))
            .when(self.bare && self.top_round, |d| d.rounded_t(pt(Radius::CARD)))
            .track_focus(&self.focus)
            .key_context("Terminal")
            .child(track(&self.rects, A_SCREEN))
            .child(
                canvas(
                    move |_, _, _| clear_covers(wid),
                    move |bounds, _, window, _| {
                        let Some(h) = &host else { return };
                        let Some(parent) = gpui_view(window) else { return };
                        let was_hidden = h.is_hidden();
                        h.place(parent, bounds, window.content_mask().bounds);
                        // the slot's corners that are its panel's: the terminal's own view is cut round them too
                        // (inside the edge: the panel's radius less it, so the two curves run together)
                        let r = f64::from((f32::from(pt(Radius::CARD).to_pixels(window.rem_size())) - EDGE).max(0.));
                        h.round(if corner_top { r } else { 0. }, if corner_foot { r } else { 0. });
                        // GPUI's focus came to the pane: the terminal takes AppKit's keys; it left (or a picker is up over
                        // it): GPUI's view has them. Shown again with the focus (hiding gave the keys back): it takes them
                        // again.
                        if keys != had_focus.get() || (keys && was_hidden) {
                            had_focus.set(keys);
                            if keys {
                                h.take_keys();
                            } else {
                                h.give_back();
                            }
                        }
                    },
                )
                // the slot but its edge (Ghostty's padding is the rest of the inset round its text): a native view is over
                // all GPUI draws, so it stays clear of the panel's edge and the keys' mark on it (sheepgpt: it hid them).
                // Explicit insets, as track()'s, since an absolute child with none starts inside its parent's padding
                // (window points, as the edge's stroke: not scaled by the zoom, so it clears it at every zoom)
                .absolute()
                .top(gpui::px(EDGE))
                .left(gpui::px(EDGE))
                .right(gpui::px(EDGE))
                .bottom(gpui::px(EDGE)),
            )
            // last of all this frame: whatever GPUI drew over the terminal is masked out of it
            .child(
                deferred(
                    canvas(
                        |_, _, _| (),
                        move |_, _, _, _| {
                            if let Some(h) = &host2 {
                                h.set_covers(&covers(wid));
                            }
                        },
                    )
                    .absolute()
                    .size_full(),
                )
                .with_priority(usize::MAX),
            )
            .when_some(self.outside.clone().filter(|_| self.phase == Phase::Live), |d, o| d.child(self.outside_view(&o, cx)))
            .when_some(match self.phase {
                Phase::Closed(code) => Some(code),
                _ => None,
            }, |d, code| d.child(self.closed(code, cx)))
            // an agent let in: the strip at its top right; Let an agent in's picker over it
            .when(self.phase == Phase::Live && self.driver.is_some(), |d| d.child(self.driver_strip(cx)))
            .when(self.phase == Phase::Live && self.letting.is_some(), |d| d.child(self.let_agent_picker(cx)))
            .on_key_down(cx.listener(|v, e: &KeyDownEvent, _, cx| {
                // the next key puts the strip's note away (the key goes on as it would)
                if v.strip_note.take().is_some() {
                    cx.notify();
                }
                if v.letting.is_some() && v.let_key(&e.keystroke, cx) {
                    cx.stop_propagation();
                }
            }))
            .when(self.phase == Phase::Done, |d| {
                d.child(div().absolute().inset_0().flex().items_center().justify_center().text_color(p.dim).child("No terminal open"))
            })
            .when(self.phase == Phase::Unavailable, |d| {
                d.child(
                    div()
                        .absolute()
                        .inset_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_color(gpui::rgb(0xffffff))
                        .opacity(0.7)
                        .child("This terminal's bytes aren't on the board's stream yet"),
                )
            })
            .on_mouse_down(MouseButton::Left, cx.listener(|v, _, window, _| window.focus(&v.focus)));
        // on its own: its bar and its edge; in a panel the panel is the terminal, under the panel's strip (TerminalPane.swift)
        let header = (!self.bare).then(|| self.header(cx));
        div()
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .when(!self.bare, |d| d.border_1().border_color(if focused { p.accent } else { p.edge }).rounded_md())
            .overflow_hidden()
            .child(track(&self.rects, A_PANE))
            .children(header)
            .child(screen)
    }
}

impl Screen for TerminalPane {
    fn rects(&self) -> Rects {
        self.rects.clone()
    }

    fn fragment(&self, _cx: &App) -> Fragment {
        let rects = self.rects.borrow();
        let mut nodes = vec![];
        let mut kids = vec![];
        let mut add = |id: u64, mut n: Node, nodes: &mut Vec<(NodeId, Node)>| {
            if let Some(b) = rects.get(&id) {
                n.set_bounds(arect(*b));
                nodes.push((NodeId(id), n));
                kids.push(NodeId(id));
            }
        };
        let mut t = Node::new(Role::Label);
        t.set_label(format!("{} on {}", self.title(), self.machine()));
        add(A_TITLE, t, &mut nodes);
        for (ix, (_, label)) in self.header_buttons().into_iter().enumerate() {
            let mut b = Node::new(Role::Button);
            b.set_label(label);
            b.add_action(A11yAction::Click);
            add(A_BUTTON0 + ix as u64, b, &mut nodes);
        }
        let mut s = Node::new(Role::Terminal);
        s.set_label(self.name());
        if let Some(h) = &self.host {
            s.set_value(h.screen_text().trim_end().to_string());
        }
        add(A_SCREEN, s, &mut nodes);
        if let Some(o) = self.outside.as_ref().filter(|_| self.phase == Phase::Live) {
            let mut g = Node::new(Role::Group);
            g.set_label(self.outside_words(o));
            add(A_OUTSIDE, g, &mut nodes);
            for (ix, (_, label)) in self.outside_buttons().into_iter().enumerate() {
                let mut b = Node::new(Role::Button);
                b.set_label(label);
                b.add_action(A11yAction::Click);
                add(A_OUTSIDE_BUTTON0 + ix as u64, b, &mut nodes);
            }
        }
        if let Phase::Closed(code) = self.phase {
            let mut c = Node::new(Role::Group);
            c.set_label(format!("The shell ended (exit {code})"));
            add(A_CLOSED, c, &mut nodes);
            for (ix, label) in ["Open again", "Done"].into_iter().enumerate() {
                let mut b = Node::new(Role::Button);
                b.set_label(label);
                b.add_action(A11yAction::Click);
                add(A_CLOSED_BUTTON0 + ix as u64, b, &mut nodes);
            }
        }
        // the strip while an agent is let in (Swift's "terminal-driver"), and its Take back
        if let Some(d) = self.driver.as_ref().filter(|_| self.phase == Phase::Live) {
            let mut g = Node::new(Role::Group);
            g.set_label(driver_words(d));
            add(A_DRIVER, g, &mut nodes);
            let mut b = Node::new(Role::Button);
            b.set_label("Take back");
            b.add_action(A11yAction::Click);
            if let Some(note) = self.strip_note {
                b.set_description(note);
            }
            add(A_TAKE_BACK, b, &mut nodes);
            if let Some(note) = self.strip_note {
                let mut t = Node::new(Role::Label);
                t.set_label(note);
                add(A_STRIP_NOTE, t, &mut nodes);
            }
        }
        // Let an agent in, while it's up: its field and its rows
        if let Some(l) = self.letting.as_ref().filter(|_| self.phase == Phase::Live) {
            let mut dialog = Node::new(Role::Dialog);
            dialog.set_label(format!("Let an agent into {}", self.title()));
            if let Some(note) = &l.note {
                dialog.set_description(note.clone());
            }
            add(A_LET, dialog, &mut nodes);
            let mut f = Node::new(Role::SearchInput);
            f.set_label("Find an agent");
            f.set_value(l.query.clone());
            add(A_LET_FIELD, f, &mut nodes);
            for (pos, (_, _, title)) in l.rows().into_iter().enumerate().take(LET_ROWS) {
                let mut r = Node::new(Role::ListItem);
                r.set_label(title);
                r.set_selected(pos == l.at);
                r.add_action(A11yAction::Click);
                add(A_LET_ROW0 + pos as u64, r, &mut nodes);
            }
        }
        let mut pane = Node::new(Role::Pane);
        pane.set_label(self.name());
        pane.set_children(kids);
        if let Some(b) = rects.get(&A_PANE) {
            pane.set_bounds(arect(*b));
        }
        nodes.push((NodeId(A_PANE), pane));
        Fragment { root: NodeId(A_PANE), nodes, focus: None }
    }

    /// the terminal itself while it has the keyboard; Let an agent in's field while that's up over it
    fn focus(&self, window: &Window, _cx: &App) -> Option<NodeId> {
        let at = if self.letting.is_some() { A_LET_FIELD } else { A_SCREEN };
        (self.focus.is_focused(window) && self.rects.borrow().contains_key(&at)).then_some(NodeId(at))
    }

    /// a Focus on the terminal from outside gives it the keyboard
    fn focus_handles(&self, _cx: &App) -> Vec<(NodeId, FocusHandle)> {
        vec![(NodeId(A_SCREEN), self.focus.clone())]
    }

    fn act(&mut self, req: &accesskit::ActionRequest, cx: &mut Context<Self>) -> bool {
        let id = req.target_node.0;
        if req.action == A11yAction::Focus && id == A_SCREEN {
            return true;
        }
        if req.action != A11yAction::Click || !(A_PANE..A_END).contains(&id) {
            return false;
        }
        if id == A_TAKE_BACK {
            return self.take_back(cx);
        }
        if (A_LET_ROW0..A_LET_ROW0 + LET_ROWS as u64).contains(&id) && self.letting.is_some() {
            self.let_pick((id - A_LET_ROW0) as usize, cx);
            return true;
        }
        let action = if (A_BUTTON0..A_CLOSED).contains(&id) {
            self.header_buttons().get((id - A_BUTTON0) as usize).map(|b| b.0)
        } else if (A_OUTSIDE_BUTTON0..A_OUTSIDE_END).contains(&id) {
            self.outside_buttons().get((id - A_OUTSIDE_BUTTON0) as usize).map(|b| b.0)
        } else if id >= A_CLOSED_BUTTON0 {
            ["terminal.open_again", "terminal.done"].get((id - A_CLOSED_BUTTON0) as usize).copied()
        } else {
            None
        };
        let Some(action) = action else { return false };
        // actions need the window: run on the next frame
        let action = action.to_string();
        cx.defer_in_window(move |v, window, cx| {
            v.run(&action, window, cx);
        });
        true
    }
}

/// a deferred action needing the window, from a context without one (an accessibility click)
trait DeferInWindow<V> {
    fn defer_in_window(&mut self, f: impl FnOnce(&mut V, &mut Window, &mut Context<V>) + 'static);
}

impl<V: 'static> DeferInWindow<V> for Context<'_, V> {
    fn defer_in_window(&mut self, f: impl FnOnce(&mut V, &mut Window, &mut Context<V>) + 'static) {
        let me = self.entity().downgrade();
        let window = WINDOW_OF.with(|w| *w.borrow());
        self.defer(move |cx| {
            if let Some(handle) = window {
                let _ = handle.update(cx, |_, window, cx| {
                    let _ = me.update(cx, |v, cx| f(v, window, cx));
                });
            }
        });
    }
}

thread_local! {
    /// the window the pane last rendered in, for accessibility clicks
    static WINDOW_OF: RefCell<Option<gpui::AnyWindowHandle>> = const { RefCell::new(None) };
    /// what GPUI drew over terminals this frame, by window
    static COVERS: RefCell<HashMap<WindowId, Vec<Bounds<Pixels>>>> = RefCell::new(HashMap::new());
}

/// (dd-panes: a web page's panel clears and reads them too, as a terminal's does)
pub fn clear_covers(w: WindowId) {
    COVERS.with(|c| c.borrow_mut().remove(&w));
}

pub fn covers(w: WindowId) -> Vec<Bounds<Pixels>> {
    COVERS.with(|c| c.borrow().get(&w).cloned().unwrap_or_default())
}

/// Put this in any element drawn over a terminal (a menu, a sheet, a toast): the terminal is masked out where that
/// element is, so it shows, and takes its clicks.
pub fn cover() -> impl IntoElement {
    canvas(
        |_, _, _| (),
        |bounds, _, window, _| {
            let w = gpui::Window::window_handle(window).window_id();
            COVERS.with(|c| c.borrow_mut().entry(w).or_default().push(bounds));
        },
    )
    // its edges, not its content's (an absolute child with no insets starts inside its parent's padding), and a point
    // more for a border: where there's none, that point shows the slot's own background, the terminal's colour
    .absolute()
    .top(gpui::px(-1.))
    .left(gpui::px(-1.))
    .right(gpui::px(-1.))
    .bottom(gpui::px(-1.))
}

/// Records the pane's window (for the accessibility tree's clicks); the demo and the app call it once.
pub fn remember_window(window: &Window) {
    WINDOW_OF.with(|w| *w.borrow_mut() = Some(gpui::Window::window_handle(window)));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn its_actions_are_the_terminals() {
        assert!(actions().iter().all(|a| a.group() == "terminal"));
        let keys = next_actions::Keys::builtin();
        for a in actions() {
            assert!(keys.action(&a.id).is_none(), "{} is keys.toml's already", a.id);
        }
    }

    #[test]
    fn a_session_has_take_over_and_a_shell_doesnt() {
        assert_eq!(buttons(Kind::Session, false)[0].0, "terminal.take_over");
        assert_eq!(buttons(Kind::Session, true)[0].0, "terminal.give_back");
        assert!(buttons(Kind::Shell, true).iter().all(|b| !b.0.starts_with("terminal.take") && b.0 != "terminal.give_back"));
    }

    /// VEL-105 step 5b, dd-termapp: the fixture's terminals with one open in Ghostty, as `outside` says, and what the
    /// pane asks of it. Nothing is opened: the board only says where it is.
    struct Outsider {
        fx: next_board::FixtureBoard,
        outside: std::cell::RefCell<Option<Outside>>,
        asked: std::cell::RefCell<Vec<String>>,
    }

    impl next_board::Board for Outsider {
        fn me(&self) -> String { self.fx.me() }
        fn counts(&self) -> next_board::Counts { self.fx.counts() }
        fn projects(&self) -> Vec<next_board::Project> { self.fx.projects() }
        fn channels(&self) -> Vec<next_board::Channel> { self.fx.channels() }
        fn groups(&self) -> Vec<next_board::Group> { self.fx.groups() }
        fn inbox(&self) -> Vec<next_board::Thread> { self.fx.inbox() }
        fn needs_you(&self) -> Vec<next_board::Thread> { self.fx.needs_you() }
        fn tasks(&self, p: &str) -> Vec<next_board::Task> { self.fx.tasks(p) }
        fn panes(&self) -> Vec<next_board::Pane> { self.fx.panes() }
        fn posts(&self, t: &str) -> Vec<next_board::Post> { self.fx.posts(t) }
        fn reply(&mut self, t: &str, text: &str) -> Option<next_board::Post> { self.fx.reply(t, text) }
        fn read(&mut self, t: &str) { self.fx.read(t) }
        fn terminals(&self) -> Vec<Terminal> { self.fx.terminals() }
        // its stream: never its bytes here, only its end
        fn terminal_stream(&self, _id: &str) -> Option<next_board::TerminalStream> { Some(next_board::terminal_stream::canned().0) }
        fn terminal_outside(&self, _id: &str) -> Option<Outside> { self.outside.borrow().clone() }
        fn bring_outside_forward(&self, id: &str) { self.asked.borrow_mut().push(format!("forward {id}")) }
        fn close_outside(&self, id: &str) { self.asked.borrow_mut().push(format!("close {id}")) }
    }

    #[gpui::test]
    fn a_terminal_open_in_your_own_app_is_a_placeholder_that_says_where(cx: &mut gpui::TestAppContext) {
        use next_board::TerminalApp;
        cx.update(|cx| next_theme::install(cx, "night"));
        let outsider = Rc::new(RefCell::new(Outsider {
            fx: next_board::FixtureBoard::new(),
            outside: std::cell::RefCell::new(Some(Outside { app: TerminalApp::Ghostty, linked: false, failed: None })),
            asked: std::cell::RefCell::new(vec![]),
        }));
        let board: SharedBoard = outsider.clone();
        let shell = board.borrow().terminals()[0].clone();
        let (pane, cx) = cx.add_window_view(|_, cx| TerminalPane::new(board.clone(), shell, cx));
        let nodes = |cx: &mut gpui::VisualTestContext| -> Vec<(u64, String)> {
            cx.run_until_parked();
            cx.update(|window, cx| window.draw(cx).clear());
            let f = cx.update(|_, cx| pane.read(cx).fragment(cx));
            let mut n: Vec<(u64, String)> = f.nodes.iter().map(|(id, n)| (id.0, n.label().unwrap_or_default().to_string())).collect();
            n.sort();
            n
        };
        let run = |cx: &mut gpui::VisualTestContext, action: &str| {
            cx.update(|window, cx| pane.update(cx, |p, cx| p.run(action, window, cx)));
        };
        // while attach isn't there: Opening Ghostty…, its button dim, and only Close in its bar
        let n = nodes(cx);
        assert!(n.contains(&(A_OUTSIDE, "Opening Ghostty…".into())), "{n:?}");
        assert!(n.contains(&(A_OUTSIDE_BUTTON0, "In Ghostty".into())) && n.contains(&(A_OUTSIDE_BUTTON0 + 1, "Close".into())), "{n:?}");
        assert!(n.contains(&(A_BUTTON0, "Close".into())) && !n.iter().any(|(id, _)| *id == A_BUTTON0 + 1), "only Close in its bar: {n:?}");
        pane.read_with(cx, |p, _| {
            assert_eq!(p.subtitle().as_deref(), Some("in Ghostty"));
            assert_eq!(p.phase(), &Phase::Live);
            assert!(p.host().is_none(), "no Ghostty in the pane");
        });
        run(cx, "terminal.outside");
        assert!(outsider.borrow().asked.borrow().is_empty(), "nothing to bring forward yet");
        // attach is there: In Ghostty brings it forward, the first click too, before the pane has drawn again; its title
        *outsider.borrow().outside.borrow_mut() = Some(Outside { app: TerminalApp::Ghostty, linked: true, failed: None });
        run(cx, "terminal.outside");
        let n = nodes(cx);
        assert!(n.contains(&(A_OUTSIDE, "~/vel29 on mac-m4".into())), "{n:?}");
        run(cx, "terminal.close");
        assert_eq!(*outsider.borrow().asked.borrow(), ["forward term_12", "close term_12"], "Close closes both");
        // it couldn't open there: why, and Done
        let why = "Couldn't open it in Ghostty: Your terminal app didn't connect within 30 s.";
        *outsider.borrow().outside.borrow_mut() = Some(Outside { app: TerminalApp::Ghostty, linked: false, failed: Some(why.into()) });
        let n = nodes(cx);
        assert!(n.contains(&(A_OUTSIDE, why.into())) && n.contains(&(A_OUTSIDE_BUTTON0, "Done".into())), "{n:?}");
        run(cx, "terminal.done");
        pane.read_with(cx, |p, _| assert_eq!(p.phase(), &Phase::Done));
    }

    /// What a pane sends its node, in turn: each driver (as next-live's input for a shell this Mac opened, signed).
    #[derive(Default)]
    struct Sent(Mutex<Vec<Option<TermDriver>>>);

    impl TermInput for Sent {
        fn write(&self, _: &[u8]) {}
        fn resize(&self, _: u16, _: u16) {}
        fn driver(&self, to: Option<&TermDriver>) -> bool {
            self.0.lock().unwrap().push(to.cloned());
            true
        }
    }

    /// An input that can't send a driver (an unsigned terminal, or one the node hasn't opened yet).
    struct Refuses;

    impl TermInput for Refuses {
        fn write(&self, _: &[u8]) {}
        fn resize(&self, _: u16, _: u16) {}
    }

    /// A pane drawn in a window over `t`, its stream started.
    fn drawn(cx: &mut gpui::TestAppContext, board: SharedBoard, t: Terminal) -> (Entity<TerminalPane>, &mut gpui::VisualTestContext) {
        cx.update(|cx| next_theme::install(cx, "night"));
        let (v, cx) = cx.add_window_view(|_, cx| TerminalPane::new(board, t, cx));
        v.update_in(cx, |v, window, _| window.focus(&v.focus));
        cx.update(|window, cx| window.draw(cx).clear());
        (v, cx)
    }

    /// A shell on the board's stream this Mac holds: the fixture's canned stream, as a shell, what's sent recorded.
    fn shell(cx: &mut gpui::TestAppContext) -> (Entity<TerminalPane>, &mut gpui::VisualTestContext, Arc<Sent>) {
        let board = next_board::fixture();
        let mut t = board.borrow().terminals().into_iter().find(|t| t.id == "term_11").unwrap();
        t.kind = pb::terminal::Kind::KIND_SHELL.into();
        let (v, cx) = drawn(cx, board, t);
        let sent = Arc::new(Sent::default());
        v.update(cx, |p, _| {
            assert!(p.streamed() && p.phase == Phase::Live);
            p.input = Some(sent.clone() as Arc<dyn TermInput>);
        });
        (v, cx, sent)
    }

    #[gpui::test]
    fn a_live_shell_this_mac_opened_is_let_to_an_agent_and_taken_back(cx: &mut gpui::TestAppContext) {
        let (v, cx, sent) = shell(cx);
        let now = next_board::unix_now();
        assert!(v.read_with(cx, |p, _| p.can_hand_over()));
        assert!(v.update(cx, |p, cx| p.hand_to("@velocity", DriverMode::Type, cx)));
        let d = v.read_with(cx, |p, _| p.driver().cloned()).expect("the strip, once the control went");
        assert_eq!((d.handle.as_str(), d.mode), ("velocity", DriverMode::Type));
        assert!((now + 3600..=now + 3605).contains(&d.until), "an hour: {} from {now}", d.until);
        assert!(driver_words(&d).starts_with("@velocity is typing · until "), "{}", driver_words(&d));
        cx.update(|window, cx| window.draw(cx).clear());
        v.read_with(cx, |p, _| assert!(p.tracked(A_DRIVER).is_some() && p.tracked(A_TAKE_BACK).is_some(), "the strip is drawn"));

        // the node's word is the truth: renewed for reading, then Take back
        let read = TermDriver { handle: "velocity".into(), until: now + 600, mode: DriverMode::Read };
        v.update_in(cx, |p, window, cx| p.on_event(Event::Driver(Some(read.clone())), window, cx));
        assert_eq!(v.read_with(cx, |p, _| p.driver().cloned()), Some(read.clone()));
        assert!(v.update_in(cx, |p, window, cx| p.run("terminal.take_back", window, cx)));
        assert_eq!(v.read_with(cx, |p, _| p.driver().cloned()), None, "taken back at once");
        assert_eq!(*sent.0.lock().unwrap(), vec![Some(d), None]);
        assert!(!v.update_in(cx, |p, window, cx| p.run("terminal.take_back", window, cx)), "nobody to take it from");
        assert_eq!(sent.0.lock().unwrap().len(), 2);

        // it ran out: the node says nobody
        v.update_in(cx, |p, window, cx| {
            p.on_event(Event::Driver(Some(read.clone())), window, cx);
            p.on_event(Event::Driver(None), window, cx);
        });
        assert_eq!(v.read_with(cx, |p, _| p.driver().cloned()), None);

        // a control that didn't go (not signed, not opened yet) sets no strip
        v.update(cx, |p, _| p.input = Some(Arc::new(Refuses) as Arc<dyn TermInput>));
        assert!(!v.update(cx, |p, cx| p.hand_to("velocity", DriverMode::Read, cx)));
        assert!(v.read_with(cx, |p, _| p.driver().is_none()));
        // nor does a Take Back that couldn't go (mid-reattach): the strip keeps naming who's in, and says why under it
        v.update_in(cx, |p, window, cx| p.on_event(Event::Driver(Some(read.clone())), window, cx));
        assert!(!v.update(cx, |p, cx| p.take_back(cx)));
        assert_eq!(v.read_with(cx, |p, _| p.driver().cloned()), Some(read.clone()));

        // ended: no strip, and it can't be handed over
        v.update(cx, |p, cx| {
            p.driver = Some(read);
            p.ended(0, cx);
        });
        v.read_with(cx, |p, _| assert!(p.driver().is_none() && !p.can_hand_over()));
    }

    #[gpui::test]
    fn a_take_back_that_cant_go_says_why_under_the_strip_until_a_key_or_a_while(cx: &mut gpui::TestAppContext) {
        let (v, cx, sent) = shell(cx);
        let read = TermDriver { handle: "velocity".into(), until: next_board::unix_now() + 600, mode: DriverMode::Read };
        let note = |v: &Entity<TerminalPane>, cx: &mut gpui::VisualTestContext| v.read_with(cx, |p, _| p.strip_note());
        // an agent's in, and the shell is reattaching: the control can't go
        v.update(cx, |p, _| p.input = Some(Arc::new(Refuses) as Arc<dyn TermInput>));
        v.update_in(cx, |p, window, cx| p.on_event(Event::Driver(Some(read.clone())), window, cx));
        assert_eq!(note(&v, cx), None);

        // the strip's chip (its click runs this): it says why, under the strip, and the strip keeps naming who's in
        assert!(!v.update_in(cx, |p, window, cx| p.run("terminal.take_back", window, cx)));
        assert_eq!(note(&v, cx), Some(STILL_CONNECTING));
        assert_eq!(v.read_with(cx, |p, _| p.driver().cloned()), Some(read.clone()));
        cx.update(|window, cx| window.draw(cx).clear());
        v.read_with(cx, |p, _| assert!(p.tracked(A_STRIP_NOTE).is_some(), "drawn under the strip"));
        let f = v.read_with(cx, |p, cx| p.fragment(cx));
        let node = |id: u64| f.nodes.iter().find(|(n, _)| *n == NodeId(id)).map(|(_, n)| n.clone()).expect("in the tree");
        assert_eq!(node(A_STRIP_NOTE).label(), Some(STILL_CONNECTING));
        assert_eq!(node(A_TAKE_BACK).description(), Some(STILL_CONNECTING), "VoiceOver hears it on Take back");
        // the next key puts it away
        v.update_in(cx, |p, window, _| window.focus(&p.focus));
        cx.simulate_keystrokes("x");
        assert_eq!(note(&v, cx), None, "a key clears it");

        // its VoiceOver press says it too; a later frame puts it away
        let press = accesskit::ActionRequest { action: A11yAction::Click, target_tree: accesskit::TreeId::ROOT, target_node: NodeId(A_TAKE_BACK), data: None };
        assert!(!v.update(cx, |p, cx| p.act(&press, cx)));
        assert_eq!(note(&v, cx), Some(STILL_CONNECTING));
        cx.executor().advance_clock(STRIP_NOTE_FOR / 2);
        cx.run_until_parked();
        assert_eq!(note(&v, cx), Some(STILL_CONNECTING), "still saying it");
        // a second try keeps its own time: the first's timer doesn't clear it
        assert!(!v.update(cx, |p, cx| p.take_back(cx)));
        cx.executor().advance_clock(STRIP_NOTE_FOR / 2);
        cx.run_until_parked();
        assert_eq!(note(&v, cx), Some(STILL_CONNECTING), "the first's time is up, not the second's");
        cx.executor().advance_clock(STRIP_NOTE_FOR / 2);
        cx.run_until_parked();
        assert_eq!(note(&v, cx), None, "gone after a while");

        // the node's word: the same agent renewed keeps it; nobody puts it away
        assert!(!v.update(cx, |p, cx| p.take_back(cx)));
        let renewed = TermDriver { until: read.until + 600, ..read.clone() };
        v.update_in(cx, |p, window, cx| p.on_event(Event::Driver(Some(renewed)), window, cx));
        assert_eq!(note(&v, cx), Some(STILL_CONNECTING));
        v.update_in(cx, |p, window, cx| p.on_event(Event::Driver(None), window, cx));
        assert_eq!(note(&v, cx), None, "nobody's in now");

        // once the control can go, Take back goes and nothing's said
        v.update(cx, |p, _| p.input = Some(sent.clone() as Arc<dyn TermInput>));
        v.update_in(cx, |p, window, cx| p.on_event(Event::Driver(Some(read.clone())), window, cx));
        v.update(cx, |p, _| p.strip_note = Some(STILL_CONNECTING));
        assert!(v.update_in(cx, |p, window, cx| p.run("terminal.take_back", window, cx)));
        assert_eq!((note(&v, cx), v.read_with(cx, |p, _| p.driver().cloned())), (None, None));
    }

    #[gpui::test]
    fn only_a_live_shell_on_this_macs_stream_can_be_handed_over(cx: &mut gpui::TestAppContext) {
        let board = next_board::fixture();
        // an agent's session: the node takes a driver only on a shell
        let session = board.borrow().terminals().into_iter().find(|t| t.id == "term_11").unwrap();
        let (s, cx) = drawn(cx, board.clone(), session);
        s.read_with(cx, |s, _| assert!(s.streamed() && s.kind() == Kind::Session && !s.can_hand_over()));
        assert!(!s.update_in(cx, |s, window, cx| s.ask_agent(vec!["velocity".into()], None, window, cx)));
        assert!(!s.update(cx, |s, cx| s.hand_to("velocity", DriverMode::Type, cx)));
        // a shell with no stream here: nothing sealed can go
        let local = board.borrow().terminals().into_iter().find(|t| t.id == "term_12").unwrap();
        let l = cx.update(|_, cx| cx.new(|cx| TerminalPane::new(board.clone(), local, cx)));
        l.read_with(cx, |l, _| assert!(l.kind() == Kind::Shell && !l.can_hand_over()));
    }

    #[gpui::test]
    fn let_an_agent_in_picks_by_keys_and_esc_puts_it_away(cx: &mut gpui::TestAppContext) {
        let (v, cx, sent) = shell(cx);
        let agents = vec!["velocity".to_string(), "airlane".into(), "vel29-reply".into()];
        assert!(v.update_in(cx, |p, window, cx| p.ask_agent(agents.clone(), None, window, cx)));
        let titles = |v: &Entity<TerminalPane>, cx: &mut gpui::VisualTestContext| {
            v.read_with(cx, |p, _| p.letting().map(|l| l.rows().into_iter().map(|r| r.2).collect::<Vec<_>>()).unwrap_or_default())
        };
        assert_eq!(titles(&v, cx)[..4], ["Let @velocity type", "Let @velocity read", "Let @airlane type", "Let @airlane read"]);
        cx.update(|window, cx| window.draw(cx).clear());
        v.read_with(cx, |p, _| assert!(p.tracked(A_LET_FIELD).is_some() && p.tracked(A_LET_ROW0 + 5).is_some(), "drawn over the terminal"));
        // typing finds; ↓ moves; ↩ lets that one in, and the picker goes
        cx.simulate_keystrokes("a i r");
        assert_eq!(titles(&v, cx), ["Let @airlane type", "Let @airlane read"]);
        cx.simulate_keystrokes("down enter");
        assert!(v.read_with(cx, |p, _| p.letting().is_none()));
        let d = v.read_with(cx, |p, _| p.driver().cloned()).expect("let in");
        assert_eq!((d.handle.as_str(), d.mode), ("airlane", DriverMode::Read));

        // a number picks while nothing's typed; Esc clears what's typed, then puts it away with nobody let in
        v.update(cx, |p, _| p.driver = None);
        assert!(v.update_in(cx, |p, window, cx| p.ask_agent(agents.clone(), Some(DriverMode::Type), window, cx)));
        assert_eq!(titles(&v, cx), ["Let @velocity type", "Let @airlane type", "Let @vel29-reply type"], "Let an Agent Type…'s");
        cx.simulate_keystrokes("3");
        assert_eq!(v.read_with(cx, |p, _| p.driver().map(|d| d.handle.clone())).as_deref(), Some("vel29-reply"));
        assert!(v.update_in(cx, |p, window, cx| p.ask_agent(agents.clone(), None, window, cx)));
        cx.simulate_keystrokes("x escape");
        assert!(v.read_with(cx, |p, _| p.letting().is_some_and(|l| l.query.is_empty())), "Esc cleared what's typed");
        cx.simulate_keystrokes("escape");
        assert!(v.read_with(cx, |p, _| p.letting().is_none()), "then put it away");
        assert_eq!(sent.0.lock().unwrap().len(), 2, "nobody let in by Esc");
        assert!(!v.update_in(cx, |p, window, cx| p.ask_agent(vec![], None, window, cx)), "nobody to offer");

        // a pick whose control can't go yet (not opened, or reattaching): the picker stays up and says why; the next key
        // clears the note
        v.update(cx, |p, _| p.driver = None);
        v.update(cx, |p, _| p.input = Some(Arc::new(Refuses) as Arc<dyn TermInput>));
        assert!(v.update_in(cx, |p, window, cx| p.ask_agent(agents.clone(), None, window, cx)));
        cx.simulate_keystrokes("enter");
        let note = v.read_with(cx, |p, _| p.letting().and_then(|l| l.note.clone())).expect("still up, saying why");
        assert_eq!(note, "@velocity wasn't let in: the shell is still connecting. Try again in a moment.");
        assert!(v.read_with(cx, |p, _| p.driver().is_none()), "no strip for a control that didn't go");
        cx.simulate_keystrokes("down");
        assert!(v.read_with(cx, |p, _| p.letting().is_some_and(|l| l.note.is_none() && l.at == 1)), "a key clears it");
    }

    /// The node's word comes in the stream with the bytes, in order, and before it closes.
    #[test]
    fn the_stream_brings_the_nodes_word_on_who_drives() {
        let (tx, rx) = std::sync::mpsc::channel();
        let d = TermDriver { handle: "velocity".into(), until: 4_600, mode: DriverMode::Type };
        for f in [TermFrame::Bytes(b"a".to_vec()), TermFrame::Driver(Some(d.clone())), TermFrame::Driver(None), TermFrame::Closed(0)] {
            tx.send(f).unwrap();
        }
        let heard = Arc::new(Mutex::new(vec![]));
        let (h1, h2, h3) = (heard.clone(), heard.clone(), heard.clone());
        pump(
            rx,
            move |b| h1.lock().unwrap().push(format!("bytes {}", String::from_utf8_lossy(&b))),
            || false,
            move |c| h2.lock().unwrap().push(format!("closed {c}")),
            move |d| h3.lock().unwrap().push(format!("driver {:?}", d.map(|d| d.words()))),
        );
        assert_eq!(*heard.lock().unwrap(), ["bytes a", "driver Some(\"@velocity is typing\")", "driver None", "closed 0"]);
    }

    #[gpui::test]
    fn the_pane_reads_its_terminal_from_the_board(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| next_theme::install(cx, "night"));
        let board = next_board::fixture();
        let v = cx.update(|cx| view(board.clone(), cx));
        v.read_with(cx, |v, _| {
            assert_eq!(v.kind(), Kind::Shell);
            assert_eq!(v.title(), "~/vel29");
            assert_eq!(v.machine(), "mac-m4");
        });
        let session = board.borrow().terminals()[1].clone();
        let s = cx.update(|cx| cx.new(|cx| TerminalPane::new(board, session, cx)));
        s.read_with(cx, |s, _| {
            assert_eq!(s.kind(), Kind::Session);
            assert_eq!(s.title(), "@velocity's session");
            assert!(!s.keys_on);
        });
    }
}
