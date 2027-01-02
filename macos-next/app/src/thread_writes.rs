//! A thread's own commands, and a thread row's menu, from the window (VEL-104), as the Mac app has them:
//!   - Rename… (F2, the More menu over the thread): "Rename thread", its Title and Save, a sheet over the window
//!     (ThreadView.swift's alert); only whoever started it, while it's open and not a task's own thread, else the status
//!     line says why ("Only whoever made a channel, or an admin, can rename it")
//!   - Archive or Unarchive (⌃⌘E, the More menu, a row's menu; MB-638): at once, back with core's words if it's turned
//!     down; a guest can't
//!   - Stop Auto-Sync (the More menu, while it syncs) and Stop the Agent Working Here (⌘., ⌃C): "No agent is working
//!     here" when none is
//!   - a thread row right-clicked, or VoiceOver's Show Menu on it (ThreadMenu.swift's ThreadMenuItems, MB-623): Mark as
//!     Read while it shows something new, Mark Complete and Dismiss while it holds Needs-you posts of yours, then
//!     Archive or Unarchive and Copy Link; in the accessibility tree a Menu of MenuItems, the first with the focus, each
//!     pressed as a click on the next frame
//!   - ⌘↩ and ⌘⌫ on a thread list's selected row: Mark Complete and Dismiss on all of its Needs-you posts of yours
//!     (keys.toml's needs.*, "on a selected thread in a thread list")
//!   - an archived thread (ThreadArchive.swift's ArchivedBar): "Archived by @james", then · Unarchive for a person,
//!     where its reply box was, until it's unarchived (the reply box keeps what you'd typed)
//!   - an Inbox or Needs you panel's rows (ThreadListView.swift's InboxListView and NeedsYouListView): right-clicked,
//!     an Inbox row's menu (Mark as Read, Mark Complete and Dismiss when its post needs you, Copy Link), a Needs you
//!     post's (Mark Complete, Dismiss), a record's (its button, then Mark Complete, Dismiss); and the list's keys while
//!     the panel has them: J/K move, ↩ opens, E is Done (an Asked of you post, a Needs you one), ⌥E is All Done (Asked
//!     of you's), ⌘↩ and ⌘⌫ mark the picked one complete or dismiss it, ⇧⌘U marks it read, P switches For you and
//!     Pinned. ⌫ (Deny) is an approval's (approval_cards.rs, VEL-105)
//!   - ⇧↩ on a thread list's row with @N (Open the Mention, MB-859): its oldest unread post that names you, else
//!     "No mentions of you left in this channel"; on a row without one, ⇧↩ is ↩
//!   - a link to a project or an epic opens its board, to a workflow the Workflows screen on it, to Settings the
//!     Settings window (they said "not in Pointman Next yet")
//!
//! A child module of root.rs, so it reaches the window's own fields.

use std::time::Instant;

use gpui::{AnyElement, Context, FontWeight, Pixels, Point, PromptLevel, Window, anchored, div, prelude::*, px};
use next_actions::{Outcome, Stroke};
use next_board::thread_writes as tw;
use next_theme::tokens::{Fill, Radius, Space, TypeStyle, Typed, alpha, pt};
use next_theme::{icon, palette};
use next_ui::accesskit::{Action as A11yAction, Node, NodeId, Role};
use next_ui::{arect, forget, track};

use super::list_panels::Which;
use super::sheets::Kind;
use super::{A_THREAD_ROW, Area, Item, Root};

/// VEL-145: an agent's session opened here from its run row, until its panel has it: the terminals listed before, so
/// the new one is told from one already open.
pub struct SessionWait {
    handle: String,
    machine: next_board::pb::MachineRef,
    before: std::collections::HashSet<String>,
    panel: gpui::Entity<crate::terminals::TerminalPanel>,
    since: Instant,
}

impl SessionWait {
    /// a terminal on its agent's session, on its machine, that wasn't there before
    fn opened(&self, t: &next_board::Terminal) -> bool {
        let on = |m: &str| !m.is_empty() && (m == self.machine.id || m == self.machine.name);
        !self.before.contains(&t.id)
            && t.kind == next_board::pb::terminal::Kind::KIND_SESSION
            && t.agent.as_option().is_some_and(|a| a.name == self.handle)
            && (on(&t.machine.id) || on(&t.machine.name))
    }
}

/// the row menu's node ids: the menu, then its items (9_750..9_760; the post menu has 9_610..9_700, Link to Task 9_700..9_740)
pub const A_ROW_MENU: u64 = 9_750;
const A_ROW_MENU_END: u64 = 9_760;
/// the window's thread's archived bar, and its Unarchive
pub const A_ARCHIVED_BAR: u64 = 9_761;
pub const A_UNARCHIVE: u64 = 9_762;

/// The actions this module does for Root::run.
pub const RUNS: [&str; 14] = [
    "thread.rename",
    "thread.archive",
    "thread.stop_sync",
    "thread.stop_agent",
    "needs.complete",
    "needs.dismiss",
    "list.open_mention",
    // a task's (next-projects' task_close.rs)
    "task.close_done",
    "task.close_not_needed",
    "task.delete",
    "task.close_duplicate",
    "task.move_project",
    // a project's (Archive or Restore, ⇧⌘A; its settings, ⌘I)
    "project.archive",
    "project.settings",
];

/// What a row's menu is on (ThreadMenuRow.Scope, NeedsTarget).
#[derive(Clone, Debug, PartialEq)]
pub enum Scope {
    /// a thread's row in a thread list
    Thread,
    /// one post's row: the Inbox's (`inbox`: its thread's Mark as Read and Copy Link too), or a Needs you post's
    Post { post: String, inbox: bool },
    /// a Needs you record's row, by its id
    Record(String),
    /// a channel's row in the sidebar (sidebar_menu.rs)
    Channel(String),
    /// a group's heading in the sidebar, by its name
    Group(String),
    /// a channel's sidebar badge: the posts behind it (VEL-200; sidebar_menu.rs)
    Alerts(String),
    /// the workspaces, under the sidebar's switcher (MB-1226): to open one, or to remove one (workspaces.rs)
    Workspaces { removing: bool },
}

/// A row's menu, open where it was right-clicked.
#[derive(Clone, Debug, PartialEq)]
pub struct RowMenu {
    pub thread: String,
    /// where (window points)
    pub at: Point<Pixels>,
    pub scope: Scope,
    /// an Inbox post's row shows it new
    pub unread: bool,
}

/// What's kept for these between frames.
#[derive(Default)]
pub struct Lists {
    /// the row menu, while it's open
    pub menu: Option<RowMenu>,
    /// an item of it pressed through the accessibility tree: run on the next frame
    pub deferred: Option<(RowMenu, &'static str)>,
    /// the item its keys are on (↑↓)
    pub hi: Option<usize>,
    /// a channel's Move to, while it's open, and a row of it pressed through the accessibility tree (sidebar_menu.rs)
    pub move_to: Option<super::sidebar_menu::MoveTo>,
    pub picked: Option<(String, super::sidebar_menu::Pick)>,
    /// ⇧↩'s thread, while core finds its next mention of you
    pub mention: Option<String>,
    /// what the sidebar's U brings back (sidebar_menu.rs)
    pub undo: Option<super::sidebar_menu::Undo>,
    /// a workflow link's workflow, opened in the Workflows panel (which is, once it's true) when it has come
    pub workflow: Option<(String, bool)>,
    /// a sidebar badge's channel, where its menu opens and the count it showed, while core finds the posts behind it
    /// (VEL-200)
    pub alerts: Option<(String, Point<Pixels>, i32)>,
    /// the posts behind the badge whose menu is open, newest first
    pub alert_items: Vec<tw::Alert>,
}

/// A row's menu items: their words, what they do, and whether a line goes over it (Swift's Divider after the
/// Needs-you acts), as ThreadMenuItems orders them. `unread`: it shows something new; `needs`: Needs-you posts of yours
/// in it; `archived`: None where you can't archive (a guest).
pub fn row_items(unread: bool, needs: usize, archived: Option<bool>) -> Vec<(&'static str, &'static str, bool)> {
    let mut items = vec![];
    if unread {
        items.push(("Mark as Read", "row.read", false));
    }
    if needs > 0 {
        items.push(("Mark Complete", "row.complete", false));
        items.push(("Dismiss", "row.dismiss", false));
    }
    let line = !items.is_empty();
    if let Some(a) = archived {
        items.push((if a { "Unarchive" } else { "Archive" }, "row.archive", line));
    }
    let line = line && archived.is_none();
    items.push(("Copy Link", "row.copy_link", line));
    items
}

/// A post row's menu (ThreadMenuItems for an Inbox row, NeedsMenuItems for a Needs you post): `unread`: it shows new;
/// `needs`: its post needs you (Needs you's, Asked of you's).
pub fn post_items(inbox: bool, unread: bool, needs: bool) -> Vec<(&'static str, &'static str, bool)> {
    let mut items = vec![];
    if inbox && unread {
        items.push(("Mark as Read", "row.read", false));
    }
    if needs || !inbox {
        items.push(("Mark Complete", "row.complete", false));
        items.push(("Dismiss", "row.dismiss", false));
    }
    if inbox {
        items.push(("Copy Link", "row.copy_link", !items.is_empty()));
    }
    items
}

/// A record row's menu (NeedsYouListView's): its button, then Mark Complete and Dismiss under a line.
pub fn record_items(button: Option<&str>) -> Vec<(String, &'static str, bool)> {
    let mut items = vec![];
    if let Some(b) = button {
        items.push((b.to_string(), "row.button", false));
    }
    items.push(("Mark Complete".to_string(), "row.complete", button.is_some()));
    items.push(("Dismiss".to_string(), "row.dismiss", false));
    items
}

/// The kinds of link this module opens (Root::open_link's `Link::NotHere`).
pub const OPENS: [&str; 4] = ["project", "epic", "workflow", "settings"];

/// What Mark Complete and Dismiss say once done (NeedsAct.said): "Marked complete", "Dismissed 2".
pub fn needs_said(dismissed: bool, n: usize) -> String {
    match (dismissed, n) {
        (false, 1) => "Marked complete".into(),
        (true, 1) => "Dismissed".into(),
        (false, n) => format!("Marked {n} complete"),
        (true, n) => format!("Dismissed {n}"),
    }
}

impl Root {
    /// Rename…, Archive, Stop Auto-Sync, Stop the Agent, and ⌘↩ ⌘⌫ on the open thread (Root::run's `RUNS`).
    pub(super) fn run_thread_write(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if id.starts_with("task.") {
            return self.run_task_key(id, cx);
        }
        if id == "project.archive" {
            return self.archive_key(window, cx);
        }
        if id == "project.settings" {
            // VEL-213: the focused panel's settings, whatever it shows
            let tile = self.panels.tiles.focused;
            if self.gear(tile, cx).is_some() {
                return self.open_gear(tile, window, cx);
            }
            let Some(v) = self.keys_projects() else {
                self.status = "Open a project's board first".into();
                cx.notify();
                return false;
            };
            return v.update(cx, |v, cx| v.open_settings(cx));
        }
        let Some(thread) = self.current_thread() else { return false };
        let done = match id {
            "thread.rename" => return self.ask_rename(&thread, window, cx),
            "thread.archive" => self.archive_now(&thread),
            "thread.stop_sync" => self.board.borrow_mut().stop_sync(&thread),
            "thread.stop_agent" => self.board.borrow_mut().stop_agent(&thread),
            "needs.complete" | "needs.dismiss" => return self.clear_thread_needs(&thread, id == "needs.dismiss", cx),
            "list.open_mention" => return self.open_mention(&thread, window, cx),
            _ => return false,
        };
        if let Err(why) = done {
            self.status = why;
        }
        cx.notify();
        true
    }

    /// VEL-145: a run's Stop above the reply box (StopRun on that run); refused, the status line says why.
    pub(crate) fn stop_run(&mut self, thread: &str, run: &str, cx: &mut Context<Self>) {
        if let Err(why) = self.board.borrow_mut().stop_run(thread, run) {
            self.status = why;
        }
        cx.notify();
    }

    /// VEL-145: a run row's terminal button pressed: the session opens as the frame draws (`open_session`).
    pub(crate) fn want_session(&mut self, handle: &str, cx: &mut Context<Self>) {
        self.session_deferred = Some(handle.to_string());
        cx.notify();
    }

    /// VEL-145: an agent's session, from its run row's terminal button (Terminals.swift's openSession): where it runs
    /// from its settings, then opened here signed by this Mac's device, in a terminal panel beside the thread that shows
    /// it once it's this Mac's. Owners only (the button shows for them alone). Without a machine, or with a session that
    /// isn't kept open between posts, the status line says so, as Swift's notice does.
    pub(crate) fn open_session(&mut self, handle: &str, window: &mut Window, cx: &mut Context<Self>) {
        use next_board::agent_profiles::AgentRead;
        let read = self.board.borrow().agent_settings(handle);
        let agent = match read {
            Some(AgentRead::Loaded(a)) => a,
            None => {
                self.status = format!("Still reading @{handle}'s settings: try again in a moment.");
                cx.notify();
                return;
            }
            Some(AgentRead::Missing) => {
                self.status = format!("Couldn't open @{handle}'s session: it isn't one of this workspace's agents.");
                cx.notify();
                return;
            }
            Some(AgentRead::Failed(why)) => {
                self.status = format!("Couldn't open @{handle}'s session: {why}");
                cx.notify();
                return;
            }
        };
        let Some(machine) = agent.machine.as_option().filter(|m| !m.name.is_empty() || !m.id.is_empty()).cloned() else {
            self.status = format!("@{handle} has no machine set, so there's no session to open.");
            cx.notify();
            return;
        };
        if agent.resident != Some(true) {
            self.status = format!("@{handle}'s session isn't kept open between posts, so there's nothing to watch.");
            cx.notify();
            return;
        }
        let name = if machine.name.is_empty() { machine.id.clone() } else { machine.name.clone() };
        let like: next_board::Terminal = serde_json::from_value(serde_json::json!({
            "kind": "KIND_SESSION", "machine": {"id": machine.id, "name": machine.name}, "agent": {"name": handle},
        }))
        .unwrap_or_default();
        let before: std::collections::HashSet<String> = self.board.borrow().terminals().into_iter().map(|t| t.id).collect();
        if let Err(why) = self.board.borrow().open_terminal(&like) {
            self.status = why;
            cx.notify();
            return;
        }
        // its panel beside the thread, saying it's opening, with the line to open it again once it's ended
        let spec = serde_json::json!({"pane": {"kind": "terminal", "terminal": {"kind": "session", "machine": name, "agent": {"name": handle}}}});
        let Some(panel) = self.terminal_panel(spec.as_object().cloned(), window, cx) else { return };
        let super::panels::Panel::Terminal(v, _) = &panel else { return };
        let v = v.clone();
        let (tile, _) = self.put_beside(panel);
        self.panels.tiles.focus(tile);
        self.session_waiting = Some(SessionWait { handle: handle.to_string(), machine, before, panel: v, since: Instant::now() });
        self.status.clear();
        self.enter_panel(false, window, cx);
        cx.notify();
    }

    /// Each frame while a session opened here is awaited: once the board lists it and holds it, its panel shows it; a
    /// failed open, or none in a minute, puts why on the status line.
    pub(crate) fn session_frame(&mut self, cx: &mut Context<Self>) {
        let Some(w) = self.session_waiting.as_ref() else { return };
        let found = {
            let b = self.board.borrow();
            b.terminals().into_iter().find(|t| w.opened(t) && b.holds_terminal(&t.id)).map(|t| t.id)
        };
        if let Some(id) = found {
            crate::terminals::panel_wait_for(&w.panel, &id, cx);
            self.session_waiting = None;
            return;
        }
        let problem = self.board.borrow().open_problem();
        if problem.is_some() || w.since.elapsed() > std::time::Duration::from_secs(60) {
            let handle = w.handle.clone();
            self.status = problem.unwrap_or_else(|| format!("@{handle}'s session didn't open in a minute."));
            self.session_waiting = None;
            cx.notify();
        }
    }

    /// ⌥⌘↩, ⌥⌘X and ⌥⌘⌫ (task.*): on the task the keys are on, a project's board or a task's card in the focused panel,
    /// else the window's Projects screen; with none, the status line says to pick one.
    fn run_task_key(&mut self, id: &str, cx: &mut Context<Self>) -> bool {
        let Some(v) = self.keys_projects() else {
            self.status = next_board::task_close::NO_TASK.into();
            cx.notify();
            return false;
        };
        v.update(cx, |v, cx| v.run_task_key(id, cx))
    }

    /// The project ⇧⌘A is on: the board the keys are on (a panel's, the Projects screen's), else the sidebar row the keys
    /// are on, else the place open.
    fn project_here(&self, cx: &gpui::App) -> Option<String> {
        if let Some(k) = self.keys_projects().and_then(|v| v.read(cx).open_key().map(str::to_string)) {
            return Some(k);
        }
        if self.area == Area::Sidebar
            && let Some(crate::sidebar::Row::Item { place: crate::sidebar::Place::Project(k), .. }) = self.rows.get(self.cursor)
        {
            return Some(k.clone());
        }
        match &self.place {
            crate::sidebar::Place::Project(k) => Some(k.clone()),
            _ => None,
        }
    }

    /// ⇧⌘A: an archived project restored at once; another asked first ("Archive VEL?"), then archived.
    fn archive_key(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        use next_board::project_writes as pw;
        let Some(key) = self.project_here(cx) else {
            self.status = "Open a project's board first".into();
            cx.notify();
            return false;
        };
        let archived = self.board.borrow().projects().iter().any(|p| p.key == key && pw::archived(p));
        if archived {
            let done = self.board.borrow_mut().archive_project(&key, false);
            self.status = match done {
                Ok(()) => pw::restored_line(&key),
                Err(why) => why,
            };
            self.refresh_rows();
            cx.notify();
            return true;
        }
        let answer = window.prompt(PromptLevel::Warning, &pw::ask(&key), Some(pw::CONFIRM), &["Archive", "Cancel"], cx);
        cx.spawn_in(window, async move |this, cx| {
            if answer.await == Ok(0) {
                let _ = this.update(cx, |r, cx| r.archive_project_now(&key, cx));
            }
        })
        .detach();
        true
    }

    /// Archive answered yes: it leaves the lists, the status line saying Restore brings it back.
    pub(crate) fn archive_project_now(&mut self, key: &str, cx: &mut Context<Self>) {
        let done = self.board.borrow_mut().archive_project(key, true);
        self.status = match done {
            Ok(()) => next_board::project_writes::archived_line(key),
            Err(why) => why,
        };
        self.refresh_rows();
        cx.notify();
    }

    /// The projects screen the keys are on: the focused panel's board or task card, else the window's Projects.
    fn keys_projects(&self) -> Option<gpui::Entity<next_projects::ProjectsView>> {
        if let Some(k) = self.panels.focused_key() {
            match self.panels.held.get(&k) {
                Some(super::panels::Panel::Project(v)) => return Some(v.clone()),
                Some(super::panels::Panel::Card(super::panels::task_panels::Card::Item(v, _))) => return Some(v.clone()),
                _ => {}
            }
        }
        if self.place == crate::sidebar::Place::Projects { self.projects.clone() } else { None }
    }

    /// The More menu's items over the open thread (ThreadMenuAbove, ThreadMoreItems): Copy Link; Rename… while it's
    /// yours to rename, open and not a DM; Archive or Unarchive Channel for a person (not a DM's); Stop Auto-Sync under a line while it
    /// syncs (its `true`).
    pub(super) fn more_items(&self, open: &Item) -> Vec<(&'static str, &'static str, bool)> {
        let mut items = vec![("Copy Link", "thread.copy_link", false)];
        let b = self.board.borrow();
        let info = open.thread.as_deref().and_then(|t| b.thread_info(t));
        if info.as_ref().is_some_and(|t| tw::can_rename(t, b.started_it(t), &b.me()).is_ok()) {
            items.push(("Rename\u{2026}", "thread.rename", false));
        }
        if b.can_archive() && !info.as_ref().is_some_and(next_board::is_dm) {
            items.push((if open.archived { "Unarchive Channel" } else { "Archive Channel" }, "thread.archive", false));
        }
        if open.sync.is_some() {
            items.push(("Stop Auto-Sync", "thread.stop_sync", true));
        }
        items
    }

    /// F2: the sheet with its title to change, if it's yours to rename; else why not, on the status line.
    fn ask_rename(&mut self, thread: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let checked = {
            let b = self.board.borrow();
            match b.thread_info(thread) {
                Some(t) => tw::can_rename(&t, b.started_it(&t), &b.me()).map(|()| next_board::title(&t)),
                None => Err("That channel isn't on this board".into()),
            }
        };
        match checked {
            Ok(title) => {
                self.open_sheet(Kind::Rename, window, cx);
                if let Some(s) = self.sheet.as_mut() {
                    s.thread = Some(thread.to_string());
                    let f = s.fields[0].clone();
                    f.update(cx, |f, cx| f.set_text(&title, cx));
                }
            }
            Err(why) => self.status = why,
        }
        cx.notify();
        true
    }

    /// Save in the Rename sheet: its new title on the board, and the sheet away; core's refusal under the field.
    pub(super) fn rename_go(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let title = self.sheet_values(cx).into_iter().next().unwrap_or_default();
        let Some(thread) = self.sheet.as_ref().and_then(|s| s.thread.clone()) else { return };
        // a channel's or a group's (sidebar_menu.rs), else the thread's
        let done = match self.rename_side(&thread, &title) {
            Ok(true) => Ok(()),
            Ok(false) => self.board.borrow_mut().rename_thread(&thread, &title),
            Err(why) => Err(why),
        };
        match done {
            Ok(()) => self.close_sheet(window, cx),
            Err(why) => {
                if let Some(s) = self.sheet.as_mut() {
                    s.error = Some(why);
                }
            }
        }
        cx.notify();
    }

    /// Archived, or open again if it is: a guest is told they can't.
    fn archive_now(&mut self, thread: &str) -> Result<(), String> {
        let mut b = self.board.borrow_mut();
        if !b.can_archive() {
            return Err(tw::GUESTS.into());
        }
        let archived = b.thread_info(thread).is_some_and(|t| tw::archived(&t));
        b.archive_thread(thread, !archived)
    }

    /// Mark Complete (or Dismiss) on all of a thread's Needs-you posts of yours, saying how many; false: none.
    fn clear_thread_needs(&mut self, thread: &str, dismissed: bool, cx: &mut Context<Self>) -> bool {
        let posts = {
            let b = self.board.borrow();
            tw::needs_posts(&b.needs_items(), &b.asked_items(), thread)
        };
        if posts.is_empty() {
            return false;
        }
        let mut done = 0;
        for p in &posts {
            let got = self.board.borrow_mut().clear_needs_you(p, dismissed);
            match got {
                Ok(()) => done += 1,
                Err(why) => self.status = why,
            }
        }
        if done > 0 {
            self.status = needs_said(dismissed, done);
        }
        cx.notify();
        true
    }

    /// ⌘↩ and ⌘⌫ in a thread list: needs.* for its selected row (keys.toml's place "needs" reaches the list too). None:
    /// not one of those keys.
    pub(super) fn needs_key(&mut self, stroke: &Stroke, several: bool, now: Instant, window: &mut Window, cx: &mut Context<Self>) -> Option<bool> {
        if !stroke.is_command() {
            return None;
        }
        match self.keys.feed(stroke, "needs", several, false, now) {
            Outcome::Act(id) => Some(self.run(&id, window, cx)),
            _ => None,
        }
    }

    /// A row's menu items, for its thread as the board has it now.
    fn row_menu_items(&self, thread: &str) -> Vec<(&'static str, &'static str, bool)> {
        let b = self.board.borrow();
        let item = self.items.iter().find(|i| i.thread.as_deref() == Some(thread));
        let unread = item.is_some_and(|i| i.unread > 0 || i.mentions > 0);
        let needs = tw::needs_posts(&b.needs_items(), &b.asked_items(), thread).len();
        let archived = b.can_archive().then(|| item.is_some_and(|i| i.archived));
        drop(b);
        let mut items = row_items(unread, needs, archived);
        // dd-calls (VEL-109): Open the Call, and Start a Call… (Join, Leave), before Archive (calls.rs)
        super::calls::splice_row_items(&mut items, self.call_row_items(thread, item.is_some_and(|i| i.archived)));
        items
    }

    /// A menu's items for what it's on, as the board has it now.
    pub(super) fn menu_items(&self, menu: &RowMenu) -> Vec<(String, &'static str, bool)> {
        let own = |v: Vec<(&'static str, &'static str, bool)>| v.into_iter().map(|(t, r, l)| (t.to_string(), r, l)).collect::<Vec<_>>();
        match &menu.scope {
            Scope::Thread => own(self.row_menu_items(&menu.thread)),
            Scope::Post { post, inbox } => own(post_items(*inbox, menu.unread, self.needs_post(post, false))),
            Scope::Record(id) => {
                let button = self.record_of(id).and_then(|r| r.button.map(|(label, _)| label));
                record_items(button.as_deref())
            }
            Scope::Channel(_) | Scope::Group(_) | Scope::Alerts(_) | Scope::Workspaces { .. } => self.side_menu_items(&menu.scope),
        }
    }

    /// Whether a post is one of yours that needs you (Needs you's, Asked of you's; `asked`: Asked of you's only).
    fn needs_post(&self, post: &str, asked: bool) -> bool {
        let b = self.board.borrow();
        let needs = if asked { vec![] } else { b.needs_items() };
        needs.iter().chain(&b.asked_items()).any(|i| i.post == post)
    }

    /// A Needs you record as the board has it now.
    fn record_of(&self, id: &str) -> Option<next_board::notify::Record> {
        self.board.borrow().need_records()?.into_iter().find(|r| r.id == id)
    }

    /// Mark Complete (or Dismiss) on one Needs-you post: said, or why not.
    fn clear_one(&mut self, post: &str, dismissed: bool) {
        let done = self.board.borrow_mut().clear_needs_you(post, dismissed);
        self.status = match done {
            Ok(()) => needs_said(dismissed, 1),
            Err(why) => why,
        };
    }

    /// A record's Mark Complete or Dismiss: seen if it's done, else dismissed, at the version shown.
    fn clear_record_now(&mut self, id: &str, dismissed: bool) {
        let Some(r) = self.record_of(id) else { return };
        let done = r.state == next_board::notify::RecordState::Done;
        let got = self.board.borrow_mut().clear_record(&r.id, r.version, done);
        self.status = match got {
            Ok(()) => needs_said(dismissed, 1),
            Err(why) => why,
        };
    }

    /// A thread row right-clicked: its menu there.
    pub(crate) fn open_row_menu(&mut self, ix: usize, at: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(thread) = self.items.get(ix).and_then(|i| i.thread.clone()) else { return };
        self.lists.menu = Some(RowMenu { thread, at, scope: Scope::Thread, unread: false });
        cx.notify();
    }

    /// An Inbox or Needs you panel's row right-clicked (its key: its post's id, `record:<id>`, else its thread's): its
    /// menu there.
    pub(crate) fn open_panel_row_menu(&mut self, which: Which, key: &str, thread: &str, unread: bool, at: Point<Pixels>, cx: &mut Context<Self>) {
        let scope = if let Some(id) = key.strip_prefix("record:") {
            Scope::Record(id.to_string())
        } else if key.starts_with("post_") {
            Scope::Post { post: key.to_string(), inbox: which == Which::Inbox }
        } else {
            Scope::Thread
        };
        self.lists.menu = Some(RowMenu { thread: thread.to_string(), at, scope, unread });
        cx.notify();
    }

    /// ⇧↩ on the open thread's row: with @N, core's oldest unread mention of you in it, opened once it comes
    /// (`row_menu_frame`); without, as ↩.
    fn open_mention(&mut self, thread: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let mentions = self.items.iter().find(|i| i.thread.as_deref() == Some(thread)).is_some_and(|i| i.mentions > 0);
        if !mentions {
            return self.run("list.reply", window, cx);
        }
        self.board.borrow_mut().find_mention(thread);
        self.lists.mention = Some(thread.to_string());
        cx.notify();
        true
    }

    /// A run's link (pointman://run/run_5611, RefLink.swift's `follow(.run)`): its thread at the post that started it.
    /// False while core is asked where it is, so the link waits as a post's does (`pending_link`).
    pub(super) fn open_run(&mut self, id: &str, link: &str, cx: &mut Context<Self>) -> bool {
        let place = self.board.borrow().run_place(id);
        match place {
            None => {
                self.pending_link = Some((link.to_string(), std::time::Instant::now()));
                self.status = "Opening the run\u{2026}".into();
                cx.notify();
                false
            }
            Some(Ok(run)) => match next_board::thread_writes::run_link(&run) {
                Some(to) => self.open_link(&to, cx),
                None => {
                    self.status = next_board::thread_writes::RUN_NO_THREAD.into();
                    cx.notify();
                    true
                }
            },
            Some(Err(why)) => {
                self.status = why;
                cx.notify();
                true
            }
        }
    }

    /// A link to a project or an epic (its board), a workflow (the Workflows panel on it), or Settings.
    pub(super) fn open_kind(&mut self, kind: &str, id: &str, cx: &mut Context<Self>) {
        match kind {
            "project" | "epic" => {
                let key = {
                    let b = self.board.borrow();
                    let projects = b.projects();
                    if kind == "project" {
                        projects.iter().find(|p| p.id == id || p.key == id).map(|p| p.key.clone())
                    } else {
                        projects.iter().map(|p| p.key.clone()).find(|k| b.epics(k).iter().any(|e| e.id == id || e.r#ref == id))
                    }
                };
                match key {
                    Some(key) => {
                        let place = crate::sidebar::Place::Project(key);
                        if let Some(ix) = self.rows.iter().position(|r| r.place() == Some(&place)) {
                            self.cursor = ix;
                        }
                        self.open_place(place);
                        self.area = Area::List;
                    }
                    None => self.status = format!("Couldn't find that {kind} on this board"),
                }
            }
            "workflow" => self.lists.workflow = Some((id.to_string(), false)),
            "settings" => self.open_settings(cx),
            _ => {}
        }
        cx.notify();
    }

    /// The keys of an Inbox or Needs you panel that has them (the lists' and Needs you's, keys.toml's list.* and
    /// needs.*). None: the focused panel isn't one (or it's on Pinned, whose list has its own), or the key isn't theirs.
    pub(super) fn list_panel_key(&mut self, stroke: &Stroke, several: bool, now: Instant, window: &mut Window, cx: &mut Context<Self>) -> Option<bool> {
        if self.area != Area::Thread {
            return None;
        }
        let key = self.panels.focused_key()?;
        let which = match self.panels.held.get(&key)? {
            super::panels::Panel::Inbox => Which::Inbox,
            super::panels::Panel::NeedsYou => Which::NeedsYou,
            _ => return None,
        };
        if self.list_panels.get(&key).is_some_and(|s| s.pinned) {
            return None;
        }
        if stroke.is_command()
            && let Outcome::Act(id) = self.keys.feed(stroke, "needs", several, false, now)
        {
            return Some(self.panel_clear(&key, which, id == "needs.dismiss", cx));
        }
        let id = match self.keys.feed(stroke, "list", several, false, now) {
            Outcome::Act(id) => id,
            Outcome::Hold => return Some(true),
            Outcome::Pass => return None,
        };
        // VEL-105: Needs you's picked approval takes ↩ (Approve), ⌫ (Deny) and E (Dismiss) (approval_cards.rs)
        if matches!(id.as_str(), "list.reply" | "list.deny" | "list.done") {
            let (rows, at) = self.panel_picked(&key, which);
            if let Some(row) = at.and_then(|i| rows.get(i))
                && let Some(done) = self.approval_card_key(row, &id)
            {
                cx.notify();
                return Some(done);
            }
        }
        let done = match id.as_str() {
            "list.next" | "list.previous" | "list.first" | "list.last" => self.panel_move(&key, which, &id),
            "list.reply" | "list.open_mention" | "list.select_post" => self.panel_open(&key, which, cx),
            "list.done" => self.panel_clear(&key, which, false, cx),
            "list.done_all" => which == Which::Inbox && self.panel_done_all(),
            "list.mark_read" => self.panel_mark_read(&key, which),
            "list.pinned" if which == Which::Inbox => {
                if let Some(s) = self.list_panels.get_mut(&key) {
                    s.pinned = !s.pinned;
                }
                true
            }
            // Deny is an approval's (above): on any other row it does nothing
            "list.deny" => false,
            other => self.run(other, window, cx),
        };
        cx.notify();
        Some(done)
    }

    /// A list panel's rows now, and where its picked one is among them.
    /// What the focused Inbox or Needs you panel's picked row is, for the hints bar (MB-1254). None: another panel.
    pub(super) fn list_panel_rows(&self) -> Option<super::hints::Rows> {
        use super::hints::Rows;
        let key = self.panels.focused_key()?;
        let which = match self.panels.held.get(&key)? {
            super::panels::Panel::Inbox => Which::Inbox,
            super::panels::Panel::NeedsYou => Which::NeedsYou,
            _ => return None,
        };
        let (rows, at) = self.panel_picked(&key, which);
        let row = at.and_then(|i| rows.get(i));
        if let Some(card) = row.and_then(|r| r.approval_id()).and_then(|a| self.board.borrow().approval(a)) {
            return Some(Rows::Approval { open: card.is_open(super::approval_cards::now()) });
        }
        let picked = row.is_some();
        Some(if which == Which::Inbox { Rows::Inbox { picked } } else { Rows::NeedsYou { picked } })
    }

    fn panel_picked(&self, key: &str, which: Which) -> (Vec<super::list_panels::PanelRow>, Option<usize>) {
        let rows = self.panel_rows(which);
        let picked = self.list_panels.get(key).and_then(|s| s.picked.clone());
        let at = picked.and_then(|p| rows.iter().position(|r| r.key() == p));
        (rows, at)
    }

    fn panel_pick(&mut self, key: &str, row: Option<&super::list_panels::PanelRow>) {
        if let Some(s) = self.list_panels.get_mut(key) {
            s.picked = row.map(|r| r.key().to_string());
        }
    }

    /// J, K, gg, ⇧G: another row picked, as a click picks it (↩ opens it).
    fn panel_move(&mut self, key: &str, which: Which, id: &str) -> bool {
        let (rows, at) = self.panel_picked(key, which);
        let Some(last) = rows.len().checked_sub(1) else { return false };
        let to = match (id, at) {
            ("list.first", _) => 0,
            ("list.last", _) | ("list.previous", None) => last,
            ("list.next", Some(i)) => (i + 1).min(last),
            ("list.previous", Some(i)) => i.saturating_sub(1),
            _ => 0,
        };
        self.panel_pick(key, rows.get(to));
        true
    }

    /// ↩: the picked row opens, as its click opens it.
    fn panel_open(&mut self, key: &str, which: Which, cx: &mut Context<Self>) -> bool {
        let (rows, at) = self.panel_picked(key, which);
        let Some(row) = at.and_then(|i| rows.get(i)) else { return false };
        match &row.item {
            Some(item) => self.open_row_item(item, cx),
            None => {
                self.show_thread(&row.thread, cx);
            }
        }
        true
    }

    /// E, ⌘↩ and ⌘⌫ on the picked row: its post (an Inbox row's only when it's Asked of you's) or its record marked
    /// complete or dismissed; the pick goes on to the row that takes its place. False: nothing picked that needs you.
    fn panel_clear(&mut self, key: &str, which: Which, dismissed: bool, cx: &mut Context<Self>) -> bool {
        let (rows, at) = self.panel_picked(key, which);
        let Some(i) = at else { return false };
        let k = rows[i].key().to_string();
        if let Some(id) = k.strip_prefix("record:") {
            self.clear_record_now(id, dismissed);
        } else if k.starts_with("post_") && self.needs_post(&k, which == Which::Inbox) {
            self.clear_one(&k, dismissed);
        } else {
            return false;
        }
        let (now, _) = self.panel_picked(key, which);
        let next = now.get(i.min(now.len().saturating_sub(1)));
        self.panel_pick(key, next);
        cx.notify();
        true
    }

    /// ⌥E: every Asked of you post marked complete (AskedHeader's All Done). False: none.
    fn panel_done_all(&mut self) -> bool {
        let asked: Vec<String> = self.board.borrow().asked_items().into_iter().map(|i| i.post).collect();
        if asked.is_empty() {
            return false;
        }
        let mut n = 0;
        for p in &asked {
            let got = self.board.borrow_mut().clear_needs_you(p, false);
            match got {
                Ok(()) => n += 1,
                Err(why) => self.status = why,
            }
        }
        if n > 0 {
            self.status = needs_said(false, n);
        }
        true
    }

    /// ⇧⌘U: the picked row's thread read, while it shows new.
    fn panel_mark_read(&mut self, key: &str, which: Which) -> bool {
        let (rows, at) = self.panel_picked(key, which);
        let Some(row) = at.and_then(|i| rows.get(i)) else { return false };
        if !row.unread || row.thread.is_empty() {
            return false;
        }
        let thread = row.thread.clone();
        self.board.borrow_mut().read(&thread);
        self.refresh_rows();
        self.status = "Marked read".into();
        true
    }

    /// VoiceOver's Show Menu on a row: its menu over the row, where a right-click on its words would put it.
    pub(super) fn show_row_menu(&mut self, ix: usize, cx: &mut Context<Self>) -> bool {
        let Some(b) = self.rects.borrow().get(&(A_THREAD_ROW + ix as u64)).copied() else { return false };
        let at = gpui::point(b.origin.x + px(60.), b.origin.y + b.size.height / 2.);
        if self.items.get(ix).and_then(|i| i.thread.as_ref()).is_none() {
            return false;
        }
        self.open_row_menu(ix, at, cx);
        true
    }

    /// Each frame: an item pressed from the accessibility tree runs now; the menu's rects are drawn again below.
    /// ⇧↩'s mention, once core has found it, opens (or the status line says there's none).
    pub(super) fn row_menu_frame(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((menu, run)) = self.lists.deferred.take() {
            self.row_menu_run(&menu, run, window, cx);
        }
        if let Some((channel, pick)) = self.lists.picked.take() {
            self.move_pick(&channel, pick, window, cx);
        }
        // a menu closed (a click away, an item run) takes its highlight and Move to with it
        if self.lists.menu.is_none() {
            (self.lists.hi, self.lists.move_to) = (None, None);
        }
        forget(&self.rects, A_ROW_MENU..A_ROW_MENU_END);
        // a workflow link's workflow: its panel first, then, once the list has come, the workflow in it; its panel closed
        // meanwhile, it's let go
        if let Some((_, open @ false)) = self.lists.workflow.as_mut() {
            *open = true;
            self.open_side_panel(super::sidebar::SidePanel::Workflows, window, cx);
        }
        if self.lists.workflow.is_some() && self.workflows_view().is_none() {
            self.lists.workflow = None;
        }
        if let Some((name, _)) = self.lists.workflow.clone()
            && let Some(v) = self.workflows_view()
            && !v.read(cx).waiting()
        {
            self.lists.workflow = None;
            if !v.update(cx, |v, cx| v.open_by_name(&name, cx)) {
                self.status = format!("Couldn't find the workflow {name} on this board");
            }
            cx.notify();
        }
        // a sidebar badge's posts: one opens, two or more are its menu (VEL-200)
        if let Some((channel, at, count)) = self.lists.alerts.clone() {
            let found = self.board.borrow_mut().take_alerts(&channel);
            if let Some(found) = found {
                self.lists.alerts = None;
                match found {
                    Ok(v) if v.is_empty() => self.status = tw::NO_ALERTS.into(),
                    // straight to it only when the badge said 1: fewer found than it said is still the menu (sheepgpt [80580])
                    Ok(v) if v.len() == 1 && count <= 1 => {
                        self.open_link(&format!("pm:post:{}", v[0].post), cx);
                    }
                    // the newest highlighted, so @ then ↩ opens it
                    Ok(v) => {
                        self.lists.alert_items = v;
                        self.lists.menu = Some(RowMenu { thread: String::new(), at, scope: Scope::Alerts(channel), unread: false });
                        self.lists.hi = Some(0);
                    }
                    Err(why) => self.status = why,
                }
                cx.notify();
            }
        }
        if let Some(thread) = self.lists.mention.clone() {
            let found = self.board.borrow_mut().take_mention(&thread);
            if let Some(found) = found {
                self.lists.mention = None;
                match found {
                    // by its post alone: a channel's mention (the sidebar's @) names no thread
                    Ok(Some(post)) => {
                        self.open_link(&format!("pm:post:{post}"), cx);
                    }
                    Ok(None) => self.status = tw::NO_MENTION.into(),
                    Err(why) => self.status = why,
                }
                cx.notify();
            }
        }
    }

    /// Whether `id` is one of the open row menu's items, or the archived bar's Unarchive.
    pub(super) fn is_lists_press(&self, id: u64) -> bool {
        (self.lists.menu.is_some() && (A_ROW_MENU + 1..A_ROW_MENU_END).contains(&id)) || id == A_UNARCHIVE || self.is_move_to_row(id)
    }

    /// An item of the open row menu pressed from the accessibility tree: it closes, and the item runs on the next frame.
    /// The archived bar's Unarchive: at once, as its click.
    pub(super) fn lists_press(&mut self, id: u64, cx: &mut Context<Self>) -> bool {
        if id == A_UNARCHIVE {
            let Some(thread) = self.posts_thread.clone().filter(|t| self.archived_line(t).is_some_and(|(_, can)| can)) else { return false };
            self.unarchive(&thread, cx);
            return true;
        }
        if self.is_move_to_row(id) {
            return self.move_to_press(id, cx);
        }
        let Some(menu) = self.lists.menu.take() else { return false };
        let Some(run) = self.menu_items(&menu).get(id.wrapping_sub(A_ROW_MENU + 1) as usize).map(|(_, r, _)| *r) else {
            self.lists.menu = Some(menu);
            return false;
        };
        // Move to opens beside it, the menu staying
        if run == "side.move_to" {
            self.lists.menu = Some(menu);
            self.open_move_to();
            cx.notify();
            return true;
        }
        self.lists.deferred = Some((menu, run));
        cx.notify();
        true
    }

    /// The window's archived bar's nodes (its words, and Unarchive), and the open row menu's: a Menu of its MenuItems,
    /// as the post menu's, the focus on its first item.
    pub(super) fn lists_nodes(&self, nodes: &mut Vec<(NodeId, Node)>, kids: &mut Vec<NodeId>) -> Option<NodeId> {
        if let Some((line, can)) = self.posts_thread.as_deref().and_then(|t| self.archived_line(t)) {
            let rects = self.rects.borrow();
            let mut bar = Node::new(Role::Label);
            bar.set_label(line);
            if let Some(b) = rects.get(&A_ARCHIVED_BAR) {
                bar.set_bounds(arect(*b));
            }
            nodes.push((NodeId(A_ARCHIVED_BAR), bar));
            kids.push(NodeId(A_ARCHIVED_BAR));
            if can {
                let mut b = Node::new(Role::Button);
                b.set_label("Unarchive");
                b.add_action(A11yAction::Click);
                if let Some(r) = rects.get(&A_UNARCHIVE) {
                    b.set_bounds(arect(*r));
                }
                nodes.push((NodeId(A_UNARCHIVE), b));
                kids.push(NodeId(A_UNARCHIVE));
            }
        }
        let menu = self.lists.menu.as_ref()?;
        let rects = self.rects.borrow();
        let mut items = vec![];
        for (i, (title, _, _)) in self.menu_items(menu).into_iter().enumerate() {
            let id = A_ROW_MENU + 1 + i as u64;
            let mut n = Node::new(Role::MenuItem);
            n.set_label(title);
            n.add_action(A11yAction::Click);
            if let Some(b) = rects.get(&id) {
                n.set_bounds(arect(*b));
            }
            nodes.push((NodeId(id), n));
            items.push(NodeId(id));
        }
        let first = items.first().copied();
        let mut m = Node::new(Role::Menu);
        m.set_label(if matches!(menu.scope, Scope::Workspaces { .. }) { "Workspaces" } else { "Channel" });
        if let Some(b) = rects.get(&A_ROW_MENU) {
            m.set_bounds(arect(*b));
        }
        m.set_children(items);
        nodes.push((NodeId(A_ROW_MENU), m));
        kids.push(NodeId(A_ROW_MENU));
        // Move to's, open: its field has the focus (sidebar_menu.rs)
        self.move_to_nodes(nodes, kids).or(first)
    }

    /// A thread's archived line and whether you may unarchive it; None while it's open.
    fn archived_line(&self, thread: &str) -> Option<(String, bool)> {
        let b = self.board.borrow();
        let t = b.thread_info(thread).filter(tw::archived)?;
        Some((tw::archived_line(&t, &b.me()), b.can_archive()))
    }

    /// Unarchive, from the archived bar: open again on the board, or why not on the status line.
    fn unarchive(&mut self, thread: &str, cx: &mut Context<Self>) {
        let done = self.board.borrow_mut().archive_thread(thread, false);
        if let Err(why) = done {
            self.status = why;
        }
        cx.notify();
    }

    /// Where an archived thread's reply box goes (ArchivedBar): an archive box, "Archived by @james" in the callout's
    /// dim, then · Unarchive in the accent for a person, centred on the bar's tint, a line over it, at least 44 pt tall.
    /// None while it's open. `main`: the window's own thread, whose bar is in the accessibility tree.
    pub(super) fn archived_bar(&self, thread: Option<&str>, main: bool, cx: &mut Context<Self>) -> Option<AnyElement> {
        let thread = thread?;
        let (line, can) = self.archived_line(thread)?;
        let p = palette(cx).clone();
        let id = thread.to_string();
        let unarchive = div()
            .id(("unarchive", main as usize))
            .relative()
            .when(main, |d| d.child(track(&self.rects, A_UNARCHIVE)))
            .cursor_pointer()
            .text_color(p.accent)
            .font_weight(FontWeight::SEMIBOLD)
            .child("Unarchive")
            .on_click(cx.listener(move |r, _, _, cx| r.unarchive(&id, cx)));
        Some(
            div()
                .relative()
                .w_full()
                .min_h(pt(44.))
                .px(pt(16.))
                .flex()
                .items_center()
                .justify_center()
                .gap(pt(6.))
                .border_t_1()
                .border_color(p.edge)
                // at its panel's foot: rounded as the panel is, so its tint doesn't paint past the panel's bottom corners
                // (VEL-202; GPUI's mask is square)
                .rounded_b(pt(Radius::CARD))
                .bg(alpha(p.highlight, Fill::BAR.of(&p)))
                .typed(TypeStyle::Callout, &p)
                .text_color(p.dim)
                .when(main, |d| d.child(track(&self.rects, A_ARCHIVED_BAR)))
                .child(icon("archivebox").size(TypeStyle::Callout.size()).color(p.dim))
                .child(div().min_w_0().truncate().child(line))
                .when(can, |d| d.child("\u{b7}").child(unarchive))
                .into_any_element(),
        )
    }

    /// A key while a row's menu is open: ↑↓ move its highlight, ↩ runs that item (on Move to, as →, opens it beside),
    /// Esc closes the menu; while Move to is open, the keys are its (sidebar_menu.rs). ⌘ keys go on.
    pub(super) fn row_menu_key(&mut self, ks: &gpui::Keystroke, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(menu) = self.lists.menu.clone() else { return false };
        if self.lists.move_to.is_some() {
            return self.move_to_key(ks, window, cx);
        }
        let items = self.menu_items(&menu);
        let (n, hi) = (items.len(), self.lists.hi);
        if n == 0 || ks.modifiers.number_of_modifiers() != 0 {
            return false;
        }
        match ks.key.as_str() {
            "down" => self.lists.hi = Some(hi.map_or(0, |i| (i + 1) % n)),
            "up" => self.lists.hi = Some(hi.map_or(n - 1, |i| (i + n - 1) % n)),
            "escape" => self.lists.menu = None,
            "enter" | "right" => match hi.and_then(|i| items.get(i)) {
                Some((_, "side.move_to", _)) => self.open_move_to(),
                Some((_, run, _)) if ks.key == "enter" => self.row_menu_run(&menu, run, window, cx),
                _ => return false,
            },
            _ => return false,
        }
        cx.notify();
        true
    }

    fn row_menu_run(&mut self, menu: &RowMenu, run: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.lists.menu = None;
        // a sidebar row's (sidebar_menu.rs)
        if run.starts_with("side.") {
            self.side_menu_run(&menu.scope, run, window, cx);
            return;
        }
        let thread = menu.thread.as_str();
        match run {
            "row.read" => {
                self.board.borrow_mut().read(thread);
                self.refresh_rows();
                self.status = "Marked read".into();
            }
            "row.complete" | "row.dismiss" => {
                let dismissed = run == "row.dismiss";
                match &menu.scope {
                    Scope::Thread => {
                        self.clear_thread_needs(thread, dismissed, cx);
                    }
                    Scope::Post { post, .. } => self.clear_one(post, dismissed),
                    Scope::Record(id) => self.clear_record_now(id, dismissed),
                    // a sidebar row's menu has no Mark Complete (its runs are side.*)
                    Scope::Channel(_) | Scope::Group(_) | Scope::Alerts(_) | Scope::Workspaces { .. } => {}
                }
            }
            // a record's button: what it opens, as its row's click
            "row.button" => {
                if let Scope::Record(id) = &menu.scope
                    && let Some((_, link)) = self.record_of(id).and_then(|r| r.button)
                {
                    self.open_link(&link, cx);
                }
            }
            "row.archive" => {
                if let Err(why) = self.archive_now(thread) {
                    self.status = why;
                }
            }
            "row.copy_link" => {
                cx.write_to_clipboard(gpui::ClipboardItem::new_string(crate::links::channel(thread, None, None)));
                self.status = "Copied the channel's link".into();
            }
            // dd-calls (VEL-109): a row's call items (calls.rs)
            "row.call_open" | "row.call" => self.call_row_run(thread, run, window, cx),
            _ => {}
        }
        cx.notify();
    }

    /// The open row menu, over everything, closed by a click outside it (the post menu's way).
    pub(super) fn row_menu_element(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let menu = self.lists.menu.clone()?;
        let p = palette(cx).clone();
        let mut items = vec![];
        for (i, (title, run, line)) in self.menu_items(&menu).into_iter().enumerate() {
            if line {
                items.push(div().my(pt(Space::XS)).h(px(1.)).bg(p.edge).into_any_element());
            }
            let (m, sub) = (menu.clone(), run == "side.move_to");
            items.push(
                crate::menus::row(("row-menu-item", i), title, crate::menus::key(&self.keys, run), &p)
                    .child(track(&self.rects, A_ROW_MENU + 1 + i as u64))
                    .when(self.lists.hi == Some(i), |d| d.bg(alpha(p.accent, Fill::CHIP)))
                    // Move to ›: its submenu beside it (sidebar_menu.rs)
                    .when(sub, |d| d.child(div().text_color(p.dim).child("›")).children(self.move_to_element(cx)))
                    // Move to opens while the pointer's on it, and closes on another item (an NSMenu's submenu)
                    .on_hover(cx.listener(move |r, on: &bool, _, cx| {
                        if *on && r.lists.move_to.is_some() != sub {
                            if sub { r.open_move_to() } else { r.lists.move_to = None }
                            cx.notify();
                        }
                    }))
                    .on_click(cx.listener(move |r, _, window, cx| {
                        if sub {
                            r.open_move_to();
                            cx.notify();
                        } else {
                            r.row_menu_run(&m, run, window, cx);
                        }
                    }))
                    .into_any_element(),
            );
        }
        Some(
            div()
                .id("row-menu-away")
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .on_mouse_down(gpui::MouseButton::Left, cx.listener(|r, _, _, cx| {
                    r.lists.menu = None;
                    cx.notify();
                }))
                .on_mouse_down(gpui::MouseButton::Right, cx.listener(|r, _, _, cx| {
                    r.lists.menu = None;
                    cx.notify();
                }))
                // where it was opened, moved up or left to stay inside the window (a row near its foot), as the post menu
                .child(
                    anchored().position(menu.at).snap_to_window_with_margin(gpui::Edges::all(px(8.))).child(
                        div()
                            .id("row-menu")
                            .occlude()
                            .relative()
                            .children(crate::terminals::Terminals::cover())
                            .child(track(&self.rects, A_ROW_MENU))
                            .min_w(pt(160.))
                            .p(pt(Space::XS))
                            .rounded(pt(Radius::CONTROL))
                            .border_1()
                            .border_color(p.edge)
                            .bg(p.surface)
                            .shadow_md()
                            .text_color(p.text)
                            .children(items),
                    ),
                )
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::root::Area;
    use crate::sidebar::Place;
    use gpui::{TestAppContext, VisualTestContext};
    use next_board::{Board as _, FixtureBoard, SharedBoard};
    use next_theme::settings::Settings;
    use next_ui::accesskit::{ActionRequest, TreeId};
    use std::cell::RefCell;
    use std::rc::Rc;

    type Fixture = Rc<RefCell<FixtureBoard>>;

    /// the thread with Needs-you posts of yours (Asked of you's question), in its channel
    const PLANNING: &str = "ch_28818";

    /// The window on `thread` in its channel's list, the list with the keys. A key pressed goes the app's way: the key
    /// monitor (`Root::on_key`) first, then the window.
    fn window<'a>(cx: &'a mut TestAppContext, thread: &str) -> (gpui::Entity<Root>, &'a mut VisualTestContext, Fixture) {
        cx.update(|cx| {
            next_theme::install(cx, "night");
            next_ui::text_input::bind_keys(cx);
        });
        let fixture: Fixture = Rc::new(RefCell::new(FixtureBoard::new()));
        let channel = thread.to_string();
        let board: SharedBoard = fixture.clone();
        let (root, cx) = cx.add_window_view(|window, cx| {
            next_ui::a11y::attach_untethered(window, cx, next_ui::APP_NAME);
            Root::new(board, Settings::default(), window, cx)
        });
        cx.update(|window, cx| crate::monitor_keys(root.clone(), window.window_handle().window_id(), cx).detach());
        let t = thread.to_string();
        root.update(cx, |r, _| {
            r.open_place(Place::Channel(channel));
            let ix = r.items.iter().position(|i| i.thread.as_deref() == Some(t.as_str())).expect("the thread");
            r.open_item(ix);
            r.area = Area::List;
        });
        draw(cx);
        (root, cx, fixture)
    }

    /// The window on Needs you, `thread`'s row picked in its list: a channel's own place has no list.
    fn list_window<'a>(cx: &'a mut TestAppContext, thread: &str) -> (gpui::Entity<Root>, &'a mut VisualTestContext, Fixture) {
        let (root, cx, fixture) = window(cx, thread);
        let t = thread.to_string();
        root.update(cx, |r, _| {
            r.open_place(Place::NeedsYou);
            let ix = r.items.iter().position(|i| i.thread.as_deref() == Some(t.as_str())).expect("its row");
            r.open_item(ix);
            r.area = Area::List;
        });
        draw(cx);
        (root, cx, fixture)
    }

    fn draw(cx: &mut VisualTestContext) {
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear());
        cx.run_until_parked();
    }

    fn run(root: &gpui::Entity<Root>, cx: &mut VisualTestContext, id: &str) -> bool {
        let done = cx.update(|window, cx| root.update(cx, |r, cx| r.run(id, window, cx)));
        draw(cx);
        done
    }

    fn status(root: &gpui::Entity<Root>, cx: &mut VisualTestContext) -> String {
        root.read_with(cx, |r, _| r.status.clone())
    }

    fn more(root: &gpui::Entity<Root>, cx: &mut VisualTestContext) -> Vec<&'static str> {
        root.read_with(cx, |r, _| r.open_thread_item().map(|o| r.more_items(o).into_iter().map(|(t, _, _)| t).collect()).unwrap_or_default())
    }

    fn title(fixture: &Fixture, thread: &str) -> String {
        fixture.borrow().thread_info(thread).map(|t| next_board::title(&t)).unwrap_or_default()
    }

    fn sync(root: &gpui::Entity<Root>, cx: &mut VisualTestContext) {
        root.update(cx, |r, cx| r.sync_board(cx));
        draw(cx);
    }

    /// The More menu over a thread you didn't start: no Rename…; started by you: Rename…; auto-synced: Stop Auto-Sync.
    #[gpui::test]
    fn the_more_menu_offers_rename_only_on_yours_and_stop_auto_sync_while_it_syncs(cx: &mut TestAppContext) {
        let (root, cx, fixture) = window(cx, PLANNING);
        fixture.borrow_mut().set_started_by(PLANNING, "someone-else");
        sync(&root, cx);
        assert_eq!(more(&root, cx), ["Copy Link", "Archive Channel"]);
        let me = fixture.borrow().me();
        fixture.borrow_mut().set_started_by(PLANNING, &me);
        fixture.borrow_mut().set_sync(PLANNING, "sync_4", "renders/today");
        sync(&root, cx);
        assert_eq!(more(&root, cx), ["Copy Link", "Rename\u{2026}", "Archive Channel", "Stop Auto-Sync"]);
    }

    /// F2 on someone else's thread says why; on yours, the sheet with its title, and Save renames it on the board.
    #[gpui::test]
    fn f2_renames_your_thread_in_a_sheet(cx: &mut TestAppContext) {
        let (root, cx, fixture) = window(cx, PLANNING);
        fixture.borrow_mut().set_started_by(PLANNING, "someone-else");
        run(&root, cx, "thread.rename");
        assert_eq!(status(&root, cx), tw::ONLY_AUTHOR);
        assert!(root.read_with(cx, |r, _| r.sheet.is_none()));
        let me = fixture.borrow().me();
        fixture.borrow_mut().set_started_by(PLANNING, &me);
        run(&root, cx, "thread.rename");
        let was = title(&fixture, PLANNING);
        assert_eq!(root.read_with(cx, |r, _| r.sheet.as_ref().map(|s| s.kind)), Some(Kind::Rename));
        assert_eq!(root.read_with(cx, |r, cx| r.sheet_values(cx)), [was]);
        let field = root.read_with(cx, |r, _| r.sheet.as_ref().unwrap().fields[0].clone());
        cx.update(|_, cx| field.update(cx, |f, cx| f.set_text("Planning, part 2", cx)));
        cx.update(|window, cx| root.update(cx, |r, cx| r.sheet_go(window, cx)));
        draw(cx);
        assert_eq!(title(&fixture, PLANNING), "Planning, part 2");
        assert!(root.read_with(cx, |r, _| r.sheet.is_none()), "put away");
        assert!(fixture.borrow().acts().iter().any(|a| a == "UpdateChannel ch_28818 name=Planning, part 2"));
    }

    /// VEL-211: the More menu ends with New Pane (⌘D's action), five rows at most, its key the one in force: rebound,
    /// the new one.
    #[gpui::test]
    fn the_more_menu_ends_with_new_pane_and_shows_its_key_as_rebound(cx: &mut TestAppContext) {
        let (root, cx, fixture) = window(cx, PLANNING);
        let me = fixture.borrow().me();
        fixture.borrow_mut().set_started_by(PLANNING, &me);
        fixture.borrow_mut().set_sync(PLANNING, "sync_4", "renders/today");
        sync(&root, cx);
        let last = |cx: &mut VisualTestContext| {
            root.read_with(cx, |r, _| {
                let items = r.thread_menu_items(r.open_thread_item().unwrap());
                assert!(items.len() <= 5, "{items:?}");
                let (title, run, _) = *items.last().unwrap();
                (title, run, crate::menus::key(&r.keys, run))
            })
        };
        assert_eq!(last(cx), ("New Pane", "panels.new", Some("\u{2318}D".to_string())));
        root.update(cx, |r, _| r.keys.adopt(&[("app.keys.panels.new".to_string(), vec!["ctrl+cmd+p".to_string()])].into()));
        assert_eq!(last(cx).2.as_deref(), Some("\u{2303}\u{2318}P"));
    }

    /// ⌃⌘E archives the open thread, and again unarchives it; a guest is told they can't.
    #[gpui::test]
    fn ctrl_cmd_e_archives_and_unarchives_and_a_guest_cant(cx: &mut TestAppContext) {
        let (root, cx, fixture) = window(cx, PLANNING);
        let archived = |f: &Fixture| f.borrow().thread_info(PLANNING).is_some_and(|t| tw::archived(&t));
        run(&root, cx, "thread.archive");
        assert!(archived(&fixture));
        sync(&root, cx);
        assert_eq!(more(&root, cx).get(1).copied(), Some("Unarchive Channel"));
        run(&root, cx, "thread.archive");
        assert!(!archived(&fixture));
        fixture.borrow_mut().workspace.role = next_board::pb::member::Role::ROLE_GUEST;
        run(&root, cx, "thread.archive");
        assert_eq!(status(&root, cx), tw::GUESTS);
        assert!(!archived(&fixture));
    }

    /// ⌘. with no agent at work here says so; Stop Auto-Sync deletes the sync.
    #[gpui::test]
    fn stop_the_agent_and_stop_auto_sync(cx: &mut TestAppContext) {
        let (root, cx, fixture) = window(cx, "ch_17421");
        run(&root, cx, "thread.stop_agent");
        assert_eq!(status(&root, cx), tw::NO_AGENT);
        fixture.borrow_mut().set_sync("ch_17421", "sync_4", "renders/today");
        sync(&root, cx);
        run(&root, cx, "thread.stop_sync");
        assert!(fixture.borrow().acts().iter().any(|a| a == "DeleteSync sync_4"));
        assert!(fixture.borrow().thread_info("ch_17421").is_some_and(|t| t.sync.as_option().is_none()));
    }

    /// VEL-145: Stop's keys are the Thread menu's Stop the Agent Working Here, as in the Mac app, whose Stop button shows
    /// none either: ⌘. and ⌃C (keys.toml) each stop the run working in the open thread.
    #[gpui::test]
    fn cmd_period_and_ctrl_c_stop_the_agent_working_here(cx: &mut TestAppContext) {
        let (root, cx, fixture) = window(cx, "ch_17421");
        let working: next_board::StatusLine = serde_json::from_value(serde_json::json!(
            {"member": {"id": "mem_9", "name": "scene"}, "state": "STATE_WORKING", "run": {"id": "run_7"}}
        ))
        .unwrap();
        fixture.borrow_mut().set_status("ch_17421", vec![working]);
        sync(&root, cx);
        for key in ["cmd-.", "ctrl-c"] {
            let before = fixture.borrow().acts().len();
            cx.simulate_keystrokes(key);
            draw(cx);
            assert_eq!(fixture.borrow().acts()[before..].to_vec(), ["StopRun run_7"], "{key}");
        }
    }

    /// VEL-145: a run row's terminal button, as Swift's openSession: an agent the board doesn't know, one with no
    /// machine, or one whose session isn't kept open says why on the status line; one that's kept open asks the board to
    /// open its session (the fixture opens none, and says so).
    #[gpui::test]
    fn a_run_rows_terminal_button_opens_its_agents_session_or_says_why(cx: &mut TestAppContext) {
        let (root, cx, fixture) = window(cx, "ch_17421");
        let mut said = |handle: &str| -> String {
            root.update(cx, |r, cx| r.want_session(handle, cx));
            draw(cx);
            status(&root, cx)
        };
        assert_eq!(said("loupe"), "Couldn't open @loupe's session: it isn't one of this workspace's agents.");
        assert_eq!(said("velocity"), "This board opens no terminals.", "kept open: the board is asked to open it");
        fn velocity(f: &mut FixtureBoard) -> &mut next_board::pb::Agent {
            f.agent_profiles.agents.iter_mut().find(|a| a.handle == "velocity").expect("the fixture's velocity")
        }
        velocity(&mut fixture.borrow_mut()).resident = Some(false);
        assert_eq!(said("velocity"), "@velocity's session isn't kept open between posts, so there's nothing to watch.");
        velocity(&mut fixture.borrow_mut()).machine = Default::default();
        assert_eq!(said("velocity"), "@velocity has no machine set, so there's no session to open.");
    }

    /// A row's menu, as ThreadMenuItems: Mark as Read while it has something new, Mark Complete and Dismiss with
    /// Needs-you posts of yours, then Archive and Copy Link under a line.
    #[test]
    fn a_rows_menu_is_swifts() {
        let words = |items: Vec<(&'static str, &'static str, bool)>| items.into_iter().map(|(t, _, l)| (t, l)).collect::<Vec<_>>();
        assert_eq!(words(row_items(true, 2, Some(false))), [("Mark as Read", false), ("Mark Complete", false), ("Dismiss", false), ("Archive", true), ("Copy Link", false)]);
        assert_eq!(words(row_items(false, 0, Some(true))), [("Unarchive", false), ("Copy Link", false)]);
        assert_eq!(words(row_items(true, 0, None)), [("Mark as Read", false), ("Copy Link", true)], "a guest: no Archive");
        assert_eq!((needs_said(false, 1), needs_said(true, 3)), ("Marked complete".into(), "Dismissed 3".into()));
    }

    /// A right-click on a row opens its menu there; Mark Complete clears the thread's Needs-you posts of yours on the
    /// board; a click outside closes it.
    #[gpui::test]
    fn a_right_click_on_a_row_opens_its_menu_and_mark_complete_clears_its_needs(cx: &mut TestAppContext) {
        let (root, cx, fixture) = list_window(cx, PLANNING);
        let ix = root.read_with(cx, |r, _| r.items.iter().position(|i| i.thread.as_deref() == Some(PLANNING))).unwrap();
        let row = root.read_with(cx, |r, _| r.rects.borrow().get(&(A_THREAD_ROW + ix as u64)).copied()).expect("the row");
        let at = row.center();
        cx.simulate_mouse_down(at, gpui::MouseButton::Right, gpui::Modifiers::none());
        draw(cx);
        assert_eq!(root.read_with(cx, |r, _| r.lists.menu.clone().map(|m| m.thread)), Some(PLANNING.to_string()));
        let words: Vec<&str> = root.read_with(cx, |r, _| r.row_menu_items(PLANNING).into_iter().map(|(t, _, _)| t).collect());
        assert!(words.contains(&"Mark Complete") && words.contains(&"Dismiss") && words.ends_with(&["Archive", "Copy Link"]), "{words:?}");
        let menu = root.read_with(cx, |r, _| r.lists.menu.clone()).unwrap();
        cx.update(|window, cx| root.update(cx, |r, cx| r.row_menu_run(&menu, "row.complete", window, cx)));
        draw(cx);
        assert!(fixture.borrow().acts().iter().any(|a| a.starts_with("ClearNeedsYou") && a.ends_with("REASON_COMPLETE")), "{:?}", fixture.borrow().acts());
        assert!(fixture.borrow().asked_items().iter().all(|i| i.thread != PLANNING), "off Asked of you");
        assert!(root.read_with(cx, |r, _| r.lists.menu.is_none()));
        // opened again: no Needs-you acts now; a click outside closes it
        root.update(cx, |r, cx| r.open_row_menu(ix, at, cx));
        draw(cx);
        let words: Vec<&str> = root.read_with(cx, |r, _| r.row_menu_items(PLANNING).into_iter().map(|(t, _, _)| t).collect());
        assert!(!words.contains(&"Mark Complete"), "{words:?}");
        cx.simulate_mouse_down(gpui::point(px(5.), px(5.)), gpui::MouseButton::Left, gpui::Modifiers::none());
        draw(cx);
        assert!(root.read_with(cx, |r, _| r.lists.menu.is_none()), "closed by a click outside");
    }

    /// ⌘⌫ on the selected row dismisses all its Needs-you posts of yours, saying so.
    #[gpui::test]
    fn cmd_delete_on_the_selected_row_dismisses_its_needs(cx: &mut TestAppContext) {
        let (root, cx, fixture) = list_window(cx, PLANNING);
        let n = {
            let b = fixture.borrow();
            tw::needs_posts(&b.needs_items(), &b.asked_items(), PLANNING).len()
        };
        assert!(n > 0, "the fixture's Planning has a question for you");
        cx.update(|window, cx| root.update(cx, |r, _| window.focus(&r.focus)));
        cx.simulate_keystrokes("cmd-backspace");
        draw(cx);
        assert_eq!(status(&root, cx), needs_said(true, n));
        assert!(fixture.borrow().acts().iter().any(|a| a.ends_with("REASON_DISMISSED")));
    }

    /// An archived thread has "Archived by you" and Unarchive where its reply box was; Unarchive opens it again and the
    /// bar goes.
    #[gpui::test]
    fn an_archived_thread_has_its_bar_and_unarchive_opens_it_again(cx: &mut TestAppContext) {
        use next_ui::a11y::Screen;
        let (root, cx, fixture) = window(cx, PLANNING);
        let label = |root: &gpui::Entity<Root>, cx: &mut VisualTestContext, id: u64| {
            let tree = root.read_with(cx, |r, cx| r.fragment(cx));
            tree.nodes.iter().find(|(n, _)| n.0 == id).map(|(_, n)| n.label().unwrap_or_default().to_string())
        };
        assert_eq!(label(&root, cx, A_ARCHIVED_BAR), None, "open: no bar");
        run(&root, cx, "thread.archive");
        sync(&root, cx);
        assert_eq!(label(&root, cx, A_ARCHIVED_BAR).as_deref(), Some("Archived by you"));
        assert_eq!(label(&root, cx, A_UNARCHIVE).as_deref(), Some("Unarchive"));
        let req = ActionRequest { action: A11yAction::Click, target_tree: TreeId::ROOT, target_node: NodeId(A_UNARCHIVE), data: None };
        assert!(root.update(cx, |r, cx| Screen::act(r, &req, cx)));
        sync(&root, cx);
        assert!(fixture.borrow().thread_info(PLANNING).is_some_and(|t| !tw::archived(&t)), "open again");
        assert_eq!(label(&root, cx, A_ARCHIVED_BAR), None, "the bar's gone");
        assert!(fixture.borrow().acts().iter().any(|a| a == "RestoreChannel ch_28818"));
    }

    /// An Inbox row's menu (ThreadMenuItems for an inbox item), a Needs you post's (NeedsMenuItems) and a record's.
    #[test]
    fn post_and_record_menus_are_swifts() {
        let words = |items: Vec<(&'static str, &'static str, bool)>| items.into_iter().map(|(t, _, l)| (t, l)).collect::<Vec<_>>();
        assert_eq!(words(post_items(true, true, true)), [("Mark as Read", false), ("Mark Complete", false), ("Dismiss", false), ("Copy Link", true)]);
        assert_eq!(words(post_items(true, false, false)), [("Copy Link", false)]);
        assert_eq!(words(post_items(false, true, false)), [("Mark Complete", false), ("Dismiss", false)]);
        let record: Vec<(String, bool)> = record_items(Some("Allow")).into_iter().map(|(t, _, l)| (t, l)).collect();
        assert_eq!(record, [("Allow".to_string(), false), ("Mark Complete".to_string(), true), ("Dismiss".to_string(), false)]);
    }

    /// A Needs you or Inbox panel beside the thread, with the keys; its panel's key.
    fn list_panel(root: &gpui::Entity<Root>, cx: &mut VisualTestContext, kind: crate::root::panels::Kind) -> String {
        cx.simulate_resize(gpui::size(px(1600.), px(900.)));
        run(root, cx, "panels.split_right");
        cx.update(|window, cx| root.update(cx, |r, cx| assert!(r.pick(kind, window, cx))));
        root.update(cx, |r, _| r.area = Area::Thread);
        cx.update(|window, cx| root.update(cx, |r, _| window.focus(&r.focus)));
        draw(cx);
        root.read_with(cx, |r, _| r.panels.focused_key()).expect("the list panel has the keys")
    }

    fn picked(root: &gpui::Entity<Root>, cx: &mut VisualTestContext, key: &str) -> Option<String> {
        root.read_with(cx, |r, _| r.list_panels.get(key).and_then(|s| s.picked.clone()))
    }

    /// Needs you in a panel takes the list's keys: J picks the first row, ⌘↩ marks it complete and it leaves the list.
    #[gpui::test]
    fn a_needs_you_panel_takes_j_and_cmd_enter(cx: &mut TestAppContext) {
        let (root, cx, _) = window(cx, PLANNING);
        let key = list_panel(&root, cx, crate::root::panels::Kind::NeedsYou);
        cx.simulate_keystrokes("j");
        draw(cx);
        let first = root.read_with(cx, |r, _| r.panel_rows(Which::NeedsYou).first().map(|r| r.key().to_string())).expect("a row");
        assert_eq!(picked(&root, cx, &key), Some(first.clone()), "J picks the first row");
        cx.simulate_keystrokes("cmd-enter");
        draw(cx);
        assert_eq!(status(&root, cx), "Marked complete");
        assert!(root.read_with(cx, |r, _| r.panel_rows(Which::NeedsYou).iter().all(|r| r.key() != first)), "off the list");
    }

    /// A record's row in a Needs you panel (NeedsYou.swift:169): wide, its button at the right beside where it is; narrow
    /// (a channel in a window of 1100 pt), the button under the words at their start, never over the
    /// machine chip.
    #[gpui::test]
    fn a_narrow_needs_you_panel_puts_a_records_button_under_its_machine_chip(cx: &mut TestAppContext) {
        let (root, cx, _) = window(cx, PLANNING);
        list_panel(&root, cx, crate::root::panels::Kind::NeedsYou);
        let id = root
            .read_with(cx, |r, _| {
                let rows = r.panel_rows(Which::NeedsYou);
                rows.into_iter().find(|row| row.record().is_some_and(|b| b.machine.is_some() && b.button.is_some())).and_then(|row| row.item.map(|i| i.id))
            })
            .expect("a record with its machine and its button");
        let at = |cx: &mut VisualTestContext, what: &str| {
            let s: &'static str = Box::leak(format!("record-{id}-{what}").into_boxed_str());
            cx.debug_bounds(s).unwrap_or_else(|| panic!("{s} drawn"))
        };
        let near = |a: Pixels, b: Pixels| (a - b).abs() <= px(1.);

        cx.simulate_resize(gpui::size(px(2000.), px(900.)));
        draw(cx);
        let (chip, button, foot) = (at(cx, "chip"), at(cx, "button"), at(cx, "foot"));
        assert!(button.left() >= chip.right(), "wide: the button after the chip: {chip:?} {button:?}");
        assert!(button.top() < chip.bottom() && chip.top() < button.bottom(), "wide: on the chip's line: {chip:?} {button:?}");
        assert!(near(button.right(), foot.right()), "wide: at the right: {button:?} in {foot:?}");

        cx.simulate_resize(gpui::size(px(1100.), px(800.)));
        draw(cx);
        let (chip, button, foot) = (at(cx, "chip"), at(cx, "button"), at(cx, "foot"));
        assert!(
            chip.right() - foot.left() + px(8.) + button.size.width > foot.size.width,
            "the panel too narrow for the place and the button side by side: {chip:?} {button:?} in {foot:?}"
        );
        assert!(!chip.intersects(&button), "narrow: the button never over the chip: {chip:?} {button:?}");
        assert!(button.top() >= chip.bottom(), "narrow: under it: {chip:?} {button:?}");
        assert!(near(button.left(), foot.left()) && button.right() <= foot.right() + px(1.), "narrow: at the start, inside the row: {button:?} in {foot:?}");
    }

    /// ⌥E in an Inbox panel marks every Asked of you post complete.
    #[gpui::test]
    fn opt_e_in_an_inbox_panel_is_all_done(cx: &mut TestAppContext) {
        let (root, cx, fixture) = window(cx, PLANNING);
        let n = fixture.borrow().asked_items().len();
        assert!(n > 0, "the fixture asks you something");
        list_panel(&root, cx, crate::root::panels::Kind::Inbox);
        cx.simulate_keystrokes("alt-e");
        draw(cx);
        assert_eq!(status(&root, cx), needs_said(false, n));
        assert!(fixture.borrow().asked_items().is_empty());
    }

    /// A record's menu: its acts take it off Needs you at the version shown (dismissed, as it isn't done).
    #[gpui::test]
    fn a_records_menu_dismisses_it(cx: &mut TestAppContext) {
        let (root, cx, fixture) = window(cx, PLANNING);
        let record = fixture.borrow().need_records().unwrap().into_iter().find(|r| r.state != next_board::notify::RecordState::Done).expect("a blocked record");
        root.update(cx, |r, cx| r.open_panel_row_menu(Which::NeedsYou, &format!("record:{}", record.id), "", false, gpui::point(px(300.), px(200.)), cx));
        draw(cx);
        let menu = root.read_with(cx, |r, _| r.lists.menu.clone()).expect("open");
        let words: Vec<String> = root.read_with(cx, |r, _| r.menu_items(&menu).into_iter().map(|(t, _, _)| t).collect());
        assert!(words.ends_with(&["Mark Complete".to_string(), "Dismiss".to_string()]), "{words:?}");
        cx.update(|window, cx| root.update(cx, |r, cx| r.row_menu_run(&menu, "row.dismiss", window, cx)));
        draw(cx);
        assert!(fixture.borrow().acts().iter().any(|a| *a == format!("DismissNeedRecord {} v{}", record.id, record.version)), "{:?}", fixture.borrow().acts());
        assert!(fixture.borrow().need_records().unwrap().iter().all(|r| r.id != record.id), "off Needs you");
    }

    /// ⇧↩ on a row with @N opens its mention of you; on one without, it's ↩ (the reply box).
    #[gpui::test]
    fn shift_enter_opens_the_rows_mention_or_replies(cx: &mut TestAppContext) {
        let (root, cx, _) = window(cx, PLANNING);
        run(&root, cx, "list.open_mention");
        draw(cx);
        assert!(root.read_with(cx, |r, _| r.lists.mention.is_none()), "found and opened");
        assert_ne!(status(&root, cx), tw::NO_MENTION);
    }

    #[gpui::test]
    fn shift_enter_on_a_row_without_a_mention_is_return(cx: &mut TestAppContext) {
        let (root, cx, _) = window(cx, "ch_17421");
        run(&root, cx, "list.open_mention");
        assert_eq!(root.read_with(cx, |r, _| r.area), Area::Thread, "no @N: the reply box");
    }

    /// ⌥⌘X on a task's card in a panel closes it as not needed; with no task to act on, the status line says so.
    #[gpui::test]
    fn the_task_keys_close_the_task_card_with_the_keys(cx: &mut TestAppContext) {
        let (root, cx, fixture) = window(cx, PLANNING);
        run(&root, cx, "task.close_not_needed");
        assert_eq!(status(&root, cx), next_board::task_close::NO_TASK);
        cx.simulate_resize(gpui::size(px(1600.), px(900.)));
        let opened = cx.update(|window, cx| root.update(cx, |r, cx| r.open_item_panel("VEL-40", window, cx)));
        assert!(opened.is_some(), "VEL-40's card");
        draw(cx);
        run(&root, cx, "task.close_not_needed");
        let closed = fixture.borrow().tasks("VEL").into_iter().find(|t| t.r#ref == "VEL-40").is_some_and(|t| next_board::task_close::closed(&t));
        assert!(closed, "{:?}", fixture.borrow().acts());
    }

    /// A run's link opens its thread (here a run with no trigger post); one the board hasn't got says so.
    #[gpui::test]
    fn a_runs_link_opens_its_thread(cx: &mut TestAppContext) {
        let (root, cx, fixture) = window(cx, PLANNING);
        let other = {
            let b = fixture.borrow();
            b.channels().iter().map(|t| t.id.clone()).find(|t| t != PLANNING).expect("another channel")
        };
        let run: next_board::pb::Run = serde_json::from_value(serde_json::json!({"id": "run_77", "channel": {"id": other}})).expect("a run");
        fixture.borrow_mut().machines.runs.insert(0, run);
        root.update(cx, |r, cx| r.open_link("pm:run:run_77", cx));
        draw(cx);
        assert_eq!(root.read_with(cx, |r, _| r.current_thread()), Some(other));
        root.update(cx, |r, cx| r.open_link("pointman://run/run_5", cx));
        draw(cx);
        assert_eq!(root.read_with(cx, |r, _| r.status.clone()), next_board::thread_writes::RUN_GONE);
    }

    /// A project's link opens its board, an epic's its project's, a workflow's the Workflows panel on it.
    #[gpui::test]
    fn project_epic_and_workflow_links_open_them(cx: &mut TestAppContext) {
        let (root, cx, fixture) = window(cx, PLANNING);
        let link = |root: &gpui::Entity<Root>, cx: &mut VisualTestContext, l: &str| {
            root.update(cx, |r, cx| r.open_link(l, cx));
            draw(cx);
        };
        link(&root, cx, "pm:project:GTM");
        assert_eq!(root.read_with(cx, |r, _| r.place.clone()), Place::Project("GTM".into()));
        let epic = fixture.borrow().epics("VEL").into_iter().next().expect("one of VEL's epics");
        link(&root, cx, &format!("pm:epic:{}", epic.id));
        assert_eq!(root.read_with(cx, |r, _| r.place.clone()), Place::Project("VEL".into()));
        let flow = fixture.borrow().workflows().into_iter().next().expect("a workflow").name;
        link(&root, cx, &format!("pm:workflow:{flow}"));
        draw(cx);
        assert_eq!(root.read_with(cx, |r, _| r.place.clone()), Place::Project("VEL".into()), "the window stays where it was");
        let v = root.read_with(cx, |r, _| r.workflows_view()).expect("the Workflows panel");
        assert_eq!(v.read_with(cx, |v, _| v.selected().map(|w| w.name.clone())), Some(flow), "on it");
    }

    /// VEL-191: a workflow's link, or w on a post that links one, that waits for a list that failed goes with its panel:
    /// the panel opened later, the list here by then, isn't taken to it.
    #[gpui::test]
    fn a_workflow_link_waiting_on_a_failed_list_goes_with_its_panel(cx: &mut TestAppContext) {
        for link in [true, false] {
            let (root, cx, fixture) = window(cx, PLANNING);
            let names: Vec<String> = fixture.borrow().workflows().into_iter().map(|w| w.name).collect();
            let last = names.last().expect("a workflow").clone();
            {
                let mut f = fixture.borrow_mut();
                f.wf.deleted = names;
                f.loads.insert("workflows".into(), next_board::ListLoad::Failed { why: "connection refused".into(), offline: true });
            }
            if link {
                root.update(cx, |r, cx| r.open_link(&format!("pm:workflow:{last}"), cx));
                draw(cx);
                draw(cx);
            } else {
                run(&root, cx, "go.workflows");
                root.update(cx, |r, _| r.post_keys.workflow = Some(last.clone()));
                draw(cx);
            }
            let waits = |root: &gpui::Entity<Root>, cx: &mut VisualTestContext| root.read_with(cx, |r, _| r.lists.workflow.is_some() || r.post_keys.workflow.is_some());
            assert!(root.read_with(cx, |r, _| r.workflows_view().is_some()), "its panel");
            assert!(waits(&root, cx), "the list failed: it waits (link: {link})");
            assert!(run(&root, cx, "panels.close"));
            draw(cx);
            // the list comes, and the panel's opened later
            {
                let mut f = fixture.borrow_mut();
                f.wf.deleted.clear();
                f.loads.remove("workflows");
            }
            run(&root, cx, "go.workflows");
            draw(cx);
            let v = root.read_with(cx, |r, _| r.workflows_view()).expect("the Workflows panel");
            let on = v.read_with(cx, |v, _| v.selected().map(|w| w.name.clone()));
            assert!(on.is_some() && on.as_ref() != Some(&last), "not taken to it (link: {link}): {on:?}");
            assert!(!waits(&root, cx), "nothing waits (link: {link})");
        }
    }

    /// ⇧⌘A on a project's board asks first, then archives it: it leaves Projects for its Archived fold; ⇧⌘A again
    /// restores it.
    #[gpui::test]
    fn shift_cmd_a_archives_a_board_after_asking_and_restores_it(cx: &mut TestAppContext) {
        let (root, cx, fixture) = window(cx, PLANNING);
        root.update(cx, |r, _| r.open_place(Place::Project("GTM".into())));
        draw(cx);
        run(&root, cx, "project.archive");
        assert!(cx.has_pending_prompt(), "it asks first");
        cx.simulate_prompt_answer("Archive");
        draw(cx);
        let archived = |f: &Fixture| f.borrow().projects().iter().any(|p| p.key == "GTM" && next_board::project_writes::archived(p));
        assert!(archived(&fixture));
        assert_eq!(status(&root, cx), "Archived GTM. Restore brings it back.");
        let titles: Vec<String> = root.read_with(cx, |r, _| r.rows.iter().map(|r| r.title().to_string()).collect());
        assert!(titles.contains(&"Archived".to_string()), "its fold: {titles:?}");
        run(&root, cx, "project.archive");
        assert!(!archived(&fixture), "restored");
        assert_eq!(status(&root, cx), "Restored GTM");
    }

    /// From the accessibility tree: Show Menu on a row opens its menu, a Menu of MenuItems with the focus on the first;
    /// pressing Copy Link runs on the next frame, as a click would.
    #[gpui::test]
    fn the_row_menu_is_in_the_accessibility_tree_and_its_items_press(cx: &mut TestAppContext) {
        use next_ui::a11y::Screen;
        let (root, cx, _) = list_window(cx, PLANNING);
        let ix = root.read_with(cx, |r, _| r.items.iter().position(|i| i.thread.as_deref() == Some(PLANNING))).unwrap();
        let req = |action, n: u64| ActionRequest { action, target_tree: TreeId::ROOT, target_node: NodeId(n), data: None };
        assert!(root.update(cx, |r, cx| Screen::act(r, &req(A11yAction::ShowContextMenu, A_THREAD_ROW + ix as u64), cx)));
        draw(cx);
        let tree = root.read_with(cx, |r, cx| r.fragment(cx));
        let menu = tree.nodes.iter().find(|(id, _)| id.0 == A_ROW_MENU).map(|(_, n)| n.clone()).expect("the menu's node");
        assert_eq!(menu.role(), Role::Menu);
        let labels: Vec<String> = menu.children().iter().filter_map(|c| tree.nodes.iter().find(|(id, _)| id == c)).map(|(_, n)| n.label().unwrap_or_default().to_string()).collect();
        assert_eq!(labels.last().map(String::as_str), Some("Copy Link"), "{labels:?}");
        assert_eq!(tree.focus, Some(NodeId(A_ROW_MENU + 1)), "the focus on its first item");
        let last = A_ROW_MENU + labels.len() as u64;
        assert!(root.update(cx, |r, cx| Screen::act(r, &req(A11yAction::Click, last), cx)));
        draw(cx);
        assert!(root.read_with(cx, |r, _| r.lists.menu.is_none()));
        assert_eq!(status(&root, cx), "Copied the channel's link");
    }

    /// A row menu opened at the window's foot (a sidebar row there) is moved up into the window, all of it, as the post
    /// menu is, rather than running off its bottom; opened higher up, it stays where it was opened.
    #[gpui::test]
    fn a_menu_opened_at_the_windows_foot_stays_in_the_window(cx: &mut TestAppContext) {
        let (root, cx, _) = window(cx, PLANNING);
        let ix = root.read_with(cx, |r, _| r.items.iter().position(|i| i.thread.as_deref() == Some(PLANNING))).unwrap();
        let size = cx.update(|window, _| window.viewport_size());
        let menu_box = |root: &gpui::Entity<Root>, cx: &mut VisualTestContext| {
            root.read_with(cx, |r, _| r.rects.borrow().get(&A_ROW_MENU).copied()).expect("the menu's box")
        };
        let foot = gpui::point(px(40.), size.height - px(4.));
        root.update(cx, |r, cx| r.open_row_menu(ix, foot, cx));
        draw(cx);
        let b = menu_box(&root, cx);
        assert!(b.origin.y + b.size.height <= size.height, "all of it inside the window: {b:?} in {size:?}");
        assert!(b.origin.y < foot.y, "moved up: {b:?}");
        let high = gpui::point(px(40.), px(100.));
        root.update(cx, |r, cx| r.open_row_menu(ix, high, cx));
        draw(cx);
        let b = menu_box(&root, cx);
        // its box is inside its 1 pt edge
        let near = |a: Pixels, b: Pixels| (a - b).abs() <= px(2.);
        assert!(near(b.origin.x, high.x) && near(b.origin.y, high.y), "where it was opened: {b:?}");
    }
}
