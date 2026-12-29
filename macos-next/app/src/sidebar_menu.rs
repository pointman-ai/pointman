//! Arranging the sidebar (MB-821): your groups of channels are yours alone, the same on every device (core's groups); a
//! channel's rename and archive are core's, for everyone; leaving one is yours.
//!   - a channel's row right-clicked: Mark Channel Read while it has something new, Rename Channel…, Leave Channel,
//!     Archive Channel…, then Move to ▸, then Move Up and Down. Move to opens beside it (its hover, → or ↩): a field,
//!     the keys in it, then the other groups in the sidebar's order (8½ rows, the rest a scroll away), No Group while
//!     it's in one, New Group…; typing narrows them (Link to Task's matcher), and one matching none offers New Group
//!     “<typed>”. ↑↓ move, ↩ moves the channel and closes both, ← or Esc closes it, Esc again the menu (VEL-198)
//!   - a group's heading right-clicked: Rename Group…, Delete Group…, Move Up, Move Down
//!   - the sidebar's keys on the row it's on (keys.toml's sidebar.*): N New Group (with that channel in it), R Rename,
//!     dd or ⌫ leaves the channel, or deletes the group after asking (its channels go back to Channels), ⇧K ⇧J Move Up
//!     and Down (past a group's edge into the next), M Move to Group (its menu, Move to open), U Undo (the channel just left or
//!     archived), @ the channel's next mention of you you haven't read
//!   - a group's fold (F, Space, a click on its heading) is core's, so it's the same on every device
//!
//! Rename and New Group are the Rename sheet (sheets.rs), its target a channel (`ch_…`), a group (`group:<id>`) or a
//! group to make (`new-group:<a channel's id, or nothing>`).
//!
//! A child module of root.rs, so it reaches the window's own fields.

use gpui::{AnyElement, Context, IntoElement, Pixels, Point, PromptLevel, Render, Rgba, ScrollHandle, Window, anchored, div, prelude::*, px};
use next_board::sidebar_groups as sg;
use next_board::Group;
use next_theme::tokens::{Fill, Radius, Space, TypeStyle, alpha, pt};
use next_ui::accesskit::{Action as A11yAction, Node, NodeId, Role};
use next_ui::track;

use super::sheets::Kind;
use super::thread_writes::{RowMenu, Scope};
use next_board::thread_writes as tw;
use super::{A_SIDE_ROW, Root};

/// Move to's submenu's node ids: the menu, its field, then its rows (the row menu's are 9_750..9_762)
pub const A_MOVE_TO: u64 = 9_770;
const A_MOVE_FIELD: u64 = 9_771;
const A_MOVE_ROW0: u64 = 9_772;
const MOVE_ROWS: u64 = 28;
/// a row's height (at least 24 px to hit), and the group rows shown: the half row says more scroll, as macOS menus
const ROW_H: f32 = 26.;
const TALL: f32 = 8.5;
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

/// Move to's submenu while it's open: what's typed, the row it's on, its groups' scroll, and where it was first drawn.
#[derive(Clone, Default)]
pub struct MoveTo {
    pub query: String,
    pub at: usize,
    pub scroll: ScrollHandle,
    pub placed: Option<Point<Pixels>>,
}

/// What a row of Move to does.
#[derive(Clone, Debug, PartialEq)]
pub enum Pick {
    Group(String),
    NoGroup,
    /// New Group…: its name asked first
    NewGroup,
    /// New Group “<typed>”: made with that name
    Named(String),
}

/// Move to's rows: the groups with every word typed in their names (any case, as Link to Task's picker), in the
/// sidebar's order, the channel's own left out, a name two share told apart by a number ("Team (2)"); then No Group
/// while it's in one, and New Group…. Typed, matching none: New Group “<typed>” alone.
pub fn move_rows(groups: &[Group], its: Option<&str>, query: &str) -> Vec<(String, Pick)> {
    let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    let mut seen: Vec<&str> = vec![];
    let mut out = vec![];
    for g in groups {
        let n = seen.iter().filter(|s| **s == g.name).count();
        seen.push(&g.name);
        let name = if n == 0 { g.name.clone() } else { format!("{} ({})", g.name, n + 1) };
        if its != Some(g.id.as_str()) && words.iter().all(|w| name.to_lowercase().contains(w.as_str())) {
            out.push((name, Pick::Group(g.id.clone())));
        }
    }
    let typed = query.trim();
    if out.is_empty() && !typed.is_empty() {
        return vec![(format!("New Group \u{201c}{typed}\u{201d}"), Pick::Named(typed.to_string()))];
    }
    if its.is_some() {
        out.push(("No Group".into(), Pick::NoGroup));
    }
    out.push(("New Group\u{2026}".into(), Pick::NewGroup));
    out
}

/// A channel's menu: its words, what they do, and whether a line goes over it. `unread`: it has something new.
pub fn channel_items(unread: bool) -> Vec<(String, &'static str, bool)> {
    let mut items = vec![];
    if unread {
        items.push(("Mark Channel Read".to_string(), "side.read", false));
    }
    items.push(("Rename Channel\u{2026}".to_string(), "side.rename", unread));
    items.push(("Leave Channel".to_string(), "side.leave", false));
    items.push(("Archive Channel\u{2026}".to_string(), "side.archive", false));
    items.push(("Move to".to_string(), "side.move_to", true));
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
            // @: what its badge's click does (VEL-200)
            ("sidebar.mention", Some(Target::Channel(c))) => {
                let at = self.side_row_point(self.cursor);
                self.open_alerts(&c, at)
            }
            ("sidebar.move_to", Some(Target::Channel(c))) => {
                let at = self.side_row_point(self.cursor);
                self.open_side_menu_for(Target::Channel(c), at, cx);
                self.open_move_to();
                true
            }
            _ => false,
        };
        cx.notify();
        done
    }

    /// A channel's badge clicked, or @ on its row (VEL-200, James [80520]): core finds the posts behind it, its unread
    /// mentions of you while it shows @N, else its new posts; one opens, two or more are a menu at `at`
    /// (`row_menu_frame`). False: it has no badge.
    pub(super) fn open_alerts(&mut self, channel: &str, at: Point<Pixels>) -> bool {
        let counts = self.board.borrow().channel(channel).map(|c| (c.mentions, c.unread));
        let Some((mentions, unread)) = counts.filter(|(m, u)| *m > 0 || *u > 0) else { return false };
        self.lists.menu = None;
        self.board.borrow_mut().find_alerts(channel, mentions > 0);
        self.lists.alerts = Some((channel.to_string(), at, if mentions > 0 { mentions } else { unread }));
        true
    }

    /// The badge on sidebar row `i` clicked: its menu opens under the row.
    pub(super) fn badge_clicked(&mut self, i: usize, cx: &mut Context<Self>) {
        let Some(Target::Channel(c)) = self.side_target_at(i) else { return };
        self.cursor = i;
        let at = self.side_row_point(i);
        self.open_alerts(&c, at);
        cx.notify();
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
                let unread = self.board.borrow().channels().iter().find(|x| &x.id == c).is_some_and(|x| x.unread > 0 || x.mentions > 0);
                channel_items(unread)
            }
            Scope::Group(_) => group_items(),
            Scope::Workspaces { removing } => self.workspace_items(*removing),
            // the badge's posts, "name: message…" each, then Open Channel under a line
            Scope::Alerts(_) => {
                let mut items: Vec<(String, &'static str, bool)> =
                    self.lists.alert_items.iter().zip(tw::ALERT_RUNS).map(|(a, run)| (tw::alert_line(a), run, false)).collect();
                // a menu item's line goes over it: Open Channel's, under the posts (its still had it over the last post)
                items.push(("Open Channel".into(), "side.open", true));
                items
            }
            _ => vec![],
        }
    }

    /// A channel's or a group's menu item.
    pub(super) fn side_menu_run(&mut self, scope: &Scope, run: &str, window: &mut Window, cx: &mut Context<Self>) {
        let target = match scope {
            Scope::Channel(c) => Target::Channel(c.clone()),
            Scope::Group(g) => Target::Group(g.clone()),
            Scope::Workspaces { removing } => return self.workspace_run(run, *removing, window, cx),
            Scope::Alerts(c) => {
                let items = std::mem::take(&mut self.lists.alert_items);
                if let Some(a) = tw::alert_at(run).and_then(|i| items.get(i)) {
                    self.open_link(&format!("pm:post:{}", a.post), cx);
                } else if run == "side.open" {
                    self.open_place(Place::Channel(c.clone()));
                    self.area = super::Area::List;
                }
                cx.notify();
                return;
            }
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

    /// Move to's submenu open beside its row, the highlight on it: its hover, → or ↩ on it, VoiceOver's press, M.
    pub(super) fn open_move_to(&mut self) {
        let Some(menu) = self.lists.menu.clone() else { return };
        self.lists.hi = self.menu_items(&menu).iter().position(|(_, run, _)| *run == "side.move_to");
        self.lists.move_to = self.lists.hi.map(|_| MoveTo::default());
    }

    /// Each frame, before the rects are forgotten: where Move to was first drawn (moved up to fit the window), kept
    /// while typing shortens it, so its field stays under your eyes (as Spotlight's does).
    pub(super) fn move_to_place(&mut self) {
        let drawn = self.rects.borrow().get(&A_MOVE_TO).map(|b| b.origin);
        if let Some(m) = self.lists.move_to.as_mut().filter(|m| m.placed.is_none()) {
            m.placed = drawn;
        }
    }

    /// The channel whose Move to is open.
    fn moving(&self) -> Option<String> {
        match &self.lists.menu {
            Some(RowMenu { scope: Scope::Channel(c), .. }) if self.lists.move_to.is_some() => Some(c.clone()),
            _ => None,
        }
    }

    fn move_rows_now(&self) -> Vec<(String, Pick)> {
        let (Some(c), Some(m)) = (self.moving(), self.lists.move_to.as_ref()) else { return vec![] };
        let groups = self.board.borrow().groups();
        let its = sg::group_of(&groups, &c).map(|g| g.id.clone());
        move_rows(&groups, its.as_deref(), &m.query)
    }

    /// A Move to row picked: both menus close, and the channel moves (New Group's asks its name first).
    pub(super) fn move_pick(&mut self, channel: &str, pick: Pick, window: &mut Window, cx: &mut Context<Self>) {
        self.lists.menu = None;
        self.lists.move_to = None;
        match pick {
            Pick::Group(g) => self.side_move_to(channel, Some(&g)),
            Pick::NoGroup => self.side_move_to(channel, None),
            Pick::NewGroup => {
                self.side_new_group(Some(channel), window, cx);
            }
            Pick::Named(name) => {
                if let Err(why) = self.rename_side(&format!("new-group:{channel}"), &name) {
                    self.status = why;
                }
            }
        }
        cx.notify();
    }

    /// A key while Move to is open: what's typed narrows it, ↑↓ move, ↩ picks, ← or Esc close it; ⌘ keys go on.
    pub(super) fn move_to_key(&mut self, ks: &gpui::Keystroke, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let (Some(channel), Some(mut m)) = (self.moving(), self.lists.move_to.clone()) else { return false };
        if ks.modifiers.platform {
            return false;
        }
        let rows = self.move_rows_now();
        let n = rows.len().max(1);
        match ks.key.as_str() {
            "down" => m.at = (m.at + 1) % n,
            "up" => m.at = (m.at + n - 1) % n,
            "left" | "escape" => {
                self.lists.move_to = None;
                cx.notify();
                return true;
            }
            "enter" => {
                if let Some((_, pick)) = rows.into_iter().nth(m.at) {
                    self.move_pick(&channel, pick, window, cx);
                }
                return true;
            }
            "backspace" => {
                m.query.pop();
                m.at = 0;
            }
            _ => {
                let typed = ks.key_char.clone().unwrap_or_else(|| if ks.key.chars().count() == 1 { ks.key.clone() } else { String::new() });
                if typed.is_empty() || typed.chars().any(char::is_control) || ks.modifiers.control || ks.modifiers.alt {
                    return true;
                }
                m.query.push_str(&typed);
                m.at = 0;
            }
        }
        m.scroll.scroll_to_item(m.at);
        self.lists.move_to = Some(m);
        cx.notify();
        true
    }

    /// Move to's submenu while it's open, for its row in the row menu (thread_writes.rs) to draw beside it, as React's
    /// six beside a post menu's: the field, the groups (8½ rows, the rest a scroll away), a line, No Group and New Group….
    pub(super) fn move_to_element(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (Some(channel), Some(m)) = (self.moving(), self.lists.move_to.clone()) else { return None };
        let p = next_theme::palette(cx).clone();
        let rows = self.move_rows_now();
        let groups = rows.iter().take_while(|(_, pick)| matches!(pick, Pick::Group(_))).count();
        let (mut list, mut foot) = (vec![], vec![]);
        for (i, (words, pick)) in rows.into_iter().enumerate() {
            let c = channel.clone();
            // New Group…: the sidebar's N, which makes one with the channel in it
            let key = (pick == Pick::NewGroup).then(|| crate::menus::key(&self.keys, "sidebar.new_group")).flatten();
            let row = crate::menus::row(("move-to-row", i), div().truncate().child(words), key, &p)
                .child(track(&self.rects, A_MOVE_ROW0 + i as u64))
                .flex_none()
                .h(pt(ROW_H))
                .py_0()
                .when(i == m.at, |d| d.bg(alpha(p.accent, Fill::CHIP)))
                .on_click(cx.listener(move |r, _, window, cx| r.move_pick(&c, pick.clone(), window, cx)));
            if i < groups { list.push(row) } else { foot.push(row) }
        }
        let typed = m.query.trim();
        let said = (groups == 0 && !typed.is_empty()).then(|| format!("No group matches \u{201c}{typed}\u{201d}"));
        // Link to Task's field (link_task.rs), a row tall
        let field = div()
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .gap(pt(Space::S))
            .px(pt(Space::S))
            .h(pt(ROW_H))
            .mb(pt(Space::XS))
            .rounded(pt(Radius::CHIP))
            .bg(Rgba { a: 0.05, ..p.text })
            .child(track(&self.rects, A_MOVE_FIELD))
            .child(next_reply::icons::symbol("magnifyingglass", TypeStyle::Body.size(), next_reply::looks::tertiary(&p)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .min_w_0()
                    .when(!m.query.is_empty(), |d| d.child(div().min_w_0().truncate().child(m.query.clone())))
                    .child(div().flex_none().w(px(2.)).h(pt(TypeStyle::Body.size() + 2.)).bg(p.highlight))
                    .when(m.query.is_empty(), |d| d.child(div().text_color(next_reply::looks::prompt(&p)).child("Find a group"))),
            );
        let menu = div()
            .id("move-to-menu")
            .occlude()
            .relative()
            .children(crate::terminals::Terminals::cover())
            .child(track(&self.rects, A_MOVE_TO))
            .w(pt(220.))
            .p(pt(Space::XS))
            .flex()
            .flex_col()
            .rounded(pt(Radius::CONTROL))
            .border_1()
            .border_color(p.edge)
            .bg(p.surface)
            .shadow_md()
            .text_color(p.text)
            .child(field)
            .when_some(said, |d, s| d.child(div().h(pt(ROW_H)).px(pt(Space::S)).flex().items_center().text_color(p.dim).child(div().min_w_0().truncate().child(s))))
            .child(div().id("move-to-groups").flex().flex_col().max_h(pt(ROW_H * TALL)).overflow_y_scroll().track_scroll(&m.scroll).children(list))
            .when(groups > 0, |d| d.child(div().my(pt(Space::XS)).h(px(1.)).bg(p.edge)))
            .children(foot);
        // beside its row, a hair past its right edge, its field level with it, kept inside the window; then where it
        // was first drawn
        let beside = match m.placed {
            Some(at) => anchored().position(at),
            None => anchored().offset(gpui::point(px(4.), px(-4.))),
        };
        let beside = beside.snap_to_window_with_margin(gpui::Edges::all(px(8.))).child(menu);
        Some(div().absolute().top_0().left(gpui::relative(1.)).child(beside).into_any_element())
    }

    /// Move to's nodes while it's open: a Menu of its field (with the focus) and its rows.
    pub(super) fn move_to_nodes(&self, nodes: &mut Vec<(NodeId, Node)>, kids: &mut Vec<NodeId>) -> Option<NodeId> {
        let m = self.lists.move_to.as_ref().filter(|_| self.moving().is_some())?;
        let rects = self.rects.borrow();
        let placed = |n: &mut Node, id: u64| {
            if let Some(b) = rects.get(&id) {
                n.set_bounds(next_ui::arect(*b));
            }
        };
        let mut field = Node::new(Role::SearchInput);
        field.set_label("Find a group");
        field.set_value(m.query.clone());
        placed(&mut field, A_MOVE_FIELD);
        nodes.push((NodeId(A_MOVE_FIELD), field));
        let mut inside = vec![NodeId(A_MOVE_FIELD)];
        for (i, (words, _)) in self.move_rows_now().into_iter().take(MOVE_ROWS as usize).enumerate() {
            let id = A_MOVE_ROW0 + i as u64;
            let mut n = Node::new(Role::MenuItem);
            n.set_label(words);
            n.set_selected(i == m.at);
            n.add_action(A11yAction::Click);
            placed(&mut n, id);
            nodes.push((NodeId(id), n));
            inside.push(NodeId(id));
        }
        let mut menu = Node::new(Role::Menu);
        menu.set_label("Move to");
        placed(&mut menu, A_MOVE_TO);
        menu.set_children(inside);
        nodes.push((NodeId(A_MOVE_TO), menu));
        kids.push(NodeId(A_MOVE_TO));
        Some(NodeId(A_MOVE_FIELD))
    }

    /// Whether `id` is one of Move to's rows, while it's open.
    pub(super) fn is_move_to_row(&self, id: u64) -> bool {
        self.moving().is_some() && (A_MOVE_ROW0..A_MOVE_ROW0 + MOVE_ROWS).contains(&id)
    }

    /// A Move to row pressed from the accessibility tree: picked on the next frame (New Group… needs the window). False:
    /// not one of its rows.
    pub(super) fn move_to_press(&mut self, id: u64, cx: &mut Context<Self>) -> bool {
        let i = id.wrapping_sub(A_MOVE_ROW0);
        let (Some(c), Some((_, pick))) = (self.moving(), self.move_rows_now().into_iter().take(MOVE_ROWS as usize).nth(i as usize)) else { return false };
        self.lists.picked = Some((c, pick));
        cx.notify();
        true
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
            next_ui::a11y::attach_untethered(window, cx, next_ui::APP_NAME);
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

    /// VEL-200 (James [80520]): a channel's badge opens what's behind it, not the channel: one post at once, two or more
    /// as a menu of "name: message…" lines, short, then Open Channel; an item opens its post.
    #[gpui::test]
    fn a_badge_opens_its_post_or_a_short_menu_of_them(cx: &mut TestAppContext) {
        let (root, cx, _) = window(cx);
        let i = root.read_with(cx, |r, _| {
            r.rows.iter().position(|row| matches!(row, Row::Item { place: Place::Channel(_), badge: Some(_), .. })).expect("a channel with a badge")
        });
        root.update(cx, |r, cx| r.badge_clicked(i, cx));
        draw(cx);
        let menu = root.read_with(cx, |r, _| {
            assert!(r.lists.alerts.is_none(), "found");
            assert_ne!(r.status, tw::NO_ALERTS);
            r.lists.menu.clone().map(|m| (m.clone(), r.side_menu_items(&m.scope)))
        });
        // one post: opened at once, no menu
        let Some((menu, items)) = menu else { return };
        assert!(matches!(menu.scope, Scope::Alerts(_)), "{:?}", menu.scope);
        assert!(items.len() >= 3 && items.len() <= tw::ALERT_ROWS + 1, "{items:?}");
        assert_eq!(items.last().map(|i| i.0.as_str()), Some("Open Channel"));
        // the menu's one line is over Open Channel, under the posts
        assert_eq!(items.iter().filter(|i| i.2).map(|i| i.0.as_str()).collect::<Vec<_>>(), ["Open Channel"]);
        assert!(items.iter().all(|(w, _, _)| w.chars().count() <= tw::ALERT_CHARS && (w == "Open Channel" || w.contains(": "))), "{items:?}");
        let run = items[0].1;
        root.update_in(cx, |r, window, cx| r.side_menu_run(&menu.scope, run, window, cx));
        draw(cx);
        root.read_with(cx, |r, _| assert!(r.lists.menu.is_none() && r.lists.alert_items.is_empty(), "closed, its post opened"));
    }

    /// VEL-200 (sheepgpt [80580]): two alerts that read the same each open their own post, and the menu takes the keys:
    /// ↓ moves its highlight, ↩ opens the highlighted post, Esc closes it.
    #[gpui::test]
    fn alike_alerts_open_their_own_post_from_the_keys(cx: &mut TestAppContext) {
        let (root, cx, f) = window(cx);
        let posts = f.borrow().posts("ch_17421");
        assert!(posts.len() >= 2, "a channel with two posts");
        let alike = |p: &next_board::Post| tw::Alert { post: p.id.clone(), author: "velocity".into(), words: "the same words".into() };
        let open = |root: &gpui::Entity<Root>, cx: &mut VisualTestContext| {
            root.update(cx, |r, cx| {
                r.lists.alert_items = vec![alike(&posts[0]), alike(&posts[1])];
                r.lists.menu = Some(RowMenu { thread: String::new(), at: gpui::point(px(40.), px(120.)), scope: Scope::Alerts("ch_17421".into()), unread: false });
                r.lists.hi = Some(0);
                cx.notify();
            });
        };
        let key = |root: &gpui::Entity<Root>, cx: &mut VisualTestContext, k: &str| {
            cx.update(|window, cx| root.update(cx, |r, cx| r.row_menu_key(&gpui::Keystroke::parse(k).unwrap(), window, cx)))
        };
        open(&root, cx);
        let items = root.read_with(cx, |r, _| r.side_menu_items(&Scope::Alerts("ch_17421".into())));
        assert_eq!(items[0].0, items[1].0, "they read the same");
        assert_ne!(items[0].1, items[1].1, "each its own run");
        assert!(key(&root, cx, "down"));
        assert!(key(&root, cx, "enter"));
        draw(cx);
        assert_eq!(root.read_with(cx, |r, _| r.current_thread()).as_deref(), Some("ch_17421"));
        assert_eq!(root.read_with(cx, |r, _| r.post_ix), Some(1), "the second alert's post, not the first");
        open(&root, cx);
        assert!(key(&root, cx, "escape"));
        assert!(root.read_with(cx, |r, _| r.lists.menu.is_none()), "Esc closes it");
    }

    fn group_name(f: &Fixture, channel: &str) -> Option<String> {
        sg::group_of(&f.borrow().groups(), channel).map(|g| g.name.clone())
    }

    fn side(root: &gpui::Entity<Root>, cx: &mut VisualTestContext, i: usize, run: &str) {
        let at = gpui::point(px(40.), px(100.));
        root.update(cx, |r, cx| r.open_side_menu(i, at, cx));
        let scope = root.read_with(cx, |r, _| r.lists.menu.clone()).expect("its menu").scope;
        cx.update(|window, cx| root.update(cx, |r, cx| r.side_menu_run(&scope, run, window, cx)));
        draw(cx);
    }

    /// Keys pressed the app's way (Root::on_key first); true: each was taken.
    fn keys(root: &gpui::Entity<Root>, cx: &mut VisualTestContext, keys: &str) -> bool {
        let all = keys.split(' ').all(|k| cx.update(|window, cx| root.update(cx, |r, cx| r.on_key(&gpui::Keystroke::parse(k).unwrap(), window, cx))));
        draw(cx);
        all
    }

    /// M on a channel: its menu with Move to open, and Move to's rows.
    fn move_to(root: &gpui::Entity<Root>, cx: &mut VisualTestContext, i: usize) -> Vec<String> {
        root.update(cx, |r, _| r.cursor = i);
        cx.update(|window, cx| root.update(cx, |r, cx| r.run("sidebar.move_to", window, cx)));
        draw(cx);
        root.read_with(cx, |r, _| r.move_rows_now().into_iter().map(|(w, _)| w).collect())
    }

    /// New Group… from Move to (↑ from the field wraps to it): its name is asked first; Save makes it, the channel in it.
    #[gpui::test]
    fn new_group_asks_its_name_and_puts_the_channel_in_it(cx: &mut TestAppContext) {
        let (root, cx, fixture) = window(cx);
        let (i, channel) = loose_channel(&root, cx, &fixture);
        assert_eq!(move_to(&root, cx, i).last().map(String::as_str), Some("New Group\u{2026}"));
        assert!(keys(&root, cx, "up enter"));
        assert_eq!(root.read_with(cx, |r, _| r.sheet_title()), "New group");
        assert_eq!(group_name(&fixture, &channel), None, "nothing made yet");
        let field = root.read_with(cx, |r, _| r.sheet.as_ref().unwrap().fields[0].clone());
        cx.update(|_, cx| field.update(cx, |f, cx| f.set_text("Ops", cx)));
        cx.update(|window, cx| root.update(cx, |r, cx| r.sheet_go(window, cx)));
        draw(cx);
        assert_eq!(group_name(&fixture, &channel).as_deref(), Some("Ops"));
    }

    /// Move to: typing narrows the groups (any case), ↩ moves the channel to the group's end and closes both menus; in a
    /// group, its own is left out and No Group takes it out; a name matching none offers New Group “…”, ↩ making it.
    #[gpui::test]
    fn move_to_filters_and_return_moves_the_channel(cx: &mut TestAppContext) {
        let (root, cx, fixture) = window(cx);
        let (i, channel) = loose_channel(&root, cx, &fixture);
        assert_eq!(move_to(&root, cx, i), ["pm-velocity", "pm-pointman", "general", "random", "New Group\u{2026}"]);
        let tree = root.read_with(cx, |r, cx| {
            use next_ui::a11y::Screen;
            r.fragment(cx)
        });
        assert_eq!(tree.focus, Some(NodeId(A_MOVE_FIELD)), "the field has the focus");
        assert!(keys(&root, cx, "G e N"));
        assert_eq!(root.read_with(cx, |r, _| r.move_rows_now().into_iter().map(|(w, _)| w).collect::<Vec<_>>()), ["general", "New Group\u{2026}"]);
        assert!(keys(&root, cx, "enter"));
        assert!(root.read_with(cx, |r, _| r.lists.menu.is_none() && r.lists.move_to.is_none()), "both closed");
        let last = fixture.borrow().groups().iter().find(|g| g.name == "general").and_then(|g| sg::ids(g).last().map(str::to_string));
        assert_eq!(last.as_deref(), Some(channel.as_str()), "at its end");
        let i = root.read_with(cx, |r, _| r.rows.iter().position(|row| row.place() == Some(&Place::Channel(channel.clone())))).unwrap();
        assert_eq!(move_to(&root, cx, i), ["pm-velocity", "pm-pointman", "random", "No Group", "New Group\u{2026}"], "its own left out");
        assert!(keys(&root, cx, "up up enter"));
        assert_eq!(group_name(&fixture, &channel), None);
        let i = root.read_with(cx, |r, _| r.rows.iter().position(|row| row.place() == Some(&Place::Channel(channel.clone())))).unwrap();
        move_to(&root, cx, i);
        assert!(keys(&root, cx, "o p s x backspace"));
        assert_eq!(root.read_with(cx, |r, _| r.move_rows_now()), [("New Group \u{201c}ops\u{201d}".to_string(), Pick::Named("ops".into()))]);
        assert!(keys(&root, cx, "enter"));
        assert_eq!(group_name(&fixture, &channel).as_deref(), Some("ops"));
    }

    /// The menu's keys: ↓ to Move to, → opens it, ← closes it, ↩ opens it again; Esc closes it, Esc again the menu.
    #[gpui::test]
    fn move_to_opens_and_closes_from_the_keys(cx: &mut TestAppContext) {
        let (root, cx, fixture) = window(cx);
        let (i, channel) = loose_channel(&root, cx, &fixture);
        root.update(cx, |r, cx| r.open_side_menu(i, gpui::point(px(40.), px(100.)), cx));
        let at = root.read_with(cx, |r, _| r.side_menu_items(&Scope::Channel(channel.clone())).iter().position(|(_, run, _)| *run == "side.move_to")).unwrap();
        let open = |root: &gpui::Entity<Root>, cx: &mut VisualTestContext| root.read_with(cx, |r, _| (r.lists.menu.is_some(), r.lists.move_to.is_some()));
        assert!(keys(&root, cx, &vec!["down"; at + 1].join(" ")));
        assert_eq!(root.read_with(cx, |r, _| r.lists.hi), Some(at));
        assert!(keys(&root, cx, "right"));
        assert_eq!(open(&root, cx), (true, true));
        assert!(keys(&root, cx, "left"));
        assert_eq!(open(&root, cx), (true, false));
        assert!(keys(&root, cx, "enter"));
        assert_eq!(open(&root, cx), (true, true));
        assert!(keys(&root, cx, "escape"));
        assert_eq!(open(&root, cx), (true, false));
        assert!(keys(&root, cx, "escape"));
        assert_eq!(open(&root, cx), (false, false));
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
        side(&root, cx, i, "side.archive");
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
        let home = root.read_with(cx, |r, _| r.place.clone());
        let i = root.read_with(cx, |r, _| r.rows.iter().position(|row| row.title() == "Updates")).expect("an unread channel");
        let run = |id: &str, cx: &mut VisualTestContext| cx.update(|window, cx| root.update(cx, |r, cx| r.run(id, window, cx)));
        root.update(cx, |r, _| r.cursor = i - 1);
        run("sidebar.next", cx);
        draw(cx);
        let unread = |f: &Fixture| f.borrow().channel("ch_17421").unwrap().unread;
        assert_eq!(root.read_with(cx, |r, _| (r.cursor, r.place.clone())), (i, home), "pointed at, not opened");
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
    fn a_channels_menu_has_one_move_to_and_its_rows_narrow_and_tell_two_of_a_name_apart() {
        let s = |t: &str, l: bool| (t.to_string(), l);
        assert_eq!(
            channel_items(true).into_iter().map(|(t, _, l)| (t, l)).collect::<Vec<_>>(),
            [s("Mark Channel Read", false), s("Rename Channel\u{2026}", true), s("Leave Channel", false), s("Archive Channel\u{2026}", false),
             s("Move to", true), s("Move Up", true), s("Move Down", false)]
        );
        let groups = [g("grp_1", "Work"), g("grp_2", "Team"), g("grp_3", "Team"), g("grp_4", "semantic-router")];
        let words = |its: Option<&str>, q: &str| move_rows(&groups, its, q).into_iter().map(|(w, _)| w).collect::<Vec<_>>();
        assert_eq!(words(Some("grp_1"), ""), ["Team", "Team (2)", "semantic-router", "No Group", "New Group\u{2026}"]);
        assert_eq!(words(None, " tEAm "), ["Team", "Team (2)", "New Group\u{2026}"], "any case; no No Group out of a group");
        assert_eq!(move_rows(&groups, None, "router")[0], ("semantic-router".to_string(), Pick::Group("grp_4".into())));
        assert_eq!(move_rows(&groups, Some("grp_1"), "work"), [("New Group \u{201c}work\u{201d}".to_string(), Pick::Named("work".into()))], "its own isn't a match");
    }
}
