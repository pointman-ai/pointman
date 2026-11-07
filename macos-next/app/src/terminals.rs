//! The window's terminals (next-terminal): the Terminals screen, and the terminal beside the open thread on the
//! window's right, as the SwiftUI app has its panel. Mac only, as Ghostty's view is: elsewhere this is the same API
//! with nothing in it, so the window builds and tests there too.

use gpui::{AnyElement, AnyView, App, EntityId, FocusHandle, Window, WindowId};
use next_actions::Keys;
use next_board::SharedBoard;
use next_theme::settings::Settings;

#[cfg(target_os = "macos")]
pub use mac::Terminals;
#[cfg(not(target_os = "macos"))]
pub use elsewhere::Terminals;

/// What Root knows that Show Terminal needs.
pub struct Here<'a> {
    pub board: &'a SharedBoard,
    pub window: WindowId,
    /// the Terminals screen is open
    pub on_screen: bool,
    /// another full-window screen is (Files, Traces…): no thread to put a terminal beside
    pub other_view: bool,
    /// who posts in the open thread
    pub authors: Vec<String>,
}

#[cfg(target_os = "macos")]
mod mac {
    use gpui::{Entity, Focusable, IntoElement};

    use super::*;
    use next_terminal::{Phase, TerminalPane, TerminalsView};

    #[derive(Default)]
    pub struct Terminals {
        /// the Terminals screen, made when its sidebar row is first opened
        view: Option<Entity<TerminalsView>>,
        /// the terminal beside the open thread (Show Terminal opens it)
        beside: Option<Entity<TerminalPane>>,
    }

    impl Terminals {
        pub fn register(keys: &mut Keys) {
            keys.register(next_terminal::actions());
        }

        pub fn set_settings(s: &Settings, cx: &mut App) {
            next_terminal::set_settings(s, cx);
        }

        /// whether a terminal has the keyboard
        pub fn focused(window: &Window, cx: &App) -> bool {
            next_terminal::focused(window, cx).is_some()
        }

        /// An action of the window's while a terminal has the keyboard: zoom is its text's (keys.toml). None: not
        /// the terminal's.
        pub fn run_focused(id: &str, window: &mut Window, cx: &mut App) -> Option<bool> {
            let t = next_terminal::focused(window, cx)?;
            let own = match id {
                "view.zoom_in" => "terminal.font_bigger",
                "view.zoom_out" => "terminal.font_smaller",
                "view.actual_size" => "terminal.font_reset",
                _ => return None,
            };
            Some(t.update(cx, |t, cx| t.run(own, window, cx)))
        }

        /// One of the terminal's own actions (terminal.*), on the one with the keys, else the one on screen.
        pub fn run(&self, id: &str, on_screen: bool, other_view: bool, window: &mut Window, cx: &mut App) -> bool {
            let pane = next_terminal::focused(window, cx).or_else(|| self.shown(on_screen, other_view, cx));
            pane.is_some_and(|p| p.update(cx, |p, cx| p.run(id, window, cx)))
        }

        /// Show Terminal (⌃`): the Terminals screen's terminal takes the keys; elsewhere, the terminal beside the open
        /// thread does (opened the first time: the session of an agent who posts in the thread, else the board's first).
        /// Err: why not.
        pub fn show(&mut self, here: Here, window: &mut Window, cx: &mut App) -> Result<(), String> {
            if here.on_screen {
                let v = self.view.clone().ok_or("No terminals open on your machines")?;
                v.update(cx, |v, cx| v.open(window, cx));
                return Ok(());
            }
            if here.other_view {
                return Err("Open a thread to put a terminal beside it".into());
            }
            if self.beside.is_none() {
                let all = here.board.borrow().terminals();
                let t = all
                    .iter()
                    .find(|t| t.agent.as_option().is_some_and(|a| here.authors.contains(&a.name)))
                    .or_else(|| all.first())
                    .cloned()
                    .ok_or("No terminals open on your machines")?;
                self.beside = Some(next_terminal::pane(here.board, &t, here.window, cx));
            }
            if let Some(p) = &self.beside {
                next_terminal::remember_window(window);
                window.focus(&p.focus_handle(cx));
            }
            Ok(())
        }

        /// The Terminals screen, made the first time (and given to the window's accessibility tree).
        pub fn screen(&mut self, board: &SharedBoard, window: WindowId, cx: &mut App) -> (AnyView, FocusHandle) {
            let v = self.view.get_or_insert_with(|| {
                let v = next_terminal::terminals_view(board.clone(), cx);
                next_ui::a11y::add_screen_for(cx, window, &v);
                v
            });
            (v.clone().into(), v.focus_handle(cx))
        }

        /// The terminal on screen now: the Terminals screen's, or the one beside the thread.
        fn shown(&self, on_screen: bool, other_view: bool, cx: &App) -> Option<Entity<TerminalPane>> {
            if on_screen {
                self.view.as_ref().and_then(|v| v.read(cx).pane().cloned())
            } else if other_view {
                None
            } else {
                self.beside.clone()
            }
        }

        /// A terminal the window doesn't draw now (the screen moved on) can't keep the keyboard: GPUI would still say
        /// it has it, and every key without ⌘ would go nowhere. True: one had it, and lost it.
        pub fn unfocus_hidden(&self, on_screen: bool, other_view: bool, keep: &FocusHandle, window: &mut Window, cx: &App) -> bool {
            let Some(f) = next_terminal::focused(window, cx) else { return false };
            if self.shown(on_screen, other_view, cx).is_some_and(|s| s == f) {
                return false;
            }
            window.focus(keep);
            true
        }

        /// The screens the window shows of these now, for its accessibility tree (`a11y::show_only`).
        pub fn shown_ids(&self, on_screen: bool, other_view: bool, cx: &App) -> Vec<EntityId> {
            self.shown(on_screen, other_view, cx).map(|p| p.entity_id()).into_iter().collect()
        }

        /// The terminal beside the thread, to draw; one you said Done to goes.
        pub fn beside(&mut self, cx: &App) -> Option<AnyView> {
            if self.beside.as_ref().is_some_and(|t| *t.read(cx).phase() == Phase::Done) {
                self.beside = None;
            }
            self.beside.clone().map(Into::into)
        }

        /// The frame's last element: a terminal it didn't draw comes off the window.
        pub fn sweep() -> Option<AnyElement> {
            Some(next_terminal::sweep().into_any_element())
        }

        #[cfg(test)]
        pub fn beside_pane(&self) -> Option<Entity<TerminalPane>> {
            self.beside.clone()
        }
    }
}

#[cfg(not(target_os = "macos"))]
mod elsewhere {
    use super::*;

    /// No terminals here: Ghostty's view is the Mac's.
    #[derive(Default)]
    pub struct Terminals;

    impl Terminals {
        pub fn register(_: &mut Keys) {}
        pub fn set_settings(_: &Settings, _: &mut App) {}
        pub fn focused(_: &Window, _: &App) -> bool {
            false
        }
        pub fn run_focused(_: &str, _: &mut Window, _: &mut App) -> Option<bool> {
            None
        }
        pub fn run(&self, _: &str, _: bool, _: bool, _: &mut Window, _: &mut App) -> bool {
            false
        }
        pub fn show(&mut self, _: Here, _: &mut Window, _: &mut App) -> Result<(), String> {
            Err("Terminals are on the Mac".into())
        }
        pub fn screen(&mut self, _: &SharedBoard, _: WindowId, cx: &mut App) -> (AnyView, FocusHandle) {
            use gpui::AppContext;
            let v = cx.new(|_| Nothing);
            (v.into(), cx.focus_handle())
        }
        pub fn unfocus_hidden(&self, _: bool, _: bool, _: &FocusHandle, _: &mut Window, _: &App) -> bool {
            false
        }
        pub fn shown_ids(&self, _: bool, _: bool, _: &App) -> Vec<EntityId> {
            vec![]
        }
        pub fn beside(&mut self, _: &App) -> Option<AnyView> {
            None
        }
        pub fn sweep() -> Option<AnyElement> {
            None
        }
    }

    struct Nothing;

    impl gpui::Render for Nothing {
        fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl gpui::IntoElement {
            use gpui::{ParentElement, Styled};
            gpui::div().size_full().flex().items_center().justify_center().child("Terminals are on the Mac")
        }
    }
}
