//! Mac only: Ghostty is hosted as an NSView. On other platforms this crate is empty, so the workspace builds
//! and tests there without it (`next-terminal` has no users in the app yet).
#![cfg(target_os = "macos")]

//! The terminal pane: Ghostty's own view (libghostty, the GhosttyKit the SwiftUI app links) hosted in a GPUI element,
//! under the pane's header. host.rs has the hosting (placement, focus, ⌘ keys, overlays); engine.rs the one Ghostty
//! app; pty.rs the demo's local shell; ghostty.rs the C API.
//!
//! What the pane gives the app:
//!   - `view(board, cx)`: the first terminal the board lists, live (a shell runs on a local pty until the stream's
//!     bytes come through the board).
//!   - `actions()`: its own actions; `TerminalPane::run(id)` does them, and the app's keys and menus reach it while it
//!     has the focus (its key context is "Terminal": the app takes only ⌘ keys there, as keys.toml says).
//!   - `cover()`: an element any overlay puts in itself so the terminal is masked out under it.
//!   - an accessibility tree in 140000–149999.

pub mod engine;
pub mod ghostty;
pub mod host;
pub mod pty;

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use futures::StreamExt;
use gpui::{
    AnyElement, App, Bounds, Context, Entity, FocusHandle, Focusable, Hsla, IntoElement, MouseButton, Pixels, Render,
    SharedString, Window, WindowId, canvas, deferred, div, prelude::*, rems,
};
use next_actions::Action;
use next_board::{SharedBoard, Terminal, pb};
use next_theme::palette;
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
pub const A_END: u64 = 150_000;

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
    focus: FocusHandle,
    rects: Rects,
    started: bool,
    /// GPUI's focus as the last paint saw it: the keys follow its changes (GPUI's own focus callbacks fire only while
    /// the window is active, gpui window.rs `draw`; this sees a change made while it isn't, too)
    had_focus: Rc<std::cell::Cell<bool>>,
    /// which terminal the pane shows now: events from one it closed (late, from Ghostty's queue) are dropped
    generation: u64,
    pub stats: Stats,
}

/// The pane, on the first terminal the board lists.
pub fn view(board: SharedBoard, cx: &mut App) -> Entity<TerminalPane> {
    let terminal = board.borrow().terminals().into_iter().next().unwrap_or_default();
    cx.new(|cx| TerminalPane::new(board, terminal, cx))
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
            focus: cx.focus_handle(),
            rects: Rects::default(),
            started: false,
            had_focus: Rc::default(),
            generation: 0,
            stats: Stats::default(),
        }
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

    /// A new terminal in the pane: Ghostty's view and a fresh shell.
    fn open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (tx, mut rx) = futures::channel::mpsc::unbounded();
        let pty = match pty::Pty::spawn(self.terminal.folder.as_deref()) {
            Ok(p) => Arc::new(p),
            Err(e) => {
                eprintln!("next-terminal: no shell: {e}");
                self.phase = Phase::Closed(-1);
                return;
            }
        };
        let host = Rc::new(host::Host::new(pty.clone() as Arc<dyn host::Io>, tx.clone(), 0.0));
        let feeder = host.feeder();
        let exit_tx = tx.clone();
        pty.pump(feeder, move |code, _ms| {
            let _ = exit_tx.unbounded_send(Event::Exited(code));
        });
        self.host = Some(host);
        self.pty = Some(pty);
        self.had_focus.set(false);
        self.phase = Phase::Live;
        self.title = None;
        self.generation += 1;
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
                } else if !on && !has && self.focus.is_focused(window) {
                    window.blur();
                }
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
            Event::Exited(code) => {
                if let Some(h) = &self.host {
                    h.exited(code as u32, 0);
                }
                self.phase = Phase::Closed(code);
            }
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
                self.keys_on = true;
                window.focus(&self.focus);
                true
            }
            "terminal.give_back" if self.kind == Kind::Session => {
                self.keys_on = false;
                true
            }
            "terminal.clear" => bind("clear_screen"),
            "terminal.font_bigger" => bind("increase_font_size:1"),
            "terminal.font_smaller" => bind("decrease_font_size:1"),
            "terminal.font_reset" => bind("reset_font_size"),
            "terminal.copy" => bind("copy_to_clipboard"),
            "terminal.paste" => bind("paste_from_clipboard"),
            "terminal.close" => {
                if let Some(p) = &self.pty {
                    p.hang_up();
                }
                true
            }
            "terminal.open_again" => {
                // as the board has it now (its folder may have changed)
                let fresh = self.board.borrow().terminals().into_iter().find(|t| t.id == self.terminal.id);
                if let Some(t) = fresh {
                    self.terminal = t;
                }
                self.host = None;
                self.pty = None;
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
            // keys.toml's: the agent picker and taking the terminal back are the app's (they need the thread)
            "terminal.let_agent" | "terminal.take_back" => false,
            _ => false,
        };
        cx.notify();
        done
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
        for (ix, (id, label)) in buttons(self.kind, self.keys_on).into_iter().enumerate() {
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

    /// The program ended: over the terminal, so it covers it (and proves an overlay can).
    fn closed(&self, code: i32, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx).clone();
        let why = if code == 0 { "The shell has ended.".to_string() } else { format!("The shell ended (exit {code}).") };
        let button = |ix: u64, id: &'static str, label: &'static str, cx: &mut Context<Self>| {
            div()
                .id(SharedString::from(id))
                .relative()
                .px(rems(0.75))
                .py(rems(0.25))
                .rounded_md()
                .bg(p.surface)
                .border_1()
                .border_color(p.edge)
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
            .gap(rems(0.75))
            .bg(gpui::rgba(0x000000c0))
            .text_color(gpui::rgb(0xffffff))
            .child(cover())
            .child(track(&self.rects, A_CLOSED))
            .child(why)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap(rems(0.75))
                    .text_color(p.text)
                    .child(button(0, "terminal.open_again", "Open again", cx))
                    .child(button(1, "terminal.done", "Done", cx)),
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
        forget(&self.rects, A_PANE..A_END);
        a11y::request(window, cx);
        let p = palette(cx).clone();
        let bg: Hsla = gpui::rgb(0x0e1015).into();
        let host = self.host.clone();
        let host2 = self.host.clone();
        let wid = gpui::Window::window_handle(window).window_id();
        let focused = self.focus.is_focused(window);
        let had_focus = self.had_focus.clone();
        let screen = div()
            .id("terminal-screen")
            .relative()
            .flex_1()
            .bg(bg)
            .track_focus(&self.focus)
            .key_context("Terminal")
            .child(track(&self.rects, A_SCREEN))
            .child(
                canvas(
                    move |_, _, _| clear_covers(wid),
                    move |bounds, _, window, _| {
                        let Some(h) = &host else { return };
                        let Some(parent) = gpui_view(window) else { return };
                        h.place(parent, bounds, window.content_mask().bounds);
                        // GPUI's focus came to the pane: the terminal takes AppKit's keys; it left: GPUI's view has them
                        if focused != had_focus.get() {
                            had_focus.set(focused);
                            if focused {
                                h.take_keys();
                            } else {
                                h.give_back();
                            }
                        }
                    },
                )
                .absolute()
                .size_full(),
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
            .when_some(match self.phase {
                Phase::Closed(code) => Some(code),
                _ => None,
            }, |d, code| d.child(self.closed(code, cx)))
            .when(self.phase == Phase::Done, |d| {
                d.child(div().absolute().inset_0().flex().items_center().justify_center().text_color(p.dim).child("No terminal open"))
            })
            .on_mouse_down(MouseButton::Left, cx.listener(|v, _, window, _| window.focus(&v.focus)));
        div()
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .border_1()
            .border_color(if focused { p.accent } else { p.edge })
            .rounded_md()
            .overflow_hidden()
            .child(track(&self.rects, A_PANE))
            .child(self.header(cx))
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
        for (ix, (_, label)) in buttons(self.kind, self.keys_on).into_iter().enumerate() {
            let mut b = Node::new(Role::Button);
            b.set_label(label);
            b.add_action(A11yAction::Click);
            add(A_BUTTON0 + ix as u64, b, &mut nodes);
        }
        let mut s = Node::new(Role::Terminal);
        s.set_label("Terminal");
        if let Some(h) = &self.host {
            s.set_value(h.screen_text().trim_end().to_string());
        }
        add(A_SCREEN, s, &mut nodes);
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
        let mut pane = Node::new(Role::Pane);
        pane.set_label(format!("Terminal: {}", self.title()));
        pane.set_children(kids);
        if let Some(b) = rects.get(&A_PANE) {
            pane.set_bounds(arect(*b));
        }
        nodes.push((NodeId(A_PANE), pane));
        Fragment { root: NodeId(A_PANE), nodes, focus: None }
    }

    fn act(&mut self, req: &accesskit::ActionRequest, cx: &mut Context<Self>) -> bool {
        let id = req.target_node.0;
        if req.action != A11yAction::Click || !(A_PANE..A_END).contains(&id) {
            return false;
        }
        let action = if (A_BUTTON0..A_CLOSED).contains(&id) {
            buttons(self.kind, self.keys_on).get((id - A_BUTTON0) as usize).map(|b| b.0)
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

fn clear_covers(w: WindowId) {
    COVERS.with(|c| c.borrow_mut().remove(&w));
}

fn covers(w: WindowId) -> Vec<Bounds<Pixels>> {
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
