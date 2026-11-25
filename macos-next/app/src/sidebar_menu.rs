//! Arranging the sidebar (MB-821): your groups of channels are yours alone, the same on every device (core's groups); a
//! channel's rename and archive are core's, for everyone; leaving one is yours.
//!   - a channel's row right-clicked: Mark Channel Read while it has something new, Rename Channel…, Leave Channel,
//!     Archive Channel…, then Move to each other group, No Group while it's in one, New Group…, then Move Up and Down
//!   - a group's heading right-clicked: Rename Group…, Delete Group…, Move Up, Move Down
//!   - the sidebar's keys on the row it's on (keys.toml's sidebar.*): N New Group (with that channel in it), R Rename,
//!     dd or ⌫ leaves the channel, or deletes the group after asking (its channels go back to Channels), ⇧K ⇧J Move Up
//!     and Down (past a group's edge into the next), M Move to Group (its menu), U Undo (the channel just left or
//!     archived), @ the channel's next mention of you you haven't read
//!   - a group's fold (F, Space, a click on its heading) is core's, so it's the same on every device
//!
//! Rename and New Group are the Rename sheet (sheets.rs), its target a channel (`ch_…`), a group (`group:<id>`) or a
//! group to make (`new-group:<a channel's id, or nothing>`).
//!
//! A child module of root.rs, so it reaches the window's own fields.

use gpui::{Context, IntoElement, Pixels, Point, PromptLevel, Render, Window, div, prelude::*, px};
use next_board::sidebar_groups as sg;
use next_board::Group;
use next_theme::tokens::{Radius, Space, pt};

use super::sheets::Kind;
use super::thread_writes::{RowMenu, Scope};
use super::{A_SIDE_ROW, Root};
use crate::sidebar::{Place, Row};

/// The actions this module does for Root::run.
pub const RUNS: [&str; 8] =
    ["sidebar.new_group", "sidebar.rename", "sidebar.delete", "sidebar.move_down", "sidebar.move_up", "sidebar.move_to", "sidebar.undo", "sidebar.mention"];

/// A channel being dragged in the sidebar: what's under the pointer says its name.
#[derive(Clone, Debug)]
pub struct ChannelDrag {
    pub id: String,
    pub title: String,
}

impl Render for ChannelDrag {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = next_theme::palette(cx).clone();
        div().px(pt(Space::S)).py(pt(Space::XS)).rounded(pt(Radius::CONTROL)).bg(p.surface).border_1().border_color(p.edge).text_color(p.text).child(self.title.clone())
    }
}

/// Where a drop on a sidebar row puts a channel.
#[derive(Clone, Debug, PartialEq)]
pub enum Drop {
    /// first in a group
    Group(String),
    /// after this channel, in the group it's in (none: out of every group)
    After(String),
    /// out of every group
    Loose,
}

/// What U brings back.
#[derive(Clone, Debug, PartialEq)]
pub enum Undo {
    /// a channel archived for everyone (RestoreChannel)
    Archived(String),
    /// a channel you left (JoinChannel), and the group it was in
    Left(String, Option<String>),
}

/// What a sidebar row is to arrange: a channel (not a DM), or a group's heading, by id.
#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    Channel(String),
    Group(String),
}

/// The groups a channel can move to, as its menu says them: "Move to Work", a name two groups share told apart by a
/// number ("Move to Work (2)"); with each one's id.
pub fn move_labels(groups: &[Group], its: Option<&str>) -> Vec<(String, String)> {
    let mut seen: Vec<&str> = vec![];
    let mut out = vec![];
    for g in groups {
        let n = seen.iter().filter(|s| **s == g.name).count();
        seen.push(&g.name);
        if its == Some(g.id.as_str()) {
            continue;
        }
        let words = if n == 0 { format!("Move to {}", g.name) } else { format!("Move to {} ({})", g.name, n + 1) };
        out.push((words, g.id.clone()));
    }
    out
}

/// A channel's menu: its words, what they do, and whether a line goes over it. `unread`: it has something new; `groups`:
/// your groups; `its`: the id of the one it's in.
pub fn channel_items(unread: bool, groups: &[Group], its: Option<&str>) -> Vec<(String, &'static str, bool)> {
    let mut items = vec![];
    if unread {
        items.push(("Mark Channel Read".to_string(), "side.read", false));
    }
    items.push(("Rename Channel\u{2026}".to_string(), "side.rename", unread));
    items.push(("Leave Channel".to_string(), "side.leave", false));
    items.push(("Archive Channel\u{2026}".to_string(), "side.archive", false));
    let mut first = true;
    for (words, _) in move_labels(groups, its) {
        items.push((words, "side.to_group", first));
        first = false;
    }
    if its.is_some() {
        items.push(("No Group".to_string(), "side.no_group", first));
        first = false;
    }
    items.push(("New Group\u{2026}".to_string(), "side.new_group", first));
    items.push(("Move Up".to_string(), "side.up", true));
    items.push(("Move Down".to_string(), "side.down", false));
    items
}

/// A group's heading's menu.
pub fn group_items() -> Vec<(String, &'static str, bool)> {
    vec![
        ("Rename Group\u{2026}".to_string(), "side.rename", false),
        ("Delete Group\u{2026}".to_string(), "side.delete", false),
        ("Move Up".to_string(), "side.up", true),
        ("Move Down".to_string(), "side.down", false),
    ]
}

/// "Delete the group Work?" and what becomes of its channels.
pub fn delete_group_ask(name: &str) -> String {
    format!("Delete the group {name}?")
}

pub const DELETE_GROUP_DETAIL: &str = "Only you have it. Its channels go back to Channels.";

impl Root {
    /// What sidebar row `i` is to arrange, if anything.
    fn side_target_at(&self, i: usize) -> Option<Target> {
        match self.rows.get(i)? {
            Row::Item { place: Place::Channel(id), icon, .. } if icon != "@" => Some(Target::Channel(id.clone())),
            Row::Heading { id, .. } => id.strip_prefix("group:").map(|g| Target::Group(g.to_string())),
            _ => None,
        }
    }

    /// What a channel dropped on sidebar row `i` does; None: nothing takes it there.
    pub(super) fn side_drop(&self, i: usize) -> Option<Drop> {
        match self.rows.get(i)? {
            Row::Heading { id, .. } if id == "loose" => Some(Drop::Loose),
            Row::Heading { id, .. } => id.strip_prefix("group:").map(|g| Drop::Group(g.to_string())),
            Row::Item { place: Place::Channel(c), .. } => Some(Drop::After(c.clone())),
            _ => None,
        }
    }

    /// A channel dropped there.
    pub(super) fn side_dropped(&mut self, channel: &str, at: &Drop) {
        let groups = self.board.borrow().groups();
        let (group, after) = match at {
            Drop::Group(g) => (Some(g.clone()), None),
            Drop::After(c) if c == channel => return,
            Drop::After(c) => match sg::group_of(&groups, c) {
                Some(g) => (Some(g.id.clone()), Some(c.clone())),
                None => (None, None),
            },
            Drop::Loose => (None, None),
        };
        // out of every group already: nothing to do
        if group.is_none() && sg::group_of(&groups, channel).is_none() {
            return;
        }
        let done = self.board.borrow_mut().move_channel(channel, group.as_deref(), after.as_deref());
        self.side_done(done);
    }

    /// The channels there are: Move Up and Down skip a group's others.
    fn present_channels(&self) -> Vec<String> {
        self.board.borrow().channels().into_iter().map(|c| c.id).collect()
    }

    /// A write answered: why not, on the status line; the sidebar as the board has it now either way.
    fn side_done(&mut self, done: Result<(), String>) -> bool {
        let ok = done.is_ok();
        if let Err(why) = done {
            self.status = why;
        }
        self.refresh_rows();
        ok
    }

    fn channel_name(&self, channel: &str) -> String {
        self.board.borrow().channel(channel).map(|c| next_board::title(&c)).unwrap_or_default()
    }

    fn group_name(&self, group: &str) -> String {
        self.board.borrow().groups().into_iter().find(|g| g.id == group).map(|g| g.name).unwrap_or_default()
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
                self.board.borrow_mut().find_mention(&c);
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
                let groups = b.groups();
                let its = sg::group_of(&groups, c).map(|g| g.id.clone());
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
            ("side.leave", Target::Channel(c)) => {
                self.side_leave(c);
            }
            ("side.archive", Target::Channel(c)) => self.side_archive(c, window, cx),
            ("side.to_group", Target::Channel(c)) => {
                let groups = self.board.borrow().groups();
                let its = sg::group_of(&groups, c).map(|g| g.id.clone());
                if let Some((_, id)) = move_labels(&groups, its.as_deref()).into_iter().find(|(w, _)| w == words) {
                    self.side_move_to(c, Some(&id));
                }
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

    /// A group's heading folded or unfolded, on every device of yours. False: there's no such group here.
    pub(super) fn fold_group(&mut self, group: &str) -> bool {
        let folded = self.board.borrow().groups().iter().find(|g| g.id == group).map(|g| g.folded);
        let Some(folded) = folded else { return false };
        let done = self.board.borrow_mut().fold_group(group, !folded);
        self.side_done(done)
    }

    /// A channel to a group's end (None: out of every group).
    fn side_move_to(&mut self, channel: &str, group: Option<&str>) {
        let groups = self.board.borrow().groups();
        let after = group.and_then(|g| sg::end_of(&groups, g, channel).after);
        let done = self.board.borrow_mut().move_channel(channel, group, after.as_deref());
        self.side_done(done);
    }

    /// N: a new group, its name typed first (the Rename sheet), with the channel to go in it.
    fn side_new_group(&mut self, channel: Option<&str>, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.open_rename_sheet(&format!("new-group:{}", channel.unwrap_or_default()), "", window, cx);
        true
    }

    /// R: the Rename sheet on a channel (its name, for everyone) or a group (yours).
    fn side_rename(&mut self, t: &Target, window: &mut Window, cx: &mut Context<Self>) -> bool {
        match t {
            Target::Channel(c) => {
                let name = self.channel_name(c);
                self.open_rename_sheet(c, &name, window, cx);
            }
            Target::Group(g) => {
                let name = self.group_name(g);
                self.open_rename_sheet(&format!("group:{g}"), &name, window, cx);
            }
        }
        true
    }

    /// The Rename sheet on `target` (`ch_…`, `group:<id>`, `new-group:<ch_…>`), `now` in its field.
    pub(super) fn open_rename_sheet(&mut self, target: &str, now: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.open_sheet(Kind::Rename, window, cx);
        if let Some(s) = self.sheet.as_mut() {
            s.thread = Some(target.to_string());
            let f = s.fields[0].clone();
            f.update(cx, |f, cx| f.set_text(now, cx));
        }
    }

    /// Save in the Rename sheet on a group, or Create on a new one: Ok(true) done, Ok(false) not one of these (a
    /// channel's: thread_writes.rs); Err, core's words.
    pub(super) fn rename_side(&mut self, target: &str, typed: &str) -> Result<bool, String> {
        if let Some(group) = target.strip_prefix("group:") {
            self.board.borrow_mut().rename_group(group, typed)?;
            self.refresh_rows();
            return Ok(true);
        }
        if let Some(channel) = target.strip_prefix("new-group:") {
            let made = self.board.borrow_mut().create_group(typed)?;
            if !channel.is_empty() {
                // it's made either way: a move core turns down is said on the status line
                let done = self.board.borrow_mut().move_channel(channel, Some(&made.id), None);
                self.side_done(done);
            }
            self.refresh_rows();
            return Ok(true);
        }
        Ok(false)
    }

    /// dd or ⌫: a channel left at once (U joins it again), a group deleted after asking.
    fn side_delete(&mut self, t: &Target, window: &mut Window, cx: &mut Context<Self>) -> bool {
        match t {
            Target::Group(g) => {
                let name = self.group_name(g);
                let answer = window.prompt(PromptLevel::Warning, &delete_group_ask(&name), Some(DELETE_GROUP_DETAIL), &["Delete", "Cancel"], cx);
                let group = g.clone();
                cx.spawn_in(window, async move |this, cx| {
                    if answer.await == Ok(0) {
                        let _ = this.update(cx, |r, cx| {
                            let done = r.board.borrow_mut().delete_group(&group);
                            if r.side_done(done) {
                                r.status = format!("Deleted the group {name}");
                            }
                            cx.notify();
                        });
                    }
                })
                .detach();
                true
            }
            Target::Channel(c) => self.side_leave(c),
        }
    }

    /// Out of a channel: it leaves your sidebar, and its group. U joins it again.
    fn side_leave(&mut self, channel: &str) -> bool {
        let name = self.channel_name(channel);
        let group = sg::group_of(&self.board.borrow().groups(), channel).map(|g| g.id.clone());
        let done = self.board.borrow_mut().leave_channel(channel);
        if !self.side_done(done) {
            return false;
        }
        self.lists.undo = Some(Undo::Left(channel.to_string(), group));
        self.status = format!("Left {name} \u{b7} U joins it again");
        true
    }

    /// Archive Channel…: after asking, for everyone; U restores it.
    fn side_archive(&mut self, channel: &str, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.channel_name(channel);
        let answer = window.prompt(PromptLevel::Warning, &sg::archive_ask(&name), Some(sg::ARCHIVE_DETAIL), &["Archive", "Cancel"], cx);
        let channel = channel.to_string();
        cx.spawn_in(window, async move |this, cx| {
            if answer.await == Ok(0) {
                let _ = this.update(cx, |r, cx| {
                    let done = r.board.borrow_mut().archive_channel(&channel);
                    if r.side_done(done) {
                        r.status = format!("Archived {name} \u{b7} U restores it");
                        r.lists.undo = Some(Undo::Archived(channel));
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    /// U: the channel just left or archived, back. False: nothing to bring back.
    fn side_undo(&mut self) -> bool {
        let Some(undo) = self.lists.undo.take() else { return false };
        match undo {
            Undo::Archived(c) => {
                let done = self.board.borrow_mut().restore_channel(&c);
                self.side_done(done);
            }
            Undo::Left(c, group) => {
                let done = self.board.borrow_mut().join_channel(&c);
                if self.side_done(done) && group.is_some() {
                    self.side_move_to(&c, group.as_deref());
                }
            }
        }
        true
    }

    /// ⇧K ⇧J: a channel up or down past its group's edge, or a group among the groups.
    fn side_step(&mut self, t: &Target, by: i32) -> bool {
        let groups = self.board.borrow().groups();
        let done = match t {
            Target::Channel(c) => match sg::step(&groups, c, by, &self.present_channels()) {
                Some(s) => self.board.borrow_mut().move_channel(c, s.group.as_deref(), s.after.as_deref()),
                None => return false,
            },
            Target::Group(g) => match sg::step_group(&groups, g, by) {
                Some(after) => self.board.borrow_mut().move_group(g, after.as_deref()),
                None => return false,
            },
        };
        // the keys stay on what moved
        let keep = self.rows.get(self.cursor).map(row_key);
        let moved = self.side_done(done);
        if let Some(k) = keep
            && let Some(i) = self.rows.iter().position(|r| row_key(r) == k)
        {
            self.cursor = i;
        }
        moved
    }
}

/// What a row is, whatever its indent or badge: a channel moved to another group is the same row.
fn row_key(r: &Row) -> String {
    match r {
        Row::Item { place, .. } => format!("{place:?}"),
        Row::Panel { panel, .. } => format!("{panel:?}"),
        Row::Heading { id, .. } => id.clone(),
        Row::Label(t) => t.clone(),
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
        let groups = f.borrow().groups();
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

    fn group_name(f: &Fixture, channel: &str) -> Option<String> {
        sg::group_of(&f.borrow().groups(), channel).map(|g| g.name.clone())
    }

    fn side(root: &gpui::Entity<Root>, cx: &mut VisualTestContext, i: usize, run: &str, words: &str) {
        let at = gpui::point(px(40.), px(100.));
        root.update(cx, |r, cx| r.open_side_menu(i, at, cx));
        let scope = root.read_with(cx, |r, _| r.lists.menu.clone()).expect("its menu").scope;
        cx.update(|window, cx| root.update(cx, |r, cx| r.side_menu_run(&scope, run, words, window, cx)));
        draw(cx);
    }

    /// New Group… from a channel's menu: its name is asked first; Save makes it, the channel in it.
    #[gpui::test]
    fn new_group_asks_its_name_and_puts_the_channel_in_it(cx: &mut TestAppContext) {
        let (root, cx, fixture) = window(cx);
        let (i, channel) = loose_channel(&root, cx, &fixture);
        let words: Vec<String> = root.read_with(cx, |r, _| r.side_menu_items(&Scope::Channel(channel.clone())).into_iter().map(|(t, _, _)| t).collect());
        assert!(words.contains(&"Rename Channel\u{2026}".to_string()) && words.contains(&"New Group\u{2026}".to_string()), "{words:?}");
        side(&root, cx, i, "side.new_group", "New Group\u{2026}");
        assert_eq!(root.read_with(cx, |r, _| r.sheet_title()), "New group");
        assert_eq!(group_name(&fixture, &channel), None, "nothing made yet");
        let field = root.read_with(cx, |r, _| r.sheet.as_ref().unwrap().fields[0].clone());
        cx.update(|_, cx| field.update(cx, |f, cx| f.set_text("Ops", cx)));
        cx.update(|window, cx| root.update(cx, |r, cx| r.sheet_go(window, cx)));
        draw(cx);
        assert_eq!(group_name(&fixture, &channel).as_deref(), Some("Ops"));
    }

    /// Move to a group from its menu puts it at the group's end; No Group takes it out.
    #[gpui::test]
    fn move_to_a_group_and_out_again(cx: &mut TestAppContext) {
        let (root, cx, fixture) = window(cx);
        let (i, channel) = loose_channel(&root, cx, &fixture);
        side(&root, cx, i, "side.to_group", "Move to general");
        let last = fixture.borrow().groups().iter().find(|g| g.name == "general").and_then(|g| sg::ids(g).last().map(str::to_string));
        assert_eq!(last.as_deref(), Some(channel.as_str()), "at its end");
        let i = root.read_with(cx, |r, _| r.rows.iter().position(|row| row.place() == Some(&Place::Channel(channel.clone())))).unwrap();
        side(&root, cx, i, "side.no_group", "No Group");
        assert_eq!(group_name(&fixture, &channel), None);
    }

    /// A channel dropped on a group goes first in it, on a channel after that one; on Channels, out of its group.
    #[gpui::test]
    fn a_channel_dropped_goes_where_its_dropped(cx: &mut TestAppContext) {
        let (root, cx, fixture) = window(cx);
        let row = |root: &gpui::Entity<Root>, cx: &mut VisualTestContext, title: &str| {
            root.read_with(cx, |r, _| r.rows.iter().position(|x| x.title() == title).unwrap())
        };
        let drop = |cx: &mut VisualTestContext, channel: &str, on: &str| {
            let i = row(&root, cx, on);
            root.update(cx, |r, _| {
                let at = r.side_drop(i).expect("it takes a channel");
                r.side_dropped(channel, &at);
            });
        };
        let general = |f: &Fixture| f.borrow().groups().iter().find(|g| g.name == "general").map(|g| sg::ids(g).map(str::to_string).collect::<Vec<_>>()).unwrap();
        drop(cx, "ch_34001", "general");
        assert_eq!(general(&fixture), ["ch_34001", "ch_32001", "ch_32002"], "first in the group");
        // (one from another group: with none left out of a group, Channels has no heading to drop on)
        drop(cx, "ch_31003", "Welcome");
        assert_eq!(general(&fixture), ["ch_34001", "ch_32001", "ch_31003", "ch_32002"], "after that channel");
        drop(cx, "ch_34001", "Channels");
        assert_eq!(group_name(&fixture, "ch_34001"), None, "out of its group");
        let today = row(&root, cx, "Today");
        assert_eq!(root.read_with(cx, |r, _| r.side_drop(today)), None, "Today takes none");
    }

    /// Archive Channel… asks first; Archive takes it off the sidebar, and U restores it.
    #[gpui::test]
    fn archive_channel_asks_then_u_restores_it(cx: &mut TestAppContext) {
        let (root, cx, fixture) = window(cx);
        let (i, channel) = loose_channel(&root, cx, &fixture);
        side(&root, cx, i, "side.archive", "Archive Channel\u{2026}");
        assert!(cx.has_pending_prompt(), "it asks first");
        cx.simulate_prompt_answer("Archive");
        draw(cx);
        assert!(fixture.borrow().channels().iter().all(|c| c.id != channel), "gone");
        let done = cx.update(|window, cx| root.update(cx, |r, cx| r.run("sidebar.undo", window, cx)));
        assert!(done);
        assert!(fixture.borrow().channels().iter().any(|c| c.id == channel), "back");
    }

    /// dd leaves the channel the keys are on, with no question; U joins it again.
    #[gpui::test]
    fn dd_leaves_a_channel_and_u_joins_it_again(cx: &mut TestAppContext) {
        let (root, cx, fixture) = window(cx);
        let (i, channel) = loose_channel(&root, cx, &fixture);
        root.update(cx, |r, _| r.cursor = i);
        let run = |id: &str, cx: &mut VisualTestContext| cx.update(|window, cx| root.update(cx, |r, cx| r.run(id, window, cx)));
        assert!(run("sidebar.delete", cx));
        assert!(!cx.has_pending_prompt(), "nothing to ask: it's yours, and U undoes it");
        assert!(fixture.borrow().channels().iter().all(|c| c.id != channel), "out of your sidebar");
        assert!(run("sidebar.undo", cx));
        assert!(fixture.borrow().channels().iter().any(|c| c.id == channel), "in it again");
    }

    /// J past a channel only points at it: nothing opens and nothing's read. Return opens it, with the keys in its posts.
    #[gpui::test]
    fn the_keys_pass_a_channel_without_opening_it(cx: &mut TestAppContext) {
        let (root, cx, fixture) = window(cx);
        let i = root.read_with(cx, |r, _| r.rows.iter().position(|row| row.title() == "Updates")).expect("an unread channel");
        let run = |id: &str, cx: &mut VisualTestContext| cx.update(|window, cx| root.update(cx, |r, cx| r.run(id, window, cx)));
        root.update(cx, |r, _| r.cursor = i - 1);
        run("sidebar.next", cx);
        draw(cx);
        let unread = |f: &Fixture| f.borrow().channel("ch_17421").unwrap().unread;
        assert_eq!(root.read_with(cx, |r, _| (r.cursor, r.place.clone())), (i, Place::Today), "pointed at, not opened");
        assert!(unread(&fixture) > 0, "and not read");
        run("sidebar.open", cx);
        draw(cx);
        assert_eq!(root.read_with(cx, |r, _| (r.place.clone(), r.area)), (Place::Channel("ch_17421".into()), crate::root::Area::Thread));
        assert_eq!(unread(&fixture), 0, "opened: read");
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

    fn g(id: &str, name: &str) -> Group {
        Group { id: id.into(), name: name.into(), ..Default::default() }
    }

    #[test]
    fn a_channels_menu_has_its_groups_and_tells_two_of_a_name_apart() {
        let groups = [g("grp_1", "Work"), g("grp_2", "Team"), g("grp_3", "Team")];
        let words = |items: Vec<(String, &'static str, bool)>| items.into_iter().map(|(t, _, l)| (t, l)).collect::<Vec<_>>();
        let s = |t: &str, l: bool| (t.to_string(), l);
        assert_eq!(
            words(channel_items(true, &groups, Some("grp_1"))),
            [s("Mark Channel Read", false), s("Rename Channel\u{2026}", true), s("Leave Channel", false), s("Archive Channel\u{2026}", false),
             s("Move to Team", true), s("Move to Team (2)", false), s("No Group", false), s("New Group\u{2026}", false), s("Move Up", true), s("Move Down", false)]
        );
        assert_eq!(move_labels(&groups, Some("grp_1")), [("Move to Team".to_string(), "grp_2".to_string()), ("Move to Team (2)".to_string(), "grp_3".to_string())]);
        assert_eq!(
            words(channel_items(false, &[], None)),
            [s("Rename Channel\u{2026}", false), s("Leave Channel", false), s("Archive Channel\u{2026}", false), s("New Group\u{2026}", true), s("Move Up", true), s("Move Down", false)]
        );
    }
}
