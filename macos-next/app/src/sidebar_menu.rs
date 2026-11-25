//! Arranging the sidebar (VEL-104; James, thread 649 [11146]), as the Mac app does it (SidebarArrange.swift and
//! MainWindow.swift's channel row menu): your groups of channels are yours alone (your setting `app.sidebar.groups`,
//! the same on every device of yours), a channel's rename and delete are core's, for everyone.
//!   - a channel's row right-clicked: Mark Channel Read while it has something new, Rename Channel…, Delete Channel…,
//!     then Move to each other group, No Group while it's in one, New Group, then Move Up and Move Down
//!   - a group's heading right-clicked: Rename Group…, Delete Group, Move Up, Move Down
//!   - the sidebar's keys on the row it's on (keys.toml's sidebar.*): N New Group (with that channel in it), R Rename,
//!     dd or ⌫ Delete (a channel after asking; a group at once, its channels back to the list), ⇧K ⇧J Move Up and
//!     Down (past a group's edge into the next), M Move to Group (its menu), U Undo (the channel or group just deleted),
//!     @ the channel's next mention of you you haven't read
//!   - a group's fold (F, Space, a click on its heading) is kept in your settings, so it's the same on every device
//!
//! Rename is the Rename sheet (sheets.rs), its target a channel (`ch_…`) or a group (`group:<name>`).
//!
//! A child module of root.rs, so it reaches the window's own fields.

use gpui::{Context, Pixels, Point, PromptLevel, Window, px};
use next_board::sidebar_groups::{self as sg, Kept};

use super::sheets::Kind;
use super::thread_writes::{RowMenu, Scope};
use super::{A_SIDE_ROW, Root};
use crate::sidebar::{Place, Row};

/// The actions this module does for Root::run.
pub const RUNS: [&str; 8] =
    ["sidebar.new_group", "sidebar.rename", "sidebar.delete", "sidebar.move_down", "sidebar.move_up", "sidebar.move_to", "sidebar.undo", "sidebar.mention"];

/// What U brings back.
#[derive(Clone, Debug, PartialEq)]
pub enum Undo {
    /// a channel deleted for everyone (RestoreChannel)
    Channel(String),
    /// a group taken away, and where it was
    Group(usize, Kept),
}

/// What a sidebar row is to arrange: a channel (not a DM), or a group's heading.
#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    Channel(String),
    Group(String),
}

/// A channel's menu (MainWindow.swift's): its words, what they do, and whether a line goes over it. `unread`: it has
/// something new; `groups`: your groups; `its`: the one it's in.
pub fn channel_items(unread: bool, groups: &[Kept], its: Option<&str>) -> Vec<(String, &'static str, bool)> {
    let mut items = vec![];
    if unread {
        items.push(("Mark Channel Read".to_string(), "side.read", false));
    }
    items.push(("Rename Channel\u{2026}".to_string(), "side.rename", unread));
    items.push(("Delete Channel\u{2026}".to_string(), "side.delete", false));
    let mut first = true;
    for g in groups.iter().filter(|g| Some(g.name.as_str()) != its) {
        items.push((format!("Move to {}", g.name), "side.to_group", first));
        first = false;
    }
    if its.is_some() {
        items.push(("No Group".to_string(), "side.no_group", first));
        first = false;
    }
    items.push(("New Group".to_string(), "side.new_group", first));
    items.push(("Move Up".to_string(), "side.up", true));
    items.push(("Move Down".to_string(), "side.down", false));
    items
}

/// A group's heading's menu.
pub fn group_items() -> Vec<(String, &'static str, bool)> {
    vec![
        ("Rename Group\u{2026}".to_string(), "side.rename", false),
        ("Delete Group".to_string(), "side.delete", false),
        ("Move Up".to_string(), "side.up", true),
        ("Move Down".to_string(), "side.down", false),
    ]
}

impl Root {
    /// What sidebar row `i` is to arrange, if anything.
    fn side_target_at(&self, i: usize) -> Option<Target> {
        match self.rows.get(i)? {
            Row::Item { place: Place::Channel(id), icon, .. } if icon != "@" => Some(Target::Channel(id.clone())),
            Row::Heading { id, .. } => id.strip_prefix("group:").map(|g| Target::Group(g.to_string())),
            _ => None,
        }
    }

    /// The channels (not DMs) there are, in the board's order: Move Up and Down skip the others.
    fn present_channels(&self) -> Vec<String> {
        self.board.borrow().channels().into_iter().filter(|c| !next_board::is_dm(c)).map(|c| c.id).collect()
    }

    /// Your groups changed: the whole setting again, shown at once; why not on the status line.
    fn save_groups(&mut self, groups: Vec<Kept>) {
        let done = self.board.borrow_mut().set_groups(groups);
        if let Err(why) = done {
            self.status = why;
        }
        self.refresh_rows();
    }

    /// The sidebar's keys on the row it's on (Root::run's `RUNS`).
    pub(super) fn run_sidebar(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let target = self.side_target_at(self.cursor);
        let done = match (id, target) {
            ("sidebar.undo", _) => self.side_undo(),
            ("sidebar.new_group", t) => {
                let channel = match t {
                    Some(Target::Channel(c)) => Some(c),
                    _ => None,
                };
                self.side_new_group(channel.as_deref(), window, cx)
            }
            (_, None) => false,
            ("sidebar.rename", Some(t)) => self.side_rename(&t, window, cx),
            ("sidebar.delete", Some(t)) => self.side_delete(&t, window, cx),
            ("sidebar.move_up", Some(t)) => self.side_step(&t, -1),
            ("sidebar.move_down", Some(t)) => self.side_step(&t, 1),
            ("sidebar.mention", Some(Target::Channel(c))) => {
                self.board.borrow_mut().find_mention(&c, "");
                self.lists.mention = Some(c);
                true
            }
            ("sidebar.move_to", Some(Target::Channel(c))) => {
                let at = self.side_row_point(self.cursor);
                self.open_side_menu_for(Target::Channel(c), at, cx);
                true
            }
            _ => false,
        };
        cx.notify();
        done
    }

    /// Where a sidebar row's menu opens from the keys or VoiceOver: over its words.
    fn side_row_point(&self, i: usize) -> Point<Pixels> {
        match self.rects.borrow().get(&(A_SIDE_ROW + i as u64)) {
            Some(b) => gpui::point(b.origin.x + px(40.), b.origin.y + b.size.height),
            None => gpui::point(px(40.), px(120.)),
        }
    }

    /// A sidebar row right-clicked: its menu, if it's a channel's or a group's.
    pub(crate) fn open_side_menu(&mut self, i: usize, at: Point<Pixels>, cx: &mut Context<Self>) {
        if let Some(t) = self.side_target_at(i) {
            self.cursor = i;
            self.open_side_menu_for(t, at, cx);
        }
    }

    /// VoiceOver's Show Menu on a sidebar row.
    pub(super) fn show_side_menu(&mut self, i: usize, cx: &mut Context<Self>) -> bool {
        if self.side_target_at(i).is_none() {
            return false;
        }
        let at = self.side_row_point(i);
        self.open_side_menu(i, at, cx);
        true
    }

    fn open_side_menu_for(&mut self, t: Target, at: Point<Pixels>, cx: &mut Context<Self>) {
        let scope = match t {
            Target::Channel(c) => Scope::Channel(c),
            Target::Group(g) => Scope::Group(g),
        };
        self.lists.menu = Some(RowMenu { thread: String::new(), at, scope, unread: false });
        cx.notify();
    }

    /// A channel's or a group's menu items, as the board has them now.
    pub(super) fn side_menu_items(&self, scope: &Scope) -> Vec<(String, &'static str, bool)> {
        match scope {
            Scope::Channel(c) => {
                let b = self.board.borrow();
                let unread = b.channels().iter().find(|x| &x.id == c).is_some_and(|x| x.unread > 0 || x.mentions > 0);
                let groups = b.kept_groups();
                let its = sg::group_of(&groups, c).map(str::to_string);
                channel_items(unread, &groups, its.as_deref())
            }
            Scope::Group(_) => group_items(),
            _ => vec![],
        }
    }

    /// A channel's or a group's menu item, its words with it (Move to's group is in them).
    pub(super) fn side_menu_run(&mut self, scope: &Scope, run: &str, words: &str, window: &mut Window, cx: &mut Context<Self>) {
        let target = match scope {
            Scope::Channel(c) => Target::Channel(c.clone()),
            Scope::Group(g) => Target::Group(g.clone()),
            _ => return,
        };
        match (run, &target) {
            ("side.read", Target::Channel(c)) => {
                let done = self.board.borrow_mut().read_channel(c);
                self.status = match done {
                    Ok(()) => "Marked channel read".into(),
                    Err(why) => why,
                };
                self.refresh_rows();
            }
            ("side.rename", t) => {
                self.side_rename(t, window, cx);
            }
            ("side.delete", t) => {
                self.side_delete(t, window, cx);
            }
            ("side.to_group", Target::Channel(c)) => {
                let name = words.strip_prefix("Move to ").unwrap_or(words).to_string();
                self.side_move_to(c, Some(&name));
            }
            ("side.no_group", Target::Channel(c)) => self.side_move_to(c, None),
            ("side.new_group", Target::Channel(c)) => {
                self.side_new_group(Some(c), window, cx);
            }
            ("side.up", t) => {
                self.side_step(t, -1);
            }
            ("side.down", t) => {
                self.side_step(t, 1);
            }
            _ => {}
        }
        cx.notify();
    }

    /// A group's heading folded or unfolded, in your settings. False: the board keeps none (it folds here alone).
    pub(super) fn fold_group(&mut self, name: &str) -> bool {
        let mut groups = self.board.borrow().kept_groups();
        if !groups.iter().any(|g| g.name == name) {
            return false;
        }
        sg::toggle(&mut groups, name);
        let done = self.board.borrow_mut().set_groups(groups);
        done.is_ok()
    }

    /// A channel into a group (None: out of every group, back to the list).
    fn side_move_to(&mut self, channel: &str, group: Option<&str>) {
        let mut groups = self.board.borrow().kept_groups();
        match sg::move_to(&mut groups, channel, group, None) {
            Ok(()) => self.save_groups(groups),
            Err(why) => self.status = why,
        }
    }

    /// N: a new group at the end, with the channel in it, and its name to type (the Rename sheet on it).
    fn side_new_group(&mut self, channel: Option<&str>, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let mut groups = self.board.borrow().kept_groups();
        match sg::add(&mut groups, None, channel) {
            Ok(name) => {
                self.save_groups(groups);
                self.open_rename_sheet(&format!("group:{name}"), &name, window, cx);
                true
            }
            Err(why) => {
                self.status = why;
                false
            }
        }
    }

    /// R: the Rename sheet on a channel (its name, for everyone) or a group (yours).
    fn side_rename(&mut self, t: &Target, window: &mut Window, cx: &mut Context<Self>) -> bool {
        match t {
            Target::Channel(c) => {
                let name = self.board.borrow().channels().into_iter().find(|x| &x.id == c).map(|x| next_board::title(&x)).unwrap_or_default();
                self.open_rename_sheet(c, &name, window, cx);
            }
            Target::Group(g) => self.open_rename_sheet(&format!("group:{g}"), g, window, cx),
        }
        true
    }

    /// The Rename sheet on `target` (a thread, `ch_…`, `group:<name>`), `now` in its field.
    pub(super) fn open_rename_sheet(&mut self, target: &str, now: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.open_sheet(Kind::Rename, window, cx);
        if let Some(s) = self.sheet.as_mut() {
            s.thread = Some(target.to_string());
            let f = s.fields[0].clone();
            f.update(cx, |f, cx| f.set_text(now, cx));
        }
    }

    /// Save in the Rename sheet on a channel or a group: Ok(true) done, Ok(false) not one of these; Err, core's words.
    pub(super) fn rename_side(&mut self, target: &str, typed: &str) -> Result<bool, String> {
        if let Some(group) = target.strip_prefix("group:") {
            let mut groups = self.board.borrow().kept_groups();
            sg::rename(&mut groups, group, typed)?;
            self.save_groups(groups);
            return Ok(true);
        }
        if target.starts_with("ch_") {
            self.board.borrow_mut().rename_channel(target, typed)?;
            self.refresh_rows();
            return Ok(true);
        }
        Ok(false)
    }

    /// dd or ⌫: a group at once (its channels back to the list), a channel after asking, for everyone. U brings either
    /// back.
    fn side_delete(&mut self, t: &Target, window: &mut Window, cx: &mut Context<Self>) -> bool {
        match t {
            Target::Group(g) => {
                let mut groups = self.board.borrow().kept_groups();
                let Some((at, gone)) = sg::delete(&mut groups, g) else { return false };
                self.save_groups(groups);
                self.lists.undo = Some(Undo::Group(at, gone));
                self.status = format!("Deleted the group {g} \u{b7} U brings it back");
            }
            Target::Channel(c) => {
                let name = self.board.borrow().channels().into_iter().find(|x| &x.id == c).map(|x| next_board::title(&x)).unwrap_or_default();
                let answer = window.prompt(PromptLevel::Warning, &sg::delete_ask(&name), Some(sg::DELETE_DETAIL), &["Delete", "Cancel"], cx);
                let channel = c.clone();
                cx.spawn_in(window, async move |this, cx| {
                    if answer.await == Ok(0) {
                        let _ = this.update(cx, |r, cx| r.side_delete_now(&channel, &name, cx));
                    }
                })
                .detach();
            }
        }
        true
    }

    /// Delete answered yes: the channel gone for everyone, U to bring it back.
    pub(crate) fn side_delete_now(&mut self, channel: &str, name: &str, cx: &mut Context<Self>) {
        let done = self.board.borrow_mut().delete_channel(channel);
        match done {
            Ok(()) => {
                self.lists.undo = Some(Undo::Channel(channel.to_string()));
                self.status = format!("Deleted #{name} \u{b7} U brings it back");
                self.refresh_rows();
            }
            Err(why) => self.status = why,
        }
        cx.notify();
    }

    /// U: the channel or group just deleted, back. False: nothing to bring back.
    fn side_undo(&mut self) -> bool {
        let Some(undo) = self.lists.undo.take() else { return false };
        match undo {
            Undo::Channel(c) => {
                let done = self.board.borrow_mut().restore_channel(&c);
                if let Err(why) = done {
                    self.status = why;
                }
            }
            Undo::Group(at, g) => {
                let mut groups = self.board.borrow().kept_groups();
                groups.insert(at.min(groups.len()), g);
                self.save_groups(groups);
            }
        }
        self.refresh_rows();
        true
    }

    /// ⇧K ⇧J: a channel up or down past its group's edge, or a group among the groups.
    fn side_step(&mut self, t: &Target, by: i32) -> bool {
        let mut groups = self.board.borrow().kept_groups();
        let moved = match t {
            Target::Channel(c) => {
                let present = self.present_channels();
                match sg::step(&mut groups, c, by, &present) {
                    Ok(m) => m,
                    Err(why) => {
                        self.status = why;
                        false
                    }
                }
            }
            Target::Group(g) => sg::step_group(&mut groups, g, by),
        };
        if moved {
            let keep = self.rows.get(self.cursor).cloned();
            self.save_groups(groups);
            // the keys stay on what moved
            if let Some(k) = keep
                && let Some(i) = self.rows.iter().position(|r| *r == k)
            {
                self.cursor = i;
            }
        }
        moved
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{TestAppContext, VisualTestContext};
    use next_board::{Board as _, FixtureBoard, SharedBoard};
    use next_theme::settings::Settings;
    use std::cell::RefCell;
    use std::rc::Rc;

    type Fixture = Rc<RefCell<FixtureBoard>>;

    fn window(cx: &mut TestAppContext) -> (gpui::Entity<Root>, &mut VisualTestContext, Fixture) {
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
        draw(cx);
        (root, cx, fixture)
    }

    fn draw(cx: &mut VisualTestContext) {
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear());
        cx.run_until_parked();
    }

    /// The sidebar row of a channel that isn't in a group, and its id.
    fn loose_channel(root: &gpui::Entity<Root>, cx: &mut VisualTestContext, f: &Fixture) -> (usize, String) {
        let groups = f.borrow().kept_groups();
        root.read_with(cx, |r, _| {
            r.rows
                .iter()
                .enumerate()
                .find_map(|(i, row)| match row {
                    Row::Item { place: Place::Channel(c), icon, .. } if icon != "@" && sg::group_of(&groups, c).is_none() => Some((i, c.clone())),
                    _ => None,
                })
                .expect("a channel in no group")
        })
    }

    fn side(root: &gpui::Entity<Root>, cx: &mut VisualTestContext, i: usize, run: &str, words: &str) {
        let at = gpui::point(px(40.), px(100.));
        root.update(cx, |r, cx| r.open_side_menu(i, at, cx));
        let scope = root.read_with(cx, |r, _| r.lists.menu.clone()).expect("its menu").scope;
        cx.update(|window, cx| root.update(cx, |r, cx| r.side_menu_run(&scope, run, words, window, cx)));
        draw(cx);
    }

    /// New Group from a channel's menu: a group with it in it, and the Rename sheet on the group; Save names it.
    #[gpui::test]
    fn new_group_puts_the_channel_in_it_and_asks_its_name(cx: &mut TestAppContext) {
        let (root, cx, fixture) = window(cx);
        let (i, channel) = loose_channel(&root, cx, &fixture);
        let words: Vec<String> = root.read_with(cx, |r, _| r.side_menu_items(&Scope::Channel(channel.clone())).into_iter().map(|(t, _, _)| t).collect());
        assert!(words.contains(&"Rename Channel\u{2026}".to_string()) && words.contains(&"New Group".to_string()), "{words:?}");
        side(&root, cx, i, "side.new_group", "New Group");
        assert_eq!(sg::group_of(&fixture.borrow().kept_groups(), &channel), Some("New Group"));
        assert_eq!(root.read_with(cx, |r, _| r.sheet_title()), "Rename group");
        let field = root.read_with(cx, |r, _| r.sheet.as_ref().unwrap().fields[0].clone());
        cx.update(|_, cx| field.update(cx, |f, cx| f.set_text("Ops", cx)));
        cx.update(|window, cx| root.update(cx, |r, cx| r.sheet_go(window, cx)));
        draw(cx);
        assert_eq!(sg::group_of(&fixture.borrow().kept_groups(), &channel), Some("Ops"));
    }

    /// Delete Channel… asks first; Delete takes it away for everyone, and U brings it back.
    #[gpui::test]
    fn delete_channel_asks_then_u_brings_it_back(cx: &mut TestAppContext) {
        let (root, cx, fixture) = window(cx);
        let (i, channel) = loose_channel(&root, cx, &fixture);
        side(&root, cx, i, "side.delete", "Delete Channel\u{2026}");
        assert!(cx.has_pending_prompt(), "it asks first");
        cx.simulate_prompt_answer("Delete");
        draw(cx);
        assert!(fixture.borrow().channels().iter().all(|c| c.id != channel), "gone");
        let done = cx.update(|window, cx| root.update(cx, |r, cx| r.run("sidebar.undo", window, cx)));
        assert!(done);
        assert!(fixture.borrow().channels().iter().any(|c| c.id == channel), "back");
    }

    /// The sidebar's Roadmap (first under Projects) opens a Project panel on the Roadmap; asked again, that panel comes
    /// forward rather than a second one.
    #[gpui::test]
    fn the_sidebars_roadmap_opens_a_project_panel_on_it(cx: &mut TestAppContext) {
        let (root, cx, _fixture) = window(cx);
        let ix = root.read_with(cx, |r, _| r.rows.iter().position(|row| row.title() == "Roadmap")).expect("the Roadmap's row under Projects");
        assert_eq!(root.read_with(cx, |r, _| r.rows[ix].panel()), Some(crate::sidebar::SidePanel::Roadmap));
        let on_roadmap = |root: &gpui::Entity<Root>, cx: &mut VisualTestContext| {
            root.read_with(cx, |r, cx| {
                r.panels.held.values().filter(|p| matches!(p, crate::root::panels::Panel::Project(v) if v.read(cx).on_roadmap())).count()
            })
        };
        for _ in 0..2 {
            cx.update(|window, cx| root.update(cx, |r, cx| r.open_side_panel(crate::sidebar::SidePanel::Roadmap, window, cx)));
            draw(cx);
            assert_eq!(on_roadmap(&root, cx), 1, "one Roadmap panel, brought forward the second time");
        }
    }

    fn g(name: &str, channels: &[&str]) -> Kept {
        Kept { name: name.into(), channels: channels.iter().map(|c| c.to_string()).collect(), folded: false }
    }

    #[test]
    fn a_channels_menu_is_swifts() {
        let groups = [g("Work", &["grp_2"]), g("Team", &[])];
        let words = |items: Vec<(String, &'static str, bool)>| items.into_iter().map(|(t, _, l)| (t, l)).collect::<Vec<_>>();
        let s = |t: &str, l: bool| (t.to_string(), l);
        assert_eq!(
            words(channel_items(true, &groups, Some("Work"))),
            [s("Mark Channel Read", false), s("Rename Channel\u{2026}", true), s("Delete Channel\u{2026}", false), s("Move to Team", true),
             s("No Group", false), s("New Group", false), s("Move Up", true), s("Move Down", false)]
        );
        assert_eq!(words(channel_items(false, &[], None)), [s("Rename Channel\u{2026}", false), s("Delete Channel\u{2026}", false), s("New Group", true), s("Move Up", true), s("Move Down", false)]);
    }
}
