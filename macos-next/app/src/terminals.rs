//! The window's terminals (next-terminal): the Terminals screen, and the terminal beside the open thread on the
//! window's right, as the SwiftUI app has its panel. Mac only, as Ghostty's view is: elsewhere this is the same API
//! with nothing in it, so the window builds and tests there too.

use gpui::{AnyElement, AnyView, App, EntityId, FocusHandle, Window, WindowId};
use next_actions::hints::Hints;
use next_actions::Keys;
use next_board::{DriverMode, Member, Post, SharedBoard, pb};
use next_theme::settings::Settings;

#[cfg(target_os = "macos")]
pub use mac::Terminals;
#[cfg(target_os = "macos")]
pub use next_terminal::{PanelEvent, TerminalPanelView as TerminalPanel};
#[cfg(not(target_os = "macos"))]
pub use elsewhere::{PanelEvent, TerminalPanel, Terminals};

use serde_json::{Map, Value};

/// Take Back's status where there's nobody let into the terminal
pub const NOBODY_IN: &str = "No agent is in the terminal to take it back from";
/// Take Back's status where an agent is in but the control can't go now (the shell is reattaching): the strip's words
#[cfg(target_os = "macos")]
pub use next_terminal::STILL_CONNECTING;
#[cfg(not(target_os = "macos"))]
pub const STILL_CONNECTING: &str = "Can't take the terminal back yet: the shell is still connecting. Try again in a moment.";

/// Why Take Back didn't go: an agent still named in the strip means the control couldn't go yet, else nobody's in.
pub fn take_back_why(someone_in: bool) -> &'static str {
    if someone_in { STILL_CONNECTING } else { NOBODY_IN }
}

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
    /// the terminals the window's terminal panels show (each terminal is in one place at a time)
    pub in_panels: Vec<String>,
}

/// Agents a shell can be handed to (AppModel.handOverAgents): those who posted in the thread first, the latest to post
/// first, then the rest by handle; agents only, never a session's own member (one with a parent agent).
pub fn hand_over_agents(members: &[Member], posts: &[Post]) -> Vec<String> {
    let mut order: Vec<&str> = vec![];
    for p in posts.iter().rev() {
        if let Some(a) = p.author.as_option()
            && !order.contains(&a.name.as_str())
        {
            order.push(a.name.as_str());
        }
    }
    let mut agents: Vec<&Member> = members
        .iter()
        .filter(|m| m.kind == pb::member::Kind::KIND_AGENT && !m.session.as_option().is_some_and(|s| s.parent.as_option().is_some()))
        .collect();
    let at = |m: &Member| order.iter().position(|h| *h == m.handle).unwrap_or(usize::MAX);
    agents.sort_by(|a, b| at(*a).cmp(&at(*b)).then_with(|| a.handle.cmp(&b.handle)));
    agents.into_iter().map(|m| m.handle.clone()).collect()
}

/// A terminal panel's ⋯ menu row for an agent in its shell (TerminalHandOverItems).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum HandOver {
    /// Take Back from @x
    TakeBack,
    /// Let an Agent Read… or Type…: Let an agent in's picker, that way only
    Let(DriverMode),
}

/// What Show Terminal did.
#[derive(Debug, PartialEq)]
pub enum Shown {
    /// a terminal has the keys
    Keys,
    /// the terminal it would show is in a terminal panel (its id): that panel takes the keys
    InPanel(String),
}

#[cfg(target_os = "macos")]
mod mac {
    use gpui::{Entity, Focusable, IntoElement};

    use super::*;
    use next_terminal::{Phase, TerminalPane, TerminalPanelView, TerminalsView};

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

        /// your terminal panes' settings (theme, opacity), for every pane's look
        pub fn set_terminal_config(c: &next_board::TerminalConfig, cx: &mut App) {
            next_terminal::set_terminal_config(c, cx);
        }

        /// whether a terminal has the keyboard
        pub fn focused(window: &Window, cx: &App) -> bool {
            next_terminal::focused(window, cx).is_some()
        }

        /// the keys that act on the terminal with the keyboard, for the hints bar (MB-1254)
        pub fn key_hints<'k>(keys: &'k Keys, window: &Window, cx: &App) -> Option<Hints<'k>> {
            next_terminal::focused(window, cx).map(|t| t.read(cx).key_hints(keys))
        }

        /// a terminal panel's: its terminal's, or Open a terminal's
        pub fn panel_hints<'k>(v: &Entity<TerminalPanelView>, keys: &'k Keys, cx: &App) -> Hints<'k> {
            v.read(cx).key_hints(keys, cx)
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
        /// thread does (opened the first time: the session of an agent who posts in the thread, else the board's first),
        /// unless a terminal panel shows that one: then that panel does. Err: why not.
        pub fn show(&mut self, here: Here, window: &mut Window, cx: &mut App) -> Result<Shown, String> {
            if here.on_screen {
                let v = self.view.clone().ok_or("No terminals open on your machines")?;
                v.update(cx, |v, cx| v.open(window, cx));
                return Ok(Shown::Keys);
            }
            if here.other_view {
                return Err("Open a channel to put a terminal beside it".into());
            }
            if self.beside.is_none() {
                let all = here.board.borrow().terminals();
                let t = all
                    .iter()
                    .find(|t| t.agent.as_option().is_some_and(|a| here.authors.contains(&a.name)))
                    .or_else(|| all.first())
                    .cloned()
                    .ok_or("No terminals open on your machines")?;
                if here.in_panels.contains(&t.id) {
                    return Ok(Shown::InPanel(t.id));
                }
                self.beside = Some(next_terminal::pane(here.board, &t, here.window, cx));
            }
            if let Some(p) = &self.beside {
                next_terminal::remember_window(window);
                window.focus(&p.focus_handle(cx));
            }
            Ok(Shown::Keys)
        }

        /// The terminal an action is for (Swift's focusedTerminal): `panel`'s (its ⋯ menu's, or the focused panel's when
        /// no terminal has the keys), else the one with the keys, else the one on screen.
        fn target(&self, panel: Option<&Entity<TerminalPanelView>>, on_screen: bool, other_view: bool, window: &Window, cx: &App) -> Option<Entity<TerminalPane>> {
            panel
                .and_then(|v| v.read(cx).pane().cloned())
                .or_else(|| next_terminal::focused(window, cx))
                .or_else(|| self.shown(on_screen, other_view, cx))
        }

        /// Let an Agent into the Terminal… (⌃⌘A): its picker over that terminal, offering `agents` (the thread's
        /// first), `only` one way in. Err: why not (MacActions: only a shell that can be handed over).
        #[allow(clippy::too_many_arguments)]
        pub fn let_agent(
            &self,
            agents: Vec<String>,
            only: Option<DriverMode>,
            panel: Option<&Entity<TerminalPanelView>>,
            on_screen: bool,
            other_view: bool,
            window: &mut Window,
            cx: &mut App,
        ) -> Result<(), String> {
            let pane = self.target(panel, on_screen, other_view, window, cx).ok_or("Open a shell to let an agent into it")?;
            if !pane.read(cx).can_hand_over() {
                return Err("Only a live shell this Mac opened can let an agent in".into());
            }
            if agents.is_empty() {
                return Err("No agents to let in".into());
            }
            pane.update(cx, |p, cx| p.ask_agent(agents, only, window, cx));
            Ok(())
        }

        /// Take Back the Terminal: from the agent let into that terminal. Err: why not (nobody's in it, or the control
        /// can't go yet).
        pub fn take_back(&self, panel: Option<&Entity<TerminalPanelView>>, on_screen: bool, other_view: bool, window: &mut Window, cx: &mut App) -> Result<(), String> {
            let pane = self.target(panel, on_screen, other_view, window, cx).ok_or(NOBODY_IN)?;
            if pane.update(cx, |p, cx| p.take_back(cx)) {
                return Ok(());
            }
            // an agent is in, but the control can't go now (the shell is reattaching): say that, not that nobody's in
            Err(take_back_why(pane.read(cx).driver().is_some()).into())
        }

        /// A terminal panel shows this terminal now: the terminal beside the thread lets it go, if it's that one.
        pub fn let_go(&mut self, id: &str, cx: &App) {
            if self.beside.as_ref().is_some_and(|p| p.read(cx).id() == id) {
                self.beside = None;
            }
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
        pub fn unfocus_hidden(&self, on_screen: bool, other_view: bool, in_panels: &[EntityId], keep: &FocusHandle, window: &mut Window, cx: &App) -> bool {
            let Some(f) = next_terminal::focused(window, cx) else { return false };
            if self.shown(on_screen, other_view, cx).is_some_and(|s| s == f) || in_panels.contains(&f.entity_id()) {
                return false;
            }
            window.focus(keep);
            true
        }

        /// The screens the window shows of these now, for its accessibility tree (`a11y::show_only`).
        pub fn shown_ids(&self, on_screen: bool, other_view: bool, cx: &App) -> Vec<EntityId> {
            self.shown(on_screen, other_view, cx).map(|p| p.entity_id()).into_iter().collect()
        }

        /// The terminal beside the thread, to draw (on its own: its bar and edge); one you said Done to goes.
        pub fn beside(&mut self, cx: &mut App) -> Option<AnyView> {
            if self.beside.as_ref().is_some_and(|t| *t.read(cx).phase() == Phase::Done) {
                self.beside = None;
            }
            if let Some(t) = &self.beside {
                t.update(cx, |t, _| t.set_bare(false));
            }
            self.beside.clone().map(Into::into)
        }

        /// How many are open with their program still going.
        pub fn live(cx: &App) -> usize {
            next_terminal::live(cx)
        }

        /// The frame's last element: a terminal it didn't draw comes off the window.
        pub fn sweep() -> Option<AnyElement> {
            Some(next_terminal::sweep().into_any_element())
        }

        /// For an element drawn over the panels (a menu): a terminal under it is masked out there, and a file's Mac
        /// view (a video's player) comes off, its frame drawn in its place (VEL-147).
        pub fn cover() -> Option<AnyElement> {
            use gpui::{ParentElement, Styled};
            Some(
                gpui::div()
                    .absolute()
                    .inset_0()
                    .child(next_terminal::cover())
                    .child(next_files::native::cover())
                    .into_any_element(),
            )
        }

        #[cfg(test)]
        pub fn beside_pane(&self) -> Option<Entity<TerminalPane>> {
            self.beside.clone()
        }
    }

    /// A terminal panel, at Open a terminal (`spec`: what a layout says it had, the Mac app's `pane`).
    pub fn new_panel(board: &SharedBoard, spec: Option<Map<String, Value>>, cx: &mut App) -> Entity<TerminalPanelView> {
        next_terminal::terminal_panel(board.clone(), spec.map(next_terminal::Spec), cx)
    }

    /// its bar's title: the terminal's, else "Terminal"
    pub fn panel_title(v: &Entity<TerminalPanelView>, cx: &App) -> String {
        v.read(cx).title(cx)
    }

    /// what a layout keeps of it (the Mac app's `pane`): what it opened last
    pub fn panel_spec(v: &Entity<TerminalPanelView>, cx: &App) -> Option<Map<String, Value>> {
        v.read(cx).spec().map(|s| s.0.clone())
    }

    /// the pane it shows, for the window's accessibility tree and the keys
    pub fn panel_pane(v: &Entity<TerminalPanelView>, cx: &App) -> Option<EntityId> {
        v.read(cx).pane().map(|p| p.entity_id())
    }

    /// the terminal it shows (its id)
    pub fn panel_shows(v: &Entity<TerminalPanelView>, cx: &App) -> Option<String> {
        v.read(cx).shows(cx)
    }

    /// another place shows this terminal now: the panel lets it go
    pub fn panel_let_go(v: &Entity<TerminalPanelView>, id: &str, cx: &mut App) {
        v.update(cx, |v, cx| v.let_go(id, cx));
    }

    /// a terminal opened for this panel elsewhere (an agent's shell, VEL-85): it shows once it's this app's
    pub fn panel_wait_for(v: &Entity<TerminalPanelView>, id: &str, cx: &mut App) {
        v.update(cx, |v, cx| v.wait_for(id, cx));
    }

    /// Machines' Open terminal (VEL-146): a new shell on that machine in the panel, as its "Shell on …" row opens one
    pub fn panel_open_shell(v: &Entity<TerminalPanelView>, machine: &str, window: &mut Window, cx: &mut App) {
        v.update(cx, |v, cx| v.open_shell_on(machine, window, cx));
    }

    /// what its strip says under the title (the pane has no bar of its own in a panel): the path, a session's keys
    pub fn panel_subtitle(v: &Entity<TerminalPanelView>, cx: &App) -> Option<String> {
        v.read(cx).pane().and_then(|p| p.read(cx).subtitle())
    }

    /// its strip's Take Over or Give Back, on an agent's session: (action, label)
    pub fn panel_keys(v: &Entity<TerminalPanelView>, cx: &App) -> Option<(&'static str, &'static str)> {
        v.read(cx).pane().and_then(|p| p.read(cx).keys_button())
    }

    /// one of its terminal's actions, from its strip
    pub fn panel_run(v: &Entity<TerminalPanelView>, id: &str, window: &mut Window, cx: &mut App) -> bool {
        let Some(p) = v.read(cx).pane().cloned() else { return false };
        p.update(cx, |p, cx| p.run(id, window, cx))
    }

    /// its ⋯ menu's rows for an agent in its shell (TerminalHandOverItems): Take Back from @x while one's in; else, on a
    /// shell it can hand over, Let an Agent Read… and Let an Agent Type…
    pub fn panel_hand_over(v: &Entity<TerminalPanelView>, cx: &App) -> Vec<(HandOver, String)> {
        let Some(p) = v.read(cx).pane() else { return vec![] };
        let p = p.read(cx);
        if let Some(d) = p.driver() {
            vec![(HandOver::TakeBack, format!("Take Back from @{}", d.handle))]
        } else if p.can_hand_over() {
            vec![(HandOver::Let(DriverMode::Read), "Let an Agent Read…".into()), (HandOver::Let(DriverMode::Type), "Let an Agent Type…".into())]
        } else {
            vec![]
        }
    }
}

#[cfg(target_os = "macos")]
pub use mac::{new_panel, panel_keys, panel_let_go, panel_pane, panel_run, panel_shows, panel_spec, panel_subtitle, panel_title};
// dd-panes-term (VEL-103)
#[cfg(target_os = "macos")]
pub use mac::panel_hand_over;
#[cfg(not(target_os = "macos"))]
pub use elsewhere::panel_hand_over;
// dd-panes
#[cfg(target_os = "macos")]
pub use mac::panel_wait_for;
// VEL-146
#[cfg(target_os = "macos")]
pub use mac::panel_open_shell;
#[cfg(not(target_os = "macos"))]
pub use elsewhere::panel_open_shell;
#[cfg(not(target_os = "macos"))]
pub use elsewhere::{new_panel, panel_keys, panel_let_go, panel_pane, panel_run, panel_shows, panel_spec, panel_subtitle, panel_title};
#[cfg(not(target_os = "macos"))]
pub use elsewhere::panel_wait_for;

#[cfg(not(target_os = "macos"))]
mod elsewhere {
    use super::*;
    use gpui::Entity;

    /// No terminals here: Ghostty's view is the Mac's.
    #[derive(Default)]
    pub struct Terminals;

    impl Terminals {
        pub fn register(_: &mut Keys) {}
        pub fn set_settings(_: &Settings, _: &mut App) {}
        pub fn set_terminal_config(_: &next_board::TerminalConfig, _: &mut App) {}
        pub fn focused(_: &Window, _: &App) -> bool {
            false
        }
        pub fn key_hints<'k>(_: &'k Keys, _: &Window, _: &App) -> Option<Hints<'k>> {
            None
        }
        pub fn panel_hints<'k>(_: &Entity<TerminalPanel>, keys: &'k Keys, _: &App) -> Hints<'k> {
            Hints::new("Terminal", keys)
        }
        pub fn run_focused(_: &str, _: &mut Window, _: &mut App) -> Option<bool> {
            None
        }
        pub fn run(&self, _: &str, _: bool, _: bool, _: &mut Window, _: &mut App) -> bool {
            false
        }
        pub fn show(&mut self, _: Here, _: &mut Window, _: &mut App) -> Result<super::Shown, String> {
            Err("Terminals are on the Mac".into())
        }
        pub fn let_go(&mut self, _: &str, _: &App) {}
        #[allow(clippy::too_many_arguments)]
        pub fn let_agent(
            &self,
            _: Vec<String>,
            _: Option<DriverMode>,
            _: Option<&Entity<TerminalPanel>>,
            _: bool,
            _: bool,
            _: &mut Window,
            _: &mut App,
        ) -> Result<(), String> {
            Err("Terminals are on the Mac".into())
        }
        pub fn take_back(&self, _: Option<&Entity<TerminalPanel>>, _: bool, _: bool, _: &mut Window, _: &mut App) -> Result<(), String> {
            Err(NOBODY_IN.into())
        }
        pub fn screen(&mut self, _: &SharedBoard, _: WindowId, cx: &mut App) -> (AnyView, FocusHandle) {
            use gpui::AppContext;
            let v = cx.new(|_| Nothing);
            (v.into(), cx.focus_handle())
        }
        pub fn unfocus_hidden(&self, _: bool, _: bool, _: &[EntityId], _: &FocusHandle, _: &mut Window, _: &App) -> bool {
            false
        }
        pub fn shown_ids(&self, _: bool, _: bool, _: &App) -> Vec<EntityId> {
            vec![]
        }
        pub fn beside(&mut self, _: &mut App) -> Option<AnyView> {
            None
        }
        pub fn live(_: &App) -> usize {
            0
        }
        pub fn sweep() -> Option<AnyElement> {
            None
        }
        pub fn cover() -> Option<AnyElement> {
            // a file's Mac view (a video's player) under it comes off (VEL-147)
            use gpui::IntoElement;
            Some(next_files::native::cover().into_any_element())
        }
    }

    /// What a terminal panel tells the window (next-terminal's, on the Mac).
    #[derive(Clone, Debug, PartialEq)]
    pub enum PanelEvent {
        Took(String),
        Close,
        Back,
        Focused,
    }

    /// A terminal panel: here it only says terminals are the Mac's.
    pub struct TerminalPanel {
        focus: FocusHandle,
    }

    impl gpui::EventEmitter<PanelEvent> for TerminalPanel {}

    impl TerminalPanel {
        /// (the Mac's: its terminal's top corners the panel's)
        pub fn set_top_round(&mut self, _: bool, _: &mut gpui::Context<Self>) {}
    }

    impl gpui::Focusable for TerminalPanel {
        fn focus_handle(&self, _: &App) -> FocusHandle {
            self.focus.clone()
        }
    }

    impl gpui::Render for TerminalPanel {
        fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl gpui::IntoElement {
            use gpui::{ParentElement, Styled};
            gpui::div().size_full().flex().items_center().justify_center().child("Terminals are on the Mac")
        }
    }

    impl next_ui::a11y::Screen for TerminalPanel {
        fn rects(&self) -> next_ui::Rects {
            next_ui::Rects::default()
        }
        fn fragment(&self, _: &App) -> next_ui::a11y::Fragment {
            use next_ui::accesskit::{Node, NodeId, Role};
            let mut n = Node::new(Role::Group);
            n.set_label("Terminals are on the Mac");
            next_ui::a11y::Fragment { root: NodeId(142_000), nodes: vec![(NodeId(142_000), n)], focus: None }
        }
    }

    pub fn new_panel(_: &SharedBoard, _: Option<Map<String, Value>>, cx: &mut App) -> Entity<TerminalPanel> {
        use gpui::AppContext;
        cx.new(|cx| TerminalPanel { focus: cx.focus_handle() })
    }
    pub fn panel_title(_: &Entity<TerminalPanel>, _: &App) -> String {
        "Terminal".into()
    }
    pub fn panel_spec(_: &Entity<TerminalPanel>, _: &App) -> Option<Map<String, Value>> {
        None
    }
    pub fn panel_pane(_: &Entity<TerminalPanel>, _: &App) -> Option<EntityId> {
        None
    }
    pub fn panel_shows(_: &Entity<TerminalPanel>, _: &App) -> Option<String> {
        None
    }
    pub fn panel_let_go(_: &Entity<TerminalPanel>, _: &str, _: &mut App) {}
    pub fn panel_wait_for(_: &Entity<TerminalPanel>, _: &str, _: &mut App) {}
    pub fn panel_open_shell(_: &Entity<TerminalPanel>, _: &str, _: &mut Window, _: &mut App) {}
    pub fn panel_subtitle(_: &Entity<TerminalPanel>, _: &App) -> Option<String> {
        None
    }
    pub fn panel_keys(_: &Entity<TerminalPanel>, _: &App) -> Option<(&'static str, &'static str)> {
        None
    }
    pub fn panel_run(_: &Entity<TerminalPanel>, _: &str, _: &mut Window, _: &mut App) -> bool {
        false
    }
    pub fn panel_hand_over(_: &Entity<TerminalPanel>, _: &App) -> Vec<(super::HandOver, String)> {
        vec![]
    }

    struct Nothing;

    impl gpui::Render for Nothing {
        fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl gpui::IntoElement {
            use gpui::{ParentElement, Styled};
            gpui::div().size_full().flex().items_center().justify_center().child("Terminals are on the Mac")
        }
    }
}

#[cfg(test)]
mod hand_over_tests {
    use super::*;

    #[test]
    fn take_back_says_still_connecting_while_an_agent_is_in_and_nobody_in_otherwise() {
        assert_eq!(take_back_why(true), "Can't take the terminal back yet: the shell is still connecting. Try again in a moment.");
        assert_eq!(take_back_why(false), "No agent is in the terminal to take it back from");
    }

    #[test]
    fn the_threads_agents_come_first_the_latest_to_post_first_then_the_rest_by_handle() {
        let member = |handle: &str, kind: &str, parent: Option<&str>| -> Member {
            let mut m = serde_json::json!({"id": format!("mem_{handle}"), "kind": kind, "handle": handle, "name": handle});
            if let Some(p) = parent {
                m["session"] = serde_json::json!({"parent": {"name": p}, "agent": {"name": handle}});
            }
            serde_json::from_value(m).unwrap()
        };
        let members = vec![
            member("zed", "KIND_AGENT", None),
            member("velocity", "KIND_AGENT", None),
            member("james", "KIND_PERSON", None),
            member("airlane", "KIND_AGENT", None),
            member("board", "KIND_ROBOT", None),
            member("dd-panes-term", "KIND_AGENT", Some("dd-panes")),
            member("loupe", "KIND_AGENT", None),
        ];
        let post = |by: &str| -> Post { serde_json::from_value(serde_json::json!({"id": "post_1", "author": {"name": by}})).unwrap() };
        let posts = vec![post("velocity"), post("james"), post("loupe"), post("velocity"), post("dd-panes-term")];
        // velocity posted last of the agents, then loupe; airlane and zed never did; no person, robot or session
        assert_eq!(hand_over_agents(&members, &posts), ["velocity", "loupe", "airlane", "zed"]);
        assert_eq!(hand_over_agents(&members, &[]), ["airlane", "loupe", "velocity", "zed"], "no thread: by handle");
    }
}
