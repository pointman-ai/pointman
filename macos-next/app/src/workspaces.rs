//! The workspaces you switch between (MB-1226), as Slack's: the open one's name at the top of the sidebar, and its menu
//! of them all, a tick on the open one, then Add a Workspace… (the sign-in sheet, taking any board's link: sheets.rs) and
//! Remove a Workspace… (the same list, then asking). What's kept of them is the settings file's (next-live's
//! workspaces.rs), read at launch and as this window changes it.
//!
//! Another opens by opening the app again: the lock on writes, the folders and what's been fetched are the process's, so
//! nothing of one board is there when the next is. A call you're in would end, so it isn't done during one.
//!
//! A child module of root.rs, so it reaches the window's own fields.

use std::sync::Arc;

use gpui::{AnyElement, Context, FontWeight, PromptLevel, Window, div, prelude::*};
use next_live::sign_in;
use next_live::workspaces::{self as ws, Workspaces};
use next_theme::palette;
use next_theme::tokens::{Fill, Parts, Radius, Space, TypeStyle, Typed, alpha, pt};
use next_ui::accesskit::{Action as A11yAction, Node, NodeId, Role};
use next_ui::{arect, track};

use super::Root;
use super::panels::Panel;
use super::thread_writes::{RowMenu, Scope};

/// the switcher over the sidebar's rows, with the sidebar's own ids
pub const A_SIDE_WORKSPACE: u64 = 153;

const RUNS: [&str; ws::MOST] = ["side.ws0", "side.ws1", "side.ws2", "side.ws3", "side.ws4", "side.ws5", "side.ws6"];
const ADD: &str = "side.ws_add";
const REMOVE: &str = "side.ws_remove";

pub const IN_A_CALL: &str = "Leave the call first: another workspace opens Pointman again";
const REMOVE_DETAIL: &str = "This Mac forgets its sign-in. Its drafts and layout stay here, and the workspace itself doesn't change.";

/// What a switch loses, as its question says it.
fn lost(terminals: usize, files: usize, words: bool) -> Option<String> {
    let some = |n: usize, one: &str, more: &str| (n > 0).then(|| if n == 1 { format!("1 {one}") } else { format!("{n} {more}") });
    let closes = some(terminals, "open terminal", "open terminals");
    let drops: Vec<String> = [some(files, "file you haven't sent", "files you haven't sent"), words.then(|| "the new thread you haven't posted".into())].into_iter().flatten().collect();
    let drops = (!drops.is_empty()).then(|| drops.join(" and "));
    match (closes, drops) {
        (Some(c), Some(d)) => Some(format!("Pointman opens again: it closes {c} and loses {d}.")),
        (Some(c), None) => Some(format!("Pointman opens again: it closes {c}.")),
        (None, Some(d)) => Some(format!("Pointman opens again: it loses {d}.")),
        (None, None) => None,
    }
}

impl Root {
    /// The settings file's workspaces, at launch (main.rs).
    pub fn load_workspaces(&mut self) {
        self.workspaces = Workspaces::read(&std::fs::read_to_string(next_theme::settings::path()).unwrap_or_default());
    }

    /// The open workspace's name: its core's, else as last kept, else its host. None: no `[board] url`.
    pub(super) fn workspace_title(&self) -> Option<String> {
        let w = self.workspaces.current()?;
        Some(self.board.borrow().workspace_name().unwrap_or_else(|| w.title()))
    }

    /// The open one's name as its core has it, kept for when another is open. The file is written only when it changed.
    pub(super) fn keep_workspace_name(&mut self) {
        let Some(name) = self.board.borrow().workspace_name() else { return };
        let Some(w) = self.workspaces.current.and_then(|i| self.workspaces.list.get_mut(i)).filter(|w| w.name.as_ref() != Some(&name)) else { return };
        w.name = Some(name.clone());
        let url = w.url.clone();
        let _ = next_theme::settings::edit_if(&next_theme::settings::path(), |t| ws::named(t, &url, &name));
    }

    /// Changes the settings file's workspaces, and has them as they are now.
    fn edit_workspaces(&mut self, change: impl FnOnce(&str) -> Result<String, String>) -> Result<(), String> {
        next_theme::settings::edit(&next_theme::settings::path(), change)?;
        self.load_workspaces();
        // one just added is listed by the open one's name too
        self.keep_workspace_name();
        Ok(())
    }

    /// The app again, on the workspace that's now `[board] url`. (A test's app has nothing to open.)
    fn reopen(&mut self, cx: &mut Context<Self>) {
        self.status = format!("Opening {}\u{2026}", self.workspaces.current().map(ws::Workspace::title).unwrap_or_default());
        cx.notify();
        cx.restart();
    }

    /// The switcher's click: its menu under it.
    pub(crate) fn open_workspaces(&mut self, removing: bool, cx: &mut Context<Self>) {
        let at = self.rects.borrow().get(&A_SIDE_WORKSPACE).map(|b| b.bottom_left()).unwrap_or_default();
        self.lists.menu = Some(RowMenu { thread: String::new(), at, scope: Scope::Workspaces { removing }, unread: false });
        self.lists.hi = None;
        cx.notify();
    }

    pub(super) fn workspace_items(&self, removing: bool) -> Vec<(String, &'static str, bool)> {
        let w = &self.workspaces;
        let mut items: Vec<(String, &'static str, bool)> = (w.titles().into_iter().zip(&w.list).zip(RUNS).enumerate())
            .map(|(i, ((title, one), run))| {
                let local = if one.local { " \u{b7} on your Wi-Fi" } else { "" };
                let open = if w.current == Some(i) { "  \u{2713}" } else { "" };
                let title = if removing { format!("Remove {title}\u{2026}") } else { format!("{title}{local}{open}") };
                (title, run, false)
            })
            .collect();
        if !removing {
            if w.list.len() < ws::MOST {
                items.push(("Add a Workspace\u{2026}".into(), ADD, true));
            }
            if w.list.len() > 1 {
                items.push(("Remove a Workspace\u{2026}".into(), REMOVE, w.list.len() >= ws::MOST));
            }
        }
        items
    }

    pub(super) fn workspace_run(&mut self, run: &str, removing: bool, window: &mut Window, cx: &mut Context<Self>) {
        match run {
            ADD => self.open_add_workspace(Arc::new(sign_in::ThisMac), window, cx),
            REMOVE => self.open_workspaces(true, cx),
            _ => {
                let Some(at) = RUNS.iter().position(|r| *r == run).filter(|i| *i < self.workspaces.list.len()) else { return };
                if removing {
                    self.ask_remove_workspace(at, window, cx);
                } else {
                    self.switch_workspace(at, window, cx);
                }
            }
        }
    }

    /// What opening the app again would lose, in a line: terminals with their program going, files not sent, New Thread's
    /// words. None: nothing (a reply's words are kept).
    pub(super) fn switch_loses(&self, cx: &gpui::App) -> Option<String> {
        let held = self.panels.held.values().filter_map(|p| match p {
            Panel::Thread(Some(s)) => Some(&s.reply),
            Panel::Side(s) => Some(&s.reply),
            _ => None,
        });
        let boxes = std::iter::once(&self.reply).chain(held).chain(self.panels.inside.values().map(|s| &s.reply));
        let (words, put_away) = super::sheets::put_away();
        let files = boxes.map(|r| r.read(cx).unsent()).sum::<usize>() + put_away;
        lost(crate::terminals::Terminals::live(cx), files, words)
    }

    /// Opens the workspace at `at` in the list, asking first when that closes something; the open one stays as it is.
    pub fn switch_workspace(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(w) = self.workspaces.list.get(at).filter(|_| self.workspaces.current != Some(at)) else { return };
        let url = w.url.clone();
        if self.in_call() {
            self.status = IN_A_CALL.into();
        } else if let Some(line) = self.switch_loses(cx) {
            let ask = format!("Switch to {}?", self.workspaces.titles()[at]);
            let answer = window.prompt(PromptLevel::Warning, &ask, Some(&line), &["Switch", "Cancel"], cx);
            cx.spawn_in(window, async move |this, cx| {
                if answer.await == Ok(0) {
                    let _ = this.update(cx, |r, cx| r.open_workspace(&url, cx));
                }
            })
            .detach();
        } else {
            self.open_workspace(&url, cx);
        }
        cx.notify();
    }

    fn open_workspace(&mut self, url: &str, cx: &mut Context<Self>) {
        // (a call may have started while it asked)
        if self.in_call() {
            self.status = IN_A_CALL.into();
        } else {
            match self.edit_workspaces(|t| ws::opened(t, url)) {
                Ok(()) => self.reopen(cx),
                Err(why) => self.status = why,
            }
        }
        cx.notify();
    }

    /// Signed in with a link for any board (sheets.rs): in the list, the sheet gone, then switched to as from the menu.
    pub(super) fn workspace_added(&mut self, url: &str, window: &mut Window, cx: &mut Context<Self>) -> Result<(), String> {
        let first = self.workspaces.current.is_none();
        self.edit_workspaces(|t| ws::added(t, url)).map_err(|e| format!("Signed in, but it couldn't be added: {e}"))?;
        // the first (MB-1230): the app opens again on it, the sheet staying until it does
        if first {
            self.reopen(cx);
            return Ok(());
        }
        self.close_sheet(window, cx);
        let at = self.workspaces.find(url);
        if at == self.workspaces.current {
            // as Sign in: a signed-out board takes the token now, else it's the next launch's
            self.status = if self.signed_in_again() { super::signed_out::SIGNED_IN_AGAIN } else { super::sheets::SIGNED_IN }.into();
        } else if let Some(at) = at {
            self.switch_workspace(at, window, cx);
        }
        cx.notify();
        Ok(())
    }

    fn ask_remove_workspace(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(url) = self.workspaces.list.get(at).map(|w| w.url.clone()) else { return };
        let ask = format!("Remove {}?", self.workspaces.titles()[at]);
        // the open one removed is a switch too
        let loses = self.switch_loses(cx).filter(|_| self.workspaces.current == Some(at));
        let detail = [Some(REMOVE_DETAIL.to_string()), loses].into_iter().flatten().collect::<Vec<_>>().join(" ");
        let answer = window.prompt(PromptLevel::Warning, &ask, Some(&detail), &["Remove", "Cancel"], cx);
        cx.spawn_in(window, async move |this, cx| {
            if answer.await == Ok(0) {
                let _ = this.update(cx, |r, cx| r.remove_workspace(&url, &sign_in::ThisMac, cx));
            }
        })
        .detach();
    }

    /// Off the list, its token and pin forgotten; the open one removed, the first of the others opens.
    pub fn remove_workspace(&mut self, url: &str, here: &dyn sign_in::Here, cx: &mut Context<Self>) {
        let open = self.workspaces.current().is_some_and(|w| ws::same(&w.url, url));
        if open && self.in_call() {
            self.status = IN_A_CALL.into();
            cx.notify();
            return;
        }
        // (forgotten first: one that stays in the list asks to sign in again)
        match sign_in::forget(url, here).and_then(|()| self.edit_workspaces(|t| ws::removed(t, url))) {
            Ok(()) if open => self.reopen(cx),
            Ok(()) => self.status = "Removed the workspace".into(),
            Err(why) => self.status = why,
        }
        cx.notify();
    }

    /// The switcher, over the sidebar's rows; None with no `[board] url` (the fixture, a test board).
    pub(super) fn workspace_element(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let title = self.workspace_title()?;
        let p = palette(cx).clone();
        let hover = alpha(p.text, Fill::HOVER_TARGET);
        Some(
            div()
                .id("side-workspace")
                .relative()
                .flex_none()
                .mx(pt(Space::S))
                .mb(pt(Space::XS))
                .px(pt(Space::S))
                .h(pt(Parts::HOVER_TARGET + Space::XS))
                .flex()
                .items_center()
                .gap(pt(Space::XS))
                .rounded(pt(Radius::CHIP))
                .cursor_pointer()
                .hover(move |d| d.bg(hover))
                .typed(TypeStyle::Body, &p)
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(p.text)
                .child(track(&self.rects, A_SIDE_WORKSPACE))
                .child(div().min_w_0().truncate().child(title))
                .child(next_theme::icon("chevron.down").size(TypeStyle::Caption2.size()).weight(FontWeight::SEMIBOLD).color(p.dim))
                .on_click(cx.listener(|r, _, _, cx| r.open_workspaces(false, cx)))
                .into_any_element(),
        )
    }

    pub(super) fn workspace_node(&self, nodes: &mut Vec<(NodeId, Node)>) -> Option<NodeId> {
        let mut n = Node::new(Role::Button);
        n.set_label(format!("Workspace: {}", self.workspace_title()?));
        n.add_action(A11yAction::Click);
        if let Some(r) = self.rects.borrow().get(&A_SIDE_WORKSPACE) {
            n.set_bounds(arect(*r));
        }
        nodes.push((NodeId(A_SIDE_WORKSPACE), n));
        Some(NodeId(A_SIDE_WORKSPACE))
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::sync::Mutex;

    use gpui::{Entity, TestAppContext, VisualTestContext};
    use next_board::{FixtureBoard, SharedBoard};
    use next_theme::settings::{self, Settings};

    use super::*;

    const DELTA: &str = "https://delta.pointman.network";
    const TWO: &str = "[board]\nurl = \"https://delta.pointman.network\"\nwrites = \"all\"\nfirst = \"delta.pointman.network\"\n\n[[workspaces]]\nurl = \"https://delta.pointman.network\"\nname = \"Delta\"\n\n[[workspaces]]\nurl = \"https://192.168.1.20:8443\"\nname = \"Studio\"\n";

    /// A Mac whose Keychain is a list in memory, and no board to reach.
    #[derive(Default)]
    struct Keys(Mutex<Vec<(String, String, String)>>);

    impl sign_in::Here for Keys {
        fn name(&self) -> Option<String> {
            None
        }
        fn client(&self, url: &str, _: &str) -> sign_in::Client {
            panic!("a test would have reached {url}")
        }
        fn set_password(&self, service: &str, account: &str, value: &str) -> Result<(), String> {
            self.0.lock().unwrap().push((service.into(), account.into(), value.into()));
            Ok(())
        }
    }

    /// The window as main opens it on `file`, this test's own settings file (its thread's scratch one).
    fn window<'a>(cx: &'a mut TestAppContext, file: &str) -> (Entity<Root>, &'a mut VisualTestContext) {
        settings::edit(&settings::path(), |_| Ok(file.to_string())).unwrap();
        cx.update(|cx| {
            next_theme::install(cx, "night");
            next_ui::text_input::bind_keys(cx);
        });
        let board: SharedBoard = Rc::new(RefCell::new(FixtureBoard::new()));
        let (root, cx) = cx.add_window_view(|window, cx| {
            next_ui::a11y::attach_untethered(window, cx, next_ui::APP_NAME);
            Root::new(board, Settings::load(), window, cx)
        });
        cx.update(|_, cx| next_ui::a11y::add_screen(cx, &root));
        root.update_in(cx, |r, window, cx| {
            r.load_workspaces();
            r.refresh_rows();
            window.focus(&r.focus);
            cx.notify();
        });
        draw(cx);
        (root, cx)
    }

    fn draw(cx: &mut VisualTestContext) {
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear());
        cx.run_until_parked();
    }

    fn kept() -> Workspaces {
        Workspaces::read(&std::fs::read_to_string(settings::path()).unwrap())
    }

    fn words(root: &Entity<Root>, cx: &mut VisualTestContext, removing: bool) -> Vec<String> {
        root.read_with(cx, |r, _| r.workspace_items(removing).into_iter().map(|(t, _, _)| t).collect())
    }

    #[gpui::test]
    fn the_switcher_lists_the_workspaces_and_opens_the_one_chosen(cx: &mut TestAppContext) {
        let (root, cx) = window(cx, TWO);
        assert_eq!(root.read_with(cx, |r, _| r.workspace_title()).as_deref(), Some("Delta"));
        let at = root.read_with(cx, |r, _| *r.rects.borrow().get(&A_SIDE_WORKSPACE).expect("drawn over the sidebar's rows"));
        cx.simulate_click(at.center(), gpui::Modifiers::default());
        draw(cx);
        assert!(root.read_with(cx, |r, _| r.lists.menu.as_ref().is_some_and(|m| m.at == at.bottom_left())), "its menu under it");
        assert_eq!(words(&root, cx, false), ["Delta  \u{2713}", "Studio \u{b7} on your Wi-Fi", "Add a Workspace\u{2026}", "Remove a Workspace\u{2026}"]);
        // ↓↓ ↩: the second
        for k in ["down", "down", "enter"] {
            root.update_in(cx, |r, window, cx| assert!(r.row_menu_key(&gpui::Keystroke::parse(k).unwrap(), window, cx)));
        }
        assert_eq!(kept().current().map(|w| w.title()).as_deref(), Some("Studio"));
        assert_eq!(Settings::load().board_url.as_deref(), Some("https://192.168.1.20:8443"), "what the next launch opens");
        assert_eq!(root.read_with(cx, |r, _| r.status.clone()), "Opening Studio\u{2026}");
    }

    #[gpui::test]
    fn an_app_with_one_board_shows_its_name_and_its_file_stays_as_it_is(cx: &mut TestAppContext) {
        let one = "# mine\n[board]\nurl = \"https://delta.pointman.network\"\n";
        let (root, cx) = window(cx, one);
        root.update_in(cx, |r, window, cx| r.check_settings(window, cx));
        assert_eq!(root.read_with(cx, |r, _| r.workspace_title()).as_deref(), Some("delta.pointman.network"));
        assert_eq!(words(&root, cx, false), ["delta.pointman.network  \u{2713}", "Add a Workspace\u{2026}"], "nothing to remove");
        assert_eq!(std::fs::read_to_string(settings::path()).unwrap(), one);
    }

    #[gpui::test]
    fn with_no_board_set_there_is_no_switcher(cx: &mut TestAppContext) {
        let (root, cx) = window(cx, "theme = \"night\"\n");
        assert!(root.read_with(cx, |r, _| r.workspace_title().is_none() && !r.rects.borrow().contains_key(&A_SIDE_WORKSPACE)));
    }

    /// A link for a new board, signed in: it's in the list and opens next; one for the open board changes no list.
    #[gpui::test]
    fn a_link_for_a_new_board_adds_it_and_one_for_the_open_board_signs_in_again(cx: &mut TestAppContext) {
        let (root, cx) = window(cx, &format!("[board]\nurl = \"{DELTA}\"\n"));
        let signed_in = |cx: &mut VisualTestContext, url: &str| {
            root.update_in(cx, |r, window, cx| {
                r.open_add_workspace(Arc::new(Keys::default()), window, cx);
                assert_eq!(r.sheet_title(), "Add a workspace");
                r.sheet.as_mut().unwrap().sign_in.as_mut().unwrap().board = url.into();
                r.signed_in(Ok(()), window, cx);
                assert!(r.sheet.is_none());
            })
        };
        signed_in(cx, DELTA);
        assert_eq!((kept().list.len(), root.read_with(cx, |r, _| r.status.clone())), (1, super::super::sheets::SIGNED_IN.to_string()));
        signed_in(cx, "https://192.168.1.20:8443");
        let w = kept();
        assert_eq!((w.list.len(), w.current, w.folder().as_deref()), (2, Some(1), Some("192.168.1.20")));
    }

    /// MB-1230: with no workspace yet, Add a Workspace has the window: Esc, a ⌘ key and a menu's item leave it there, the
    /// tree has nothing else, and the first board added is the one that opens next, with every write allowed.
    #[gpui::test]
    fn with_no_workspace_the_window_is_add_a_workspace_until_one_is_added(cx: &mut TestAppContext) {
        let (root, cx) = window(cx, "theme = \"night\"\n");
        cx.update(|window, cx| crate::monitor_keys(root.clone(), window.window_handle().window_id(), cx).detach());
        root.update_in(cx, |r, window, cx| r.open_first_workspace(Arc::new(Keys::default()), window, cx));
        draw(cx);
        let there = |cx: &mut VisualTestContext| {
            assert_eq!(root.read_with(cx, |r, _| r.sheet_title()), "Add a workspace");
            // the whole window's tree, every screen in it: the reply box is hidden too
            let nodes = cx.update(|window, cx| next_ui::a11y::nodes(cx, window.window_handle().window_id()));
            let read: Vec<String> = nodes.iter().filter_map(|(_, n)| n.label().map(String::from)).collect();
            assert!(read.iter().any(|l| l == "Pairing link") && read.iter().any(|l| l == "Sign in"), "{read:?}");
            assert!(!read.iter().any(|l| ["Attach files", "Send", "Today", "Inbox"].contains(&l.as_str())), "{read:?}");
        };
        there(cx);
        for keys in ["escape", "cmd-k", "cmd-n", "cmd-w"] {
            cx.simulate_keystrokes(keys);
            draw(cx);
            there(cx);
        }
        root.update_in(cx, |r, window, cx| assert!(r.run("new.thread", window, cx)));
        draw(cx);
        there(cx);
        assert!(root.read_with(cx, |r, _| r.sheet_cancel_label().is_none()), "nothing to cancel to");

        root.update_in(cx, |r, window, cx| {
            r.sheet.as_mut().unwrap().sign_in.as_mut().unwrap().board = "https://192.168.1.20:8443".into();
            r.signed_in(Ok(()), window, cx);
        });
        let s = Settings::load();
        assert_eq!((s.board_url.as_deref(), s.board_writes.as_deref()), (Some("https://192.168.1.20:8443"), Some("all")));
        assert_eq!(root.read_with(cx, |r, _| r.status.clone()), "Opening 192.168.1.20\u{2026}");
    }

    /// With no workspace, ⌘Q still quits; Settings…, Check for Updates… and About do nothing, and the link can still be typed.
    #[gpui::test]
    fn with_no_workspace_quit_works_and_the_app_menus_rest_does_nothing(cx: &mut TestAppContext) {
        use crate::menus::{About, Quit, Run};
        let (root, cx) = window(cx, "theme = \"night\"\n");
        let quits = Rc::new(RefCell::new(0));
        let counted = quits.clone();
        cx.update(|window, cx| {
            // main.rs's own handler calls `cx.quit()`
            cx.on_action(move |_: &Quit, _| *counted.borrow_mut() += 1);
            crate::monitor_keys(root.clone(), window.window_handle().window_id(), cx).detach();
        });
        root.update_in(cx, |r, window, cx| {
            r.open_first_workspace(Arc::new(Keys::default()), window, cx);
            r.install_menus(cx);
        });
        draw(cx);
        let windows = cx.update(|_, cx| cx.windows().len());
        for key in ["cmd-,", "ctrl-cmd-u"] {
            cx.simulate_keystrokes(key);
            draw(cx);
        }
        cx.dispatch_action(Run { id: "settings.open".into() });
        cx.dispatch_action(Run { id: "app.check_updates".into() });
        cx.dispatch_action(About);
        draw(cx);
        assert_eq!(cx.update(|_, cx| cx.windows().len()), windows, "no Settings window");
        assert!(root.read_with(cx, |r, _| r.update_shown.is_none()), "no update prompt over the sheet");
        assert_eq!(root.read_with(cx, |r, _| r.sheet_title()), "Add a workspace");
        cx.simulate_input("pointman://pair");
        draw(cx);
        let typed = cx.update(|window, cx| next_ui::a11y::nodes(cx, window.window_handle().window_id()));
        assert!(typed.iter().any(|(_, n)| n.label() == Some("Pairing link") && n.value() == Some("pointman://pair")), "the sheet still takes the link");
        assert_eq!(*quits.borrow(), 0);
        cx.simulate_keystrokes("cmd-q");
        assert_eq!(*quits.borrow(), 1, "\u{2318}Q reaches Quit");
    }

    /// With a file attached and not sent, a switch says so and waits for Switch; nothing's written before.
    #[gpui::test]
    fn a_switch_says_what_it_loses_before_it_does_it(cx: &mut TestAppContext) {
        let (root, cx) = window(cx, TWO);
        assert_eq!(root.read_with(cx, |r, cx| r.switch_loses(cx)), None);
        let file = settings::path().with_file_name("to-send.txt");
        std::fs::write(&file, "x").unwrap();
        root.update(cx, |r, cx| r.reply.update(cx, |b, cx| b.attach_paths(&[file], cx)));
        assert_eq!(root.read_with(cx, |r, cx| r.switch_loses(cx)).as_deref(), Some("Pointman opens again: it loses 1 file you haven't sent."));
        for (answer, open) in [("Cancel", "Delta"), ("Switch", "Studio")] {
            root.update_in(cx, |r, window, cx| r.switch_workspace(1, window, cx));
            assert!(cx.has_pending_prompt() && kept().current().unwrap().title() == "Delta", "asked first");
            cx.simulate_prompt_answer(answer);
            cx.run_until_parked();
            assert_eq!(kept().current().unwrap().title(), open, "{answer}");
        }
        assert_eq!(lost(2, 0, false).as_deref(), Some("Pointman opens again: it closes 2 open terminals."));
        assert_eq!(lost(1, 2, true).as_deref(), Some("Pointman opens again: it closes 1 open terminal and loses 2 files you haven't sent and the new thread you haven't posted."));
    }

    #[gpui::test]
    fn removing_one_asks_first_and_forgets_its_sign_in_alone(cx: &mut TestAppContext) {
        let (root, cx) = window(cx, TWO);
        assert_eq!(words(&root, cx, true), ["Remove Delta\u{2026}", "Remove Studio\u{2026}"]);
        root.update_in(cx, |r, window, cx| r.workspace_run("side.ws1", true, window, cx));
        assert!(cx.has_pending_prompt());
        cx.simulate_prompt_answer("Cancel");
        cx.run_until_parked();
        assert_eq!(kept().list.len(), 2, "Cancel keeps it");
        // (its yes forgets in this Mac's Keychain: here, a stand-in's)
        let keys = Keys::default();
        root.update_in(cx, |r, _, cx| r.remove_workspace("https://192.168.1.20:8443", &keys, cx));
        assert_eq!(*keys.0.lock().unwrap(), [(next_live::board::TOKEN_SERVICE.to_string(), "192.168.1.20".to_string(), String::new())]);
        assert_eq!((kept().list.len(), kept().current), (1, Some(0)));
    }
}
