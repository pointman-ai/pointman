//! The main window's panels (the Mac app's Panels.swift and PanelsView.swift): the column right of the thread list is a
//! tree of panels, tmux's way, kept by next-panes' tile tree. With one panel it's the window as it always was: the open
//! thread. ⌘D or ⌃W v opens a panel, which asks "What goes here?" (a picker: type to find, ↑↓ and ↩, or a row's
//! number; Esc closes it); ⌃W h l (⌥⌘← →) move the keys across the panels and on to the thread list and the sidebar.
//!
//! A thread panel's posts and reply box: the focused thread panel's are the window's own (`Root::posts_view`,
//! `Root::reply`, the list's selection), so every key and the list work on the panel with the focus. The others keep
//! theirs in their `Slot` until they're focused again. A panel drags by its bar onto another, landing on the side the
//! pointer is nearest (Esc cancels). The gap between two panels is a divider: drag it to share the room differently (its
//! share in a pill while it moves), double-click it to even every panel out; keys resize too.
//!
//! A child module of root.rs, so it reaches the window's own fields.

use std::collections::HashMap;

use gpui::{AnyElement, Context, Entity, Focusable, IntoElement, Window, div, prelude::*, relative, rems};
use next_actions::Stroke;
use next_panes::tiles::{Axis, Content, Dir, Node as TreeNode, Tile, TileId, Tiles, Zone};
use next_reply::ReplyBox;
use next_theme::palette;
use next_ui::accesskit::{Action as A11yAction, Node, NodeId, Role};
use next_ui::track;

use super::{Area, Root};

/// the panels' node ids: 40_000 to 49_999. A panel's: 40_100 + 40 a place (its tile id mod 200) + one of these
pub const A_PANELS: u64 = 40_000;
pub const A_PANEL0: u64 = 40_100;
pub const P_PANEL: u64 = 0;
pub const P_CLOSE: u64 = 1;
pub const P_FIELD: u64 = 2;
/// a picker's rows: P_ROW0 + its number (up to 30)
pub const P_ROW0: u64 = 10;
/// the dividers between panels: A_DIVIDER0 + the split's place in the tree (its order, depth first), up to 89
pub const A_DIVIDER0: u64 = 40_010;
pub const A_PANELS_END: u64 = 50_000;

pub fn panel_node(tile: TileId, part: u64) -> u64 {
    A_PANEL0 + (tile % 200) * 40 + part
}

/// What a picker row puts in its panel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Thread,
    Project,
    Rota,
    Terminal,
    File,
    Artifact,
    Inbox,
    NeedsYou,
    Machines,
    Usage,
    Pinned,
    Workflows,
    Extensions,
    Traces,
}

/// What goes here?'s rows, in the Mac app's order (PanelsView.swift's PanelChooser: its kinds, Inbox's lists beside
/// it, then the extensions' panes: here the trace extension's), each with why it can't go here yet, if it can't.
/// Extensions is the panes your extensions have open (next-panes' view: Release 18, Linear's board…), as the extensions
/// manager the Mac app opens there isn't Next's.
pub const ROWS: [(Kind, &str, Option<&str>); 14] = [
    (Kind::Thread, "Thread", None),
    (Kind::Project, "Project", None),
    (Kind::Rota, "Rota", Some("not in Next yet")),
    (Kind::Terminal, "Terminal", Some("terminal panels are next-terminal's, not in a panel yet")),
    (Kind::File, "File", Some("from a post's file")),
    (Kind::Artifact, "Artifact", Some("from a post's file")),
    (Kind::Inbox, "Inbox", Some("not in Next yet")),
    (Kind::NeedsYou, "Needs you", Some("not in Next yet")),
    (Kind::Machines, "Machines", Some("not in Next yet")),
    (Kind::Usage, "Usage", Some("not in Next yet")),
    (Kind::Pinned, "Pinned", Some("not in Next yet")),
    (Kind::Workflows, "Workflows", None),
    (Kind::Extensions, "Extensions", None),
    (Kind::Traces, "Traces", None),
];

/// A thread panel's own views while another thread panel has the window's.
pub struct Slot {
    pub thread: Option<String>,
    pub posts_view: Option<Entity<next_posts::ThreadView>>,
    pub posts_thread: Option<String>,
    pub reply: Entity<ReplyBox>,
    pub reply_thread: Option<String>,
    pub post_ix: Option<usize>,
}

pub enum Panel {
    /// a thread: `None` while it's the active one (its views are the window's)
    Thread(Option<Slot>),
    Project(Entity<next_projects::ProjectsView>),
    Workflows(Entity<next_workflows::WorkflowsView>),
    Traces(Entity<next_trace::NavigatorView>),
    /// one thread's trace, popped out of a navigator (⌥↩), and its thread
    Trace(Entity<next_trace::TraceView>, String),
    /// the panes extensions have open (Extensions): the fixture's, or the live board's as its stream brings them
    Panes(Entity<next_panes::PanesView>),
}

/// An empty panel's picker: what's typed in its field, and the row it's on.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Picker {
    pub query: String,
    pub at: usize,
}

pub struct Panels {
    pub tiles: Tiles,
    /// what each hosted tile holds, by its key (`Content::Host`): kept after it's closed, for Reopen
    pub held: HashMap<String, Panel>,
    /// the thread panel whose views are the window's
    pub active: Option<String>,
    /// each empty tile's picker, by tile id
    pub pickers: HashMap<TileId, Picker>,
    /// the reply box had the keys when the terminal beside the panels took them: Focus Left gives them back to it
    pub typing_before_terminal: bool,
    /// while a panel is dragged by its bar: the panel under the pointer and the side of it the pointer is nearest
    pub drop_at: Option<(TileId, Zone)>,
    /// while a divider is dragged: its split's path from the root and the first side's share, shown in a pill
    pub dragging: Option<(Vec<bool>, f32)>,
    next: u64,
}

impl Panels {
    /// one panel: the window's thread
    pub fn new() -> Panels {
        let mut tiles = Tiles::new();
        tiles.set_content(tiles.focused, Content::Host("panel:1".into()));
        let mut held = HashMap::new();
        held.insert("panel:1".to_string(), Panel::Thread(None));
        Panels { tiles, held, active: Some("panel:1".into()), pickers: HashMap::new(), typing_before_terminal: false, drop_at: None, dragging: None, next: 2 }
    }

    pub fn count(&self) -> usize {
        self.tiles.count()
    }

    pub fn key_of(&self, tile: TileId) -> Option<String> {
        self.tiles.tile(tile).and_then(|t| t.content.key())
    }

    pub fn focused_key(&self) -> Option<String> {
        self.key_of(self.tiles.focused)
    }

    pub fn focused_panel(&self) -> Option<&Panel> {
        self.focused_key().and_then(|k| self.held.get(&k))
    }

    /// whether the focused panel is waiting for what goes in it
    pub fn picking(&self) -> bool {
        matches!(self.tiles.tile(self.tiles.focused).map(|t| &t.content), Some(Content::Empty))
    }

    /// the tile showing the active thread
    pub fn active_tile(&self) -> Option<TileId> {
        let key = self.active.as_deref()?;
        self.tiles.showing(key)
    }

    /// The focused panel shows a screen with its own keys (a project's board, the workflows, the traces).
    pub fn focused_view(&self, cx: &gpui::App) -> Option<gpui::FocusHandle> {
        match self.focused_panel()? {
            Panel::Project(v) => Some(v.focus_handle(cx)),
            Panel::Workflows(v) => Some(v.focus_handle(cx)),
            Panel::Traces(v) => Some(v.focus_handle(cx)),
            Panel::Trace(v, _) => Some(v.focus_handle(cx)),
            Panel::Panes(v) => Some(v.focus_handle(cx)),
            Panel::Thread(_) => None,
        }
    }

    fn fresh_key(&mut self) -> String {
        self.next += 1;
        format!("panel:{}", self.next)
    }

    /// The rows the picker shows for what's typed: (its number, kind, title, why not).
    pub fn rows(query: &str) -> Vec<(usize, Kind, &'static str, Option<&'static str>)> {
        let q = query.to_lowercase();
        ROWS.iter()
            .enumerate()
            .filter(|(_, (_, t, _))| q.is_empty() || t.to_lowercase().contains(&q))
            .map(|(i, (k, t, why))| (i + 1, *k, *t, *why))
            .collect()
    }
}

impl Default for Panels {
    fn default() -> Self {
        Panels::new()
    }
}

/// The side with room: right of a wide panel, below a tall one (keys.toml's New Panel).
pub fn roomy_axis(w: f32, h: f32) -> Axis {
    if w >= h { Axis::H } else { Axis::V }
}

impl Root {
    // ---- the panels' actions

    /// keys.toml's panels.* (and the focus moves that go on past the panels to the list and the sidebar). Whether it
    /// did something.
    pub(super) fn run_panels(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        // the terminal beside the panels has the keys: Focus Left gives them to the panel they came from, its reply box
        // if that had them (the terminal is right of every panel, so Focus Right has nowhere to go)
        if id == "panels.focus_left" && super::Terminals::focused(window, cx) {
            let typed = self.panels.typing_before_terminal;
            self.enter_panel(typed, window, cx);
            return true;
        }
        let typing = self.reply.focus_handle(cx).is_focused(window);
        let in_panels = self.area == Area::Thread;
        let done = match id {
            "panels.new" => {
                let axis = self.room_for_new();
                self.split_panel(axis);
                true
            }
            "panels.split_right" => {
                self.split_panel(Axis::H);
                true
            }
            "panels.split_down" => {
                self.split_panel(Axis::V);
                true
            }
            "panels.close" => return self.close_panel(None, window, cx),
            "panels.reopen" => self.panels.tiles.reopen().is_some(),
            "panels.zoom" => {
                self.panels.tiles.toggle_zoom();
                true
            }
            "panels.even" => {
                self.panels.tiles.even();
                true
            }
            "panels.focus_next" | "panels.focus_previous" => {
                self.panels.tiles.step(if id == "panels.focus_next" { 1 } else { -1 });
                true
            }
            "panels.focus_left" => {
                if !in_panels {
                    // the list, then the sidebar
                    return match self.area {
                        Area::List => {
                            self.sidebar_shown = true;
                            self.area = Area::Sidebar;
                            window.focus(&self.focus);
                            true
                        }
                        _ => false,
                    };
                }
                if !self.panels.tiles.move_focus(Dir::Left) {
                    self.area = Area::List;
                    window.focus(&self.focus);
                    return true;
                }
                true
            }
            "panels.focus_right" => {
                if !in_panels {
                    return match self.area {
                        Area::Sidebar => {
                            self.area = Area::List;
                            true
                        }
                        _ => {
                            self.enter_panel(false, window, cx);
                            true
                        }
                    };
                }
                self.panels.tiles.move_focus(Dir::Right)
            }
            "panels.focus_up" => self.panels.tiles.move_focus(Dir::Up),
            "panels.focus_down" => self.panels.tiles.move_focus(Dir::Down),
            "panels.resize_left" => self.resize(Dir::Left),
            "panels.resize_right" => self.resize(Dir::Right),
            "panels.resize_up" => self.resize(Dir::Up),
            "panels.resize_down" => self.resize(Dir::Down),
            "panels.swap_left" => self.swap(Dir::Left),
            "panels.swap_right" => self.swap(Dir::Right),
            "panels.swap_up" => self.swap(Dir::Up),
            "panels.swap_down" => self.swap(Dir::Down),
            _ => return false,
        };
        if done {
            self.enter_panel(typing, window, cx);
        }
        done
    }

    /// The focused panel trades places with its neighbour; its picker (what's typed) goes with it, as the keys do.
    fn swap(&mut self, d: Dir) -> bool {
        let from = self.panels.tiles.focused;
        if !self.panels.tiles.swap(d) {
            return false;
        }
        let to = self.panels.tiles.focused;
        let (a, b) = (self.panels.pickers.remove(&from), self.panels.pickers.remove(&to));
        if let Some(a) = a {
            self.panels.pickers.insert(to, a);
        }
        if let Some(b) = b {
            self.panels.pickers.insert(from, b);
        }
        true
    }

    fn resize(&mut self, d: Dir) -> bool {
        self.panels.tiles.resize(d);
        true
    }

    /// New Panel's side: the focused panel's longer one, as drawn.
    fn room_for_new(&self) -> Axis {
        let whole = self.rects.borrow().get(&A_PANELS).copied();
        let unit = self.panels.tiles.rects().into_iter().find(|(i, _)| *i == self.panels.tiles.focused).map(|(_, r)| r);
        match (whole, unit) {
            (Some(b), Some(r)) => roomy_axis(f32::from(b.size.width) * r.w, f32::from(b.size.height) * r.h),
            _ => Axis::H,
        }
    }

    /// An empty panel beside the focused one, focused: it asks what goes here.
    pub fn split_panel(&mut self, axis: Axis) -> TileId {
        let id = self.panels.tiles.split(axis);
        self.panels.pickers.insert(id, Picker::default());
        self.area = Area::Thread;
        id
    }

    /// Closes a panel (the focused one by default). The last one isn't the panels' to close (⌘W closes the window).
    pub fn close_panel(&mut self, tile: Option<TileId>, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.panels.count() == 1 {
            return false;
        }
        let tile = tile.unwrap_or(self.panels.tiles.focused);
        let key = self.panels.key_of(tile);
        let typing = self.reply.focus_handle(cx).is_focused(window);
        // the active thread panel goes: another thread panel takes the window's views, if there is one
        if key.is_some() && key == self.panels.active {
            let other = self
                .panels
                .tiles
                .leaves()
                .iter()
                .filter(|t| t.id != tile)
                .filter_map(|t| t.content.key())
                .find(|k| matches!(self.panels.held.get(k), Some(Panel::Thread(_))));
            match other {
                Some(k) => self.activate(&k, cx),
                None => {
                    // parked: no panel shows the window's thread until one is made a thread panel again
                    self.panels.active = None;
                }
            }
        }
        self.panels.pickers.remove(&tile);
        self.panels.tiles.close(Some(tile));
        self.enter_panel(typing, window, cx);
        true
    }

    /// The keys go to the focused panel: a thread panel's reply box when they came from a reply box, else its posts; a
    /// screen's own keys to it; a picker's to the window's monitor (`picker_key`).
    pub fn enter_panel(&mut self, from_reply: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.area = Area::Thread;
        let Some(key) = self.panels.focused_key() else {
            window.focus(&self.focus);
            return;
        };
        if let Some(handle) = self.panels.focused_view(cx) {
            window.focus(&handle);
            return;
        }
        if matches!(self.panels.held.get(&key), Some(Panel::Thread(_))) {
            if matches!(self.panels.held.get(&key), Some(Panel::Thread(None))) && self.panels.active.is_none() {
                // the window's parked views were this panel's: it has them again
                self.panels.active = Some(key.clone());
            }
            self.activate(&key, cx);
            if from_reply {
                self.reply.update(cx, |r, cx| r.focus(cx));
                return;
            }
        }
        window.focus(&self.focus);
    }

    /// Makes a thread panel the active one: the window's posts and reply box go into the panel that had them, and this
    /// panel's become the window's; the list's selection follows its thread.
    pub(super) fn activate(&mut self, key: &str, cx: &mut Context<Self>) {
        if self.panels.active.as_deref() == Some(key) {
            return;
        }
        let Some(Panel::Thread(Some(slot))) = self.panels.held.remove(key) else {
            return;
        };
        let mine = Slot {
            thread: self.current_thread(),
            posts_view: self.posts_view.take(),
            posts_thread: self.posts_thread.take(),
            reply: self.reply.clone(),
            reply_thread: self.reply_thread.take(),
            post_ix: self.post_ix,
        };
        if let Some(old) = self.panels.active.take() {
            self.panels.held.insert(old, Panel::Thread(Some(mine)));
        }
        self.panels.held.insert(key.to_string(), Panel::Thread(None));
        self.panels.active = Some(key.to_string());
        self.posts_view = slot.posts_view;
        self.posts_thread = slot.posts_thread;
        self.reply = slot.reply;
        self.reply_thread = slot.reply_thread;
        match slot.thread {
            Some(t) => {
                match self.items.iter().position(|i| i.thread.as_deref() == Some(t.as_str())) {
                    Some(ix) => self.open_item(ix),
                    None => self.open_thread_by_id(&t),
                }
                self.post_ix = slot.post_ix.filter(|i| *i < self.posts.len());
            }
            None => {
                self.item_ix = None;
                self.posts.clear();
                self.post_ix = None;
                self.post_list.reset(0);
            }
        }
        cx.notify();
    }

    /// Fills the focused empty panel with a picker row's kind. False, with the status saying why, for one Next can't
    /// show yet.
    pub fn pick(&mut self, kind: Kind, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let tile = self.panels.tiles.focused;
        if !self.panels.picking() {
            return false;
        }
        if let Some((_, title, Some(why))) = ROWS.iter().find(|(k, _, _)| *k == kind) {
            self.status = format!("{title}: {why}");
            return false;
        }
        let key = self.panels.fresh_key();
        let board = self.board.clone();
        let wid = self.window_id;
        let panel = match kind {
            Kind::Thread => {
                let reply = next_reply::view(board, cx);
                Root::watch_reply(&reply, wid, window, cx);
                let vim = self.settings.vim;
                reply.update(cx, |r, cx| r.set_vim(vim, cx));
                Panel::Thread(Some(Slot { thread: None, posts_view: None, posts_thread: None, reply, reply_thread: None, post_ix: None }))
            }
            Kind::Project => {
                let v = next_projects::view(board, cx);
                next_ui::a11y::add_screen_for(cx, wid, &v);
                Panel::Project(v)
            }
            Kind::Workflows => {
                let v = next_workflows::view(board, cx);
                next_ui::a11y::add_screen_for(cx, wid, &v);
                Panel::Workflows(v)
            }
            Kind::Traces => {
                let v = next_trace::view(board, cx);
                next_ui::a11y::add_screen_for(cx, wid, &v);
                Root::watch_navigator(&v, window, cx);
                Panel::Traces(v)
            }
            Kind::Extensions => {
                let v = next_panes::view(board, cx);
                next_ui::a11y::add_screen_for(cx, wid, &v);
                Panel::Panes(v)
            }
            _ => return false,
        };
        self.panels.held.insert(key.clone(), panel);
        self.panels.tiles.set_content(tile, Content::Host(key.clone()));
        self.panels.pickers.remove(&tile);
        if kind == Kind::Thread && self.panels.active.is_none() {
            // the window's views were parked: this panel has them now, empty
            if let Some(Panel::Thread(Some(slot))) = self.panels.held.remove(&key) {
                self.panels.held.insert(key.clone(), Panel::Thread(None));
                self.panels.active = Some(key.clone());
                self.reply = slot.reply;
                self.reply_thread = None;
                self.posts_thread = None;
                self.item_ix = None;
                self.posts.clear();
            }
        }
        self.status.clear();
        self.enter_panel(false, window, cx);
        true
    }

    /// A key while an empty panel's picker has the keys: its number picks a row, ↑ ↓ (⌃P ⌃N) move, ↩ picks, typing finds,
    /// ⌫ takes a letter back, Esc clears what's typed and then closes the panel. None: not the picker's (a ⌘ key, a
    /// sequence of the window's).
    pub(super) fn picker_key(&mut self, stroke: &Stroke, ks: &gpui::Keystroke, window: &mut Window, cx: &mut Context<Self>) -> Option<bool> {
        let tile = self.panels.tiles.focused;
        let picker = self.panels.pickers.entry(tile).or_default().clone();
        let rows = Panels::rows(&picker.query);
        let plain = ks.modifiers.number_of_modifiers() == 0 || (ks.modifiers.shift && ks.modifiers.number_of_modifiers() == 1);
        let ctrl_only = ks.modifiers.control && ks.modifiers.number_of_modifiers() == 1;
        let set = |r: &mut Root, p: Picker| {
            r.panels.pickers.insert(tile, p);
        };
        let n = rows.len().max(1);
        match ks.key.as_str() {
            "down" if plain => set(self, Picker { at: (picker.at + 1) % n, ..picker }),
            "n" if ctrl_only => set(self, Picker { at: (picker.at + 1) % n, ..picker }),
            "up" if plain => set(self, Picker { at: (picker.at + n - 1) % n, ..picker }),
            "p" if ctrl_only => set(self, Picker { at: (picker.at + n - 1) % n, ..picker }),
            "enter" if plain => {
                if let Some((_, kind, _, _)) = rows.get(picker.at) {
                    self.pick(*kind, window, cx);
                }
            }
            "escape" if plain => {
                if picker.query.is_empty() {
                    self.close_panel(Some(tile), window, cx);
                } else {
                    set(self, Picker::default());
                }
            }
            "backspace" if plain => {
                let mut q = picker.query.clone();
                q.pop();
                set(self, Picker { query: q, at: 0 });
            }
            _ if plain => {
                let typed = ks.key_char.clone().unwrap_or_else(|| match ks.key.chars().count() {
                    1 if ks.modifiers.shift => ks.key.to_uppercase(),
                    1 => ks.key.clone(),
                    _ => String::new(),
                });
                if let Some(d) = typed.parse::<usize>().ok().filter(|d| (1..=9).contains(d)) {
                    if let Some((_, kind, _, _)) = rows.get(d - 1) {
                        self.pick(*kind, window, cx);
                    }
                } else if !typed.is_empty() && !typed.chars().any(char::is_control) {
                    set(self, Picker { query: format!("{}{typed}", picker.query), at: 0 });
                } else {
                    return None;
                }
            }
            _ => {
                let _ = stroke;
                return None;
            }
        }
        cx.notify();
        Some(true)
    }

    /// A thread picked in the list goes into the empty panel with the focus, as What goes here? says: that panel becomes
    /// a thread panel first, and opens it. The keys stay in the list.
    pub(super) fn open_item_here(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.panels.count() > 1 && self.panels.picking() {
            let area = self.area;
            self.pick(Kind::Thread, window, cx);
            self.area = area;
            window.focus(&self.focus);
        }
        self.open_item(ix);
    }

    // ---- drawing

    /// Where the panels' keys act while the window's handle holds them (the tree's focused node): the open thread's
    /// posts, in its panel's scope, or with several panels another focused panel's own node (an empty one's, a screen's).
    pub(super) fn panels_focus(&self) -> NodeId {
        let focused = self.panels.tiles.focused;
        let active = self.panels.active_tile();
        if self.panels.count() > 1 && active != Some(focused) {
            return NodeId(panel_node(focused, P_PANEL));
        }
        next_ui::a11y::scoped(active.map_or(0, |t| self.scope_of(t)), NodeId(next_posts::post::A_ROOT))
    }

    /// The panel with the one mark: the focused one, while the panels have the keys.
    pub fn marked_panel(&self) -> Option<TileId> {
        (self.area == Area::Thread && !self.shows_view()).then_some(self.panels.tiles.focused)
    }

    /// The column right of the list: the thread as always with one panel, else the tree. `thread` is the active thread
    /// panel's column (title, posts, reply box).
    pub(super) fn panels_element(&mut self, thread: AnyElement, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx).clone();
        if self.panels.dragging.is_some() && !cx.has_active_drag() {
            self.panels.dragging = None;
        }
        let alone = self.panels.count() == 1 && self.panels.active_tile().is_some();
        if alone {
            return div().relative().flex_1().min_w_0().h_full().flex().child(track(&self.rects, A_PANELS)).child(thread).into_any_element();
        }
        let mut thread = Some(thread);
        let tree = match self.panels.tiles.zoomed.and_then(|z| self.panels.tiles.tile(z).cloned()) {
            Some(t) => self.leaf(&t, &mut thread, cx),
            None => {
                let root = self.panels.tiles.root.clone();
                self.node(&root, &mut vec![], &mut 0, &mut thread, cx)
            }
        };
        div().relative().flex_1().min_w_0().h_full().flex().p(rems(0.25)).bg(p.top).child(track(&self.rects, A_PANELS)).child(tree).into_any_element()
    }

    /// A split's two sides and the divider between them (Swift's PanelDivider): drag it to share the room differently, the
    /// share in a pill while it moves; a double-click evens every panel out. `path` is the split's place from the root
    /// (false: a first side), `ix` counts the splits drawn, for the dividers' nodes.
    fn node(&mut self, n: &TreeNode, path: &mut Vec<bool>, ix: &mut u64, thread: &mut Option<AnyElement>, cx: &mut Context<Self>) -> AnyElement {
        match n {
            TreeNode::Leaf(t) => self.leaf(t, thread, cx),
            TreeNode::Split { axis, ratio, a, b } => {
                let (axis, ratio, me, here) = (*axis, *ratio, *ix, path.clone());
                *ix += 1;
                path.push(false);
                let a = self.node(a, path, ix, thread, cx);
                path.pop();
                path.push(true);
                let b = self.node(b, path, ix, thread, cx);
                path.pop();
                let p = palette(cx).clone();
                let dragged = self.panels.dragging.as_ref().filter(|(at, _)| *at == here).map(|(_, r)| *r);
                let first = div().flex_none().flex().child(a);
                let first = match axis {
                    Axis::H => first.w(relative(ratio)).h_full(),
                    Axis::V => first.h(relative(ratio)).w_full(),
                };
                let second = div().flex_1().flex().min_w_0().min_h_0().child(b);
                let line = div().absolute().when(dragged.is_some(), |d| d.bg(p.accent));
                let line = match axis {
                    Axis::H => line.top_0().bottom_0().left(relative(0.5)).ml(gpui::px(-1.)).w(gpui::px(2.)),
                    Axis::V => line.left_0().right_0().top(relative(0.5)).mt(gpui::px(-1.)).h(gpui::px(2.)),
                };
                let divider = div().id(("panel-divider", me as usize)).relative().flex_none().child(track(&self.rects, A_DIVIDER0 + me)).child(line);
                let divider = match axis {
                    Axis::H => divider.w(rems(DIVIDER_REMS)).h_full().cursor_col_resize(),
                    Axis::V => divider.h(rems(DIVIDER_REMS)).w_full().cursor_row_resize(),
                }
                .hover(|d| d.bg(p.surface))
                .on_drag(PanelDivider(here.clone()), |_, _, _, cx| cx.new(|_| super::NoPreview))
                .on_click(cx.listener(|r, e: &gpui::ClickEvent, _, cx| {
                    if e.click_count() == 2 {
                        r.panels.tiles.even();
                        cx.notify();
                    }
                }));
                let whole = match axis {
                    Axis::H => div().size_full().flex().flex_row(),
                    Axis::V => div().size_full().flex().flex_col(),
                };
                whole
                    .relative()
                    .child(first)
                    .child(divider)
                    .child(second)
                    .on_drag_move(cx.listener(move |r, e: &gpui::DragMoveEvent<PanelDivider>, _, cx| {
                        if e.dragged_item().downcast_ref::<PanelDivider>().is_none_or(|d| d.0 != here) {
                            return;
                        }
                        let (b, at) = (e.bounds, e.event.position);
                        let share = match axis {
                            Axis::H => f32::from(at.x - b.origin.x) / f32::from(b.size.width).max(1.),
                            Axis::V => f32::from(at.y - b.origin.y) / f32::from(b.size.height).max(1.),
                        };
                        r.drag_divider(&here, share, cx);
                    }))
                    .when_some(dragged, |d, share| {
                        let a = (share * 100.).round() as i32;
                        let pill = div()
                            .absolute()
                            .px_2()
                            .py(rems(0.1))
                            .rounded_full()
                            .bg(p.surface)
                            .border_1()
                            .border_color(p.edge)
                            .text_xs()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .whitespace_nowrap()
                            .child(format!("{a} : {}", 100 - a));
                        d.child(match axis {
                            Axis::H => pill.left(relative(share)).ml(rems(-1.8)).top(relative(0.5)),
                            Axis::V => pill.top(relative(share)).mt(rems(-0.7)).left(relative(0.5)).ml(rems(-1.8)),
                        })
                    })
                    .into_any_element()
            }
        }
    }

    /// A divider dragged to `share` of its split (kept to the tiles' minimum): the panels follow at once, and the layout is
    /// kept once the drag is over (`keep_panels`).
    pub(super) fn drag_divider(&mut self, path: &[bool], share: f32, cx: &mut Context<Self>) {
        self.panels.tiles.set_ratio(path, share);
        let now = self.panels.tiles.ratio(path).unwrap_or(share);
        if self.panels.dragging.as_ref().is_none_or(|(p, r)| p != path || *r != now) {
            self.panels.dragging = Some((path.to_vec(), now));
            cx.notify();
        }
    }

    fn leaf(&mut self, t: &Tile, thread: &mut Option<AnyElement>, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx).clone();
        let id = t.id;
        let marked = self.marked_panel() == Some(id);
        let key = t.content.key();
        let (title, body): (String, AnyElement) = match key.as_ref().and_then(|k| self.panels.held.get(k)) {
            None => ("What goes here?".into(), self.picker_element(id, cx)),
            Some(Panel::Thread(None)) => ("Thread".into(), thread.take().unwrap_or_else(|| div().into_any_element())),
            Some(Panel::Thread(Some(slot))) => {
                let title = slot
                    .thread
                    .as_ref()
                    .and_then(|t| self.thread_title(t))
                    .unwrap_or_else(|| "Pick a thread in the list".into());
                let col = div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .min_w_0()
                    .child(div().px_3().py_2().border_b_1().border_color(p.edge).font_weight(gpui::FontWeight::SEMIBOLD).child(title.clone()))
                    .child(div().relative().flex_1().w_full().min_h_0().children(slot.posts_view.clone()))
                    .child(div().relative().border_t_1().border_color(p.edge).child(slot.reply.clone()));
                (title, col.into_any_element())
            }
            Some(Panel::Project(v)) => ("Project".into(), v.clone().into_any_element()),
            Some(Panel::Workflows(v)) => ("Workflows".into(), v.clone().into_any_element()),
            Some(Panel::Traces(v)) => ("Traces".into(), v.clone().into_any_element()),
            Some(Panel::Trace(v, thread)) => (self.trace_title(thread), v.clone().into_any_element()),
            Some(Panel::Panes(v)) => ("Extensions".into(), v.clone().into_any_element()),
        };
        let bar = div()
            .id(("panel-bar", id as usize))
            .on_drag(PanelDrag(id), {
                let title = title.clone();
                move |_, _, _, cx| cx.new(|_| PanelDragView(title.clone()))
            })
            .flex()
            .items_center()
            .gap_1()
            .px_2()
            .h(rems(1.6))
            .border_b_1()
            .border_color(p.edge)
            .text_xs()
            .text_color(p.dim)
            .child(div().flex_1().overflow_hidden().whitespace_nowrap().child(title))
            .child(
                div()
                    .id(("panel-close", id as usize))
                    .relative()
                    .px_1()
                    .rounded_md()
                    .cursor_pointer()
                    .hover(|d| d.bg(p.surface))
                    .child(track(&self.rects, panel_node(id, P_CLOSE)))
                    .child("✕")
                    .on_click(cx.listener(move |r, _, window, cx| {
                        r.close_panel(Some(id), window, cx);
                        cx.notify();
                    })),
            );
        div()
            .id(("panel", id as usize))
            .relative()
            .size_full()
            .min_w_0()
            .flex()
            .flex_col()
            .overflow_hidden()
            .rounded_md()
            .border_1()
            .border_color(if marked { p.accent } else { p.edge })
            .bg(p.top)
            .child(track(&self.rects, panel_node(id, P_PANEL)))
            .child(bar)
            .child(div().relative().flex_1().min_h_0().flex().child(body))
            // a panel dragged by its bar lands beside this one, on the side the pointer is nearest
            .on_drag_move(cx.listener(move |r, e: &gpui::DragMoveEvent<PanelDrag>, _, cx| {
                let (b, at) = (e.bounds, e.event.position);
                if !b.contains(&at) {
                    if r.panels.drop_at.is_some_and(|(t, _)| t == id) {
                        r.panels.drop_at = None;
                    }
                    return;
                }
                let x = f32::from(at.x - b.origin.x) / f32::from(b.size.width).max(1.);
                let y = f32::from(at.y - b.origin.y) / f32::from(b.size.height).max(1.);
                let zone = [(x, Zone::Left), (1. - x, Zone::Right), (y, Zone::Top), (1. - y, Zone::Bottom)]
                    .into_iter()
                    .min_by(|a, b| a.0.total_cmp(&b.0))
                    .map(|(_, z)| z)
                    .unwrap_or(Zone::Right);
                if r.panels.drop_at != Some((id, zone)) {
                    r.panels.drop_at = Some((id, zone));
                    cx.notify();
                }
            }))
            .on_drop(cx.listener(move |r, d: &PanelDrag, window, cx| {
                let at = r.panels.drop_at.take();
                if let Some((target, zone)) = at.filter(|(t, _)| *t == id)
                    && r.panels.tiles.move_onto(d.0, target, zone)
                {
                    r.enter_panel(false, window, cx);
                }
                cx.notify();
            }))
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(move |r, _, window, cx| {
                    if r.panels.tiles.focused != id || r.area != Area::Thread {
                        r.panels.tiles.focus(id);
                        r.enter_panel(false, window, cx);
                        cx.notify();
                    }
                }),
            )
            .into_any_element()
    }

    /// Esc while a panel is dragged: the drag ends where it began.
    pub(super) fn cancel_panel_drag(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.panels.drop_at = None;
        cx.stop_active_drag(window)
    }

    fn picker_element(&self, tile: TileId, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx).clone();
        let picker = self.panels.pickers.get(&tile).cloned().unwrap_or_default();
        let has_keys = self.marked_panel() == Some(tile);
        let mut list = div().flex().flex_col().gap(rems(0.1)).w(rems(18.));
        for (pos, (n, kind, title, why)) in Panels::rows(&picker.query).into_iter().enumerate() {
            let on = pos == picker.at;
            list = list.child(
                div()
                    .id(("pick", tile as usize * 100 + pos))
                    .relative()
                    .flex()
                    .gap_2()
                    .px_2()
                    .py(rems(0.2))
                    .rounded_md()
                    .cursor_pointer()
                    .when(on, |d| d.bg(p.surface))
                    .when(why.is_some(), |d| d.text_color(p.dim))
                    .child(track(&self.rects, panel_node(tile, P_ROW0 + pos.min(29) as u64)))
                    .child(div().w(rems(1.2)).text_color(p.dim).child(if n <= 9 { format!("{n}") } else { String::new() }))
                    .child(div().flex_1().child(title))
                    .children(why.map(|w| div().text_xs().text_color(p.dim).child(w)))
                    .on_click(cx.listener(move |r, _, window, cx| {
                        r.panels.tiles.focus(tile);
                        r.pick(kind, window, cx);
                        cx.notify();
                    })),
            );
        }
        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_2()
            .child(div().font_weight(gpui::FontWeight::SEMIBOLD).child("What goes here?"))
            .child(
                div()
                    .relative()
                    .w(rems(18.))
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .border_1()
                    .border_color(if has_keys { p.accent } else { p.edge })
                    .child(track(&self.rects, panel_node(tile, P_FIELD)))
                    .child(if picker.query.is_empty() {
                        div().text_color(p.dim).child("Find what goes here")
                    } else {
                        div().child(picker.query.clone())
                    }),
            )
            .child(list)
            .child(div().text_xs().text_color(p.dim).child("Or pick a thread in the list: it opens in the panel with the focus."))
            .into_any_element()
    }

    /// The screens the panels show, for the window's accessibility tree: one of each kind (two of a kind would have the
    /// same node ids), but every thread panel's posts and reply box, each in its panel's scope (`scope_thread_panels`).
    /// The active thread's own are the window's and counted there.
    pub(super) fn panel_screens(&self) -> Vec<gpui::EntityId> {
        if self.panels.count() == 1 || self.shows_view() {
            return vec![];
        }
        let shown: Vec<TileId> = match self.panels.tiles.zoomed {
            Some(z) => vec![z],
            None => self.panels.tiles.leaves().iter().map(|t| t.id).collect(),
        };
        let mut kinds = vec![];
        let mut out = vec![];
        for t in shown {
            let Some(panel) = self.panels.key_of(t).and_then(|k| self.panels.held.get(&k)) else { continue };
            let (kind, id) = match panel {
                Panel::Project(v) => (1, v.entity_id()),
                Panel::Workflows(v) => (2, v.entity_id()),
                Panel::Traces(v) => (3, v.entity_id()),
                Panel::Trace(v, _) => (4, v.entity_id()),
                Panel::Panes(v) => (5, v.entity_id()),
                Panel::Thread(Some(slot)) => {
                    out.extend(slot.posts_view.as_ref().map(|v| v.entity_id()));
                    out.push(slot.reply.entity_id());
                    continue;
                }
                Panel::Thread(None) => continue,
            };
            if !kinds.contains(&kind) {
                kinds.push(kind);
                out.push(id);
            }
        }
        out
    }

    /// A thread panel's scope in the window's tree: with several panels, each thread panel's posts and reply box are at
    /// their own ids plus `k * a11y::SCOPE`, k from its tile, so two threads' posts are in the tree at once and a click
    /// on one reaches its own panel's view. With one panel: 0, the window's ids as always.
    pub fn scope_of(&self, tile: TileId) -> u64 {
        if self.panels.count() > 1 && !self.shows_view() { tile % 1000 + 1 } else { 0 }
    }

    /// Gives every thread panel's posts and reply box its panel's scope (`scope_of`), each render, as the window says
    /// which screens it shows.
    pub(super) fn scope_thread_panels(&self, cx: &gpui::App) {
        let active = self.panels.active_tile().map_or(0, |t| self.scope_of(t));
        for e in self.posts_view.iter().map(|v| v.entity_id()).chain([self.reply.entity_id()]) {
            next_ui::a11y::set_scope(cx, self.window_id, e, active);
        }
        for t in self.panels.tiles.leaves() {
            let Some(Panel::Thread(Some(slot))) = self.panels.key_of(t.id).and_then(|k| self.panels.held.get(&k)) else { continue };
            for e in slot.posts_view.iter().map(|v| v.entity_id()).chain([slot.reply.entity_id()]) {
                next_ui::a11y::set_scope(cx, self.window_id, e, self.scope_of(t.id));
            }
        }
    }

    /// The panels' nodes: each panel a group named for what it shows, a picker's field and rows. Its focused node, while
    /// a picker has the keys.
    pub(super) fn panel_nodes(&self, nodes: &mut Vec<(NodeId, Node)>) -> (Option<NodeId>, Option<NodeId>) {
        if self.panels.count() == 1 && self.panels.active_tile().is_some() {
            return (None, None);
        }
        let rects = self.rects.borrow();
        let mut kids = vec![];
        let mut focus = None;
        for t in self.panels.tiles.leaves() {
            let id = t.id;
            let Some(b) = rects.get(&panel_node(id, P_PANEL)) else { continue };
            let key = t.content.key();
            let title = match key.as_ref().and_then(|k| self.panels.held.get(k)) {
                None => "What goes here?".to_string(),
                Some(Panel::Thread(None)) => format!("Thread: {}", self.current_thread().and_then(|t| self.thread_title(&t)).unwrap_or_default()),
                Some(Panel::Thread(Some(s))) => format!("Thread: {}", s.thread.as_ref().and_then(|t| self.thread_title(t)).unwrap_or_default()),
                Some(Panel::Project(_)) => "Project".into(),
                Some(Panel::Workflows(_)) => "Workflows".into(),
                Some(Panel::Traces(_)) => "Traces".into(),
                Some(Panel::Trace(_, thread)) => self.trace_title(thread),
                Some(Panel::Panes(_)) => "Extensions".into(),
            };
            let mut n = Node::new(Role::Group);
            n.set_label(format!("Panel: {title}"));
            n.set_bounds(next_ui::arect(*b));
            n.set_selected(self.marked_panel() == Some(id));
            let mut inner = vec![];
            if let Some(c) = rects.get(&panel_node(id, P_CLOSE)) {
                let mut x = Node::new(Role::Button);
                x.set_label(format!("Close the panel: {title}"));
                x.add_action(A11yAction::Click);
                x.set_bounds(next_ui::arect(*c));
                nodes.push((NodeId(panel_node(id, P_CLOSE)), x));
                inner.push(NodeId(panel_node(id, P_CLOSE)));
            }
            if key.is_none() {
                let picker = self.panels.pickers.get(&id).cloned().unwrap_or_default();
                if let Some(f) = rects.get(&panel_node(id, P_FIELD)) {
                    let mut s = Node::new(Role::SearchInput);
                    s.set_label("Find what goes here");
                    s.set_value(picker.query.clone());
                    s.set_bounds(next_ui::arect(*f));
                    nodes.push((NodeId(panel_node(id, P_FIELD)), s));
                    inner.push(NodeId(panel_node(id, P_FIELD)));
                    if self.marked_panel() == Some(id) {
                        focus = Some(NodeId(panel_node(id, P_FIELD)));
                    }
                }
                for (pos, (num, _, title, why)) in Panels::rows(&picker.query).into_iter().enumerate().take(30) {
                    let rid = panel_node(id, P_ROW0 + pos as u64);
                    let Some(r) = rects.get(&rid) else { continue };
                    let mut row = Node::new(Role::ListItem);
                    row.set_label(match why {
                        Some(w) => format!("{num} {title}: {w}"),
                        None => format!("{num} {title}"),
                    });
                    row.set_selected(pos == picker.at);
                    row.add_action(A11yAction::Click);
                    row.set_bounds(next_ui::arect(*r));
                    nodes.push((NodeId(rid), row));
                    inner.push(NodeId(rid));
                }
            }
            n.set_children(inner);
            nodes.push((NodeId(panel_node(id, P_PANEL)), n));
            kids.push(NodeId(panel_node(id, P_PANEL)));
        }
        let mut all = Node::new(Role::Group);
        all.set_label(format!("Panels: {}", self.panels.count()));
        if let Some(b) = rects.get(&A_PANELS) {
            all.set_bounds(next_ui::arect(*b));
        }
        all.set_children(kids);
        nodes.push((NodeId(A_PANELS), all));
        (Some(NodeId(A_PANELS)), focus)
    }

    /// A thread's title, wherever it is.
    /// a popped-out trace's panel: "Trace: " and its thread's title
    fn trace_title(&self, thread: &str) -> String {
        format!("Trace: {}", self.thread_title(thread).unwrap_or_else(|| thread.trim_start_matches("thr_").to_string()))
    }

    /// Keeps an eye on a trace navigator: ⌥↩ (or its button) pops its trace out into a panel here.
    pub(super) fn watch_navigator(v: &Entity<next_trace::NavigatorView>, window: &mut Window, cx: &mut Context<Self>) {
        cx.subscribe_in(v, window, |r: &mut Root, _, e: &next_trace::NavigatorEvent, window, cx| {
            let next_trace::NavigatorEvent::PopOut(thread) = e;
            r.pop_out_trace(thread.clone(), window, cx);
        })
        .detach();
    }

    /// A thread's trace in a panel of its own beside the focused one, on its roomier side, with the keys (Swift's popOut
    /// into PanelsView's openPanel). From the Traces screen the window first goes back to its panels, where it was.
    pub fn pop_out_trace(&mut self, thread: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.shows_view() {
            let back = self.panels_place.clone().unwrap_or(super::sidebar::Place::Inbox);
            let was = self.last_thread.clone();
            self.open_place(back);
            if let Some(ix) = was.and_then(|t| self.items.iter().position(|i| i.thread.as_deref() == Some(t.as_str()))) {
                self.open_item(ix);
            }
        }
        let axis = self.room_for_new();
        let tile = self.panels.tiles.split(axis);
        let key = self.panels.fresh_key();
        let v = next_trace::trace_view(self.board.clone(), &thread, cx);
        next_ui::a11y::add_screen_for(cx, self.window_id, &v);
        // Esc with nothing of its own to close: the keys go back to the window
        cx.subscribe_in(&v, window, |r: &mut Root, _, e: &next_trace::trace::TraceEvent, window, cx| match e {
            next_trace::trace::TraceEvent::Leave => {
                r.area = Area::Thread;
                window.focus(&r.focus);
                cx.notify();
            }
        })
        .detach();
        self.panels.held.insert(key.clone(), Panel::Trace(v, thread));
        self.panels.tiles.set_content(tile, Content::Host(key));
        self.panels.pickers.remove(&tile);
        self.status.clear();
        self.enter_panel(false, window, cx);
        cx.notify();
    }

    pub(super) fn thread_title(&self, id: &str) -> Option<String> {
        let b = self.board.borrow();
        b.channels().iter().flat_map(|c| b.threads(&c.id)).find(|t| t.id == id).map(|t| t.title.clone())
    }

    /// A click from the accessibility tree on a panel's ✕ or a picker's row: done on the next draw, which has the window
    /// (the keys move with it).
    pub(super) fn panel_click(&mut self, node: u64) -> bool {
        if (super::A_THREAD_ROW..super::A_REPLY).contains(&node) {
            // a thread row, while an empty panel has the focus: it goes there
            self.area = Area::List;
            self.deferred = Some(node);
            return true;
        }
        if !(A_PANEL0..A_PANELS_END).contains(&node) || self.panels.tiles.leaves().iter().all(|t| t.id % 200 != (node - A_PANEL0) / 40) {
            return false;
        }
        self.deferred = Some(node);
        true
    }

    /// The click `panel_click` kept.
    pub(super) fn panel_act(&mut self, node: u64, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if (super::A_THREAD_ROW..super::A_REPLY).contains(&node) {
            self.open_item_here((node - super::A_THREAD_ROW) as usize, window, cx);
            return true;
        }
        if !(A_PANEL0..A_PANELS_END).contains(&node) {
            return false;
        }
        let rel = node - A_PANEL0;
        let (place, part) = (rel / 40, rel % 40);
        let Some(tile) = self.panels.tiles.leaves().iter().map(|t| t.id).find(|t| t % 200 == place) else { return false };
        match part {
            P_CLOSE => self.close_panel(Some(tile), window, cx),
            p if p >= P_ROW0 => {
                let query = self.panels.pickers.get(&tile).map(|p| p.query.clone()).unwrap_or_default();
                let Some((_, kind, _, _)) = Panels::rows(&query).into_iter().nth((p - P_ROW0) as usize) else { return false };
                self.panels.tiles.focus(tile);
                self.pick(kind, window, cx)
            }
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sidebar::{self, Place};
    use gpui::{Keystroke, TestAppContext, VisualTestContext};
    use next_theme::settings::Settings;

    fn open(cx: &mut TestAppContext) -> (Entity<Root>, &mut VisualTestContext) {
        open_on(cx, next_board::fixture())
    }

    fn open_on(cx: &mut TestAppContext, board: next_board::SharedBoard) -> (Entity<Root>, &mut VisualTestContext) {
        cx.update(|cx| {
            next_theme::install(cx, "day");
            next_ui::text_input::bind_keys(cx);
        });
        let (root, cx) = cx.add_window_view(|window, cx| {
            next_ui::a11y::attach_untethered(window, cx, "Pointman Next");
            Root::new(board, Settings::default(), window, cx)
        });
        cx.update(|_, cx| next_ui::a11y::add_screen(cx, &root));
        root.update(cx, |r, _| {
            let channel = sidebar::channel_order(&r.rows).into_iter().find(|c| r.board.borrow().threads(c).len() >= 3).expect("a channel");
            r.open_place(Place::Channel(channel));
            r.area = Area::Thread;
        });
        draw(cx);
        (root, cx)
    }

    fn draw(cx: &mut VisualTestContext) {
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear());
        cx.run_until_parked();
    }

    fn act(root: &Entity<Root>, cx: &mut VisualTestContext, id: &str) {
        cx.update(|window, cx| root.update(cx, |r, cx| r.run(id, window, cx)));
        draw(cx);
    }

    fn thread(root: &Entity<Root>, cx: &mut VisualTestContext) -> Option<String> {
        root.read_with(cx, |r, _| r.current_thread())
    }

    /// The dividers between panels (Swift's PanelDivider): dragged, the split shares the room as the pointer says, kept to
    /// the tiles' minimum, its share in a pill while it moves and gone after; the split inside moves on its own; a
    /// double-click evens every panel out.
    #[gpui::test]
    fn a_divider_drags_its_split_and_a_double_click_evens_them_out(cx: &mut TestAppContext) {
        use gpui::{Modifiers, MouseButton, point};
        let (root, cx) = open(cx);
        cx.simulate_resize(gpui::size(gpui::px(1600.), gpui::px(900.)));
        act(&root, cx, "panels.split_right");
        root.update(cx, |r, _| r.panels.pickers.clear());
        act(&root, cx, "panels.split_down");
        // panel 1 | (2 over 3): the root's divider is the first drawn, the one inside the second
        let rect = |cx: &mut VisualTestContext, id: u64| root.read_with(cx, |r, _| r.rects.borrow().get(&id).copied()).unwrap_or_else(|| panic!("{id} drawn"));
        let ratio = |cx: &mut VisualTestContext, path: &[bool]| root.read_with(cx, |r, _| r.panels.tiles.ratio(path)).expect("a split there");
        let (outer, inner) = (rect(cx, A_DIVIDER0), rect(cx, A_DIVIDER0 + 1));
        assert!(outer.size.height > outer.size.width && inner.size.width > inner.size.height, "a column divider, then a row one");
        let whole = rect(cx, A_PANELS);
        let none = Modifiers::default();
        let press = |cx: &mut VisualTestContext, at: gpui::Point<gpui::Pixels>| {
            cx.simulate_mouse_down(at, MouseButton::Left, none);
            cx.simulate_mouse_move(point(at.x + gpui::px(6.), at.y + gpui::px(6.)), Some(MouseButton::Left), none);
        };
        let to = |cx: &mut VisualTestContext, at: gpui::Point<gpui::Pixels>| {
            cx.simulate_mouse_move(at, Some(MouseButton::Left), none);
            draw(cx);
        };
        // the root's divider to 70% of the panels' width: the pill says so while it's held
        let d = outer.center();
        press(cx, d);
        let x = |f: f32| whole.origin.x + whole.size.width * f;
        to(cx, point(x(0.7), d.y));
        let held = root.read_with(cx, |r, _| r.panels.dragging.clone());
        let (path, share) = held.expect("a divider held");
        assert!(path.is_empty() && (share - 0.7).abs() < 0.02, "the root's split at {share}");
        assert!((ratio(cx, &[]) - share).abs() < 1e-6);
        let w1 = rect(cx, panel_node(1, P_PANEL)).size.width;
        assert!((f32::from(w1) / f32::from(whole.size.width) - 0.7).abs() < 0.02, "the first panel follows: {w1:?} of {:?}", whole.size.width);
        // past the edge: kept to the minimum
        to(cx, point(whole.origin.x + gpui::px(2.), d.y));
        assert!((ratio(cx, &[]) - 0.15).abs() < 1e-6, "kept to 15%: {}", ratio(cx, &[]));
        to(cx, point(x(0.6), d.y));
        cx.simulate_mouse_up(point(x(0.6), d.y), MouseButton::Left, none);
        draw(cx);
        assert!((ratio(cx, &[]) - 0.6).abs() < 0.02, "left at 60%: {}", ratio(cx, &[]));
        assert!(root.read_with(cx, |r, _| r.panels.dragging.is_none()), "the pill goes with the drag");
        assert!((ratio(cx, &[true]) - 0.5).abs() < 1e-6, "the split inside didn't move");

        // the divider inside: its own split, by the second side's height
        let (inner, right) = (rect(cx, A_DIVIDER0 + 1), rect(cx, panel_node(2, P_PANEL)).union(&rect(cx, panel_node(3, P_PANEL))));
        press(cx, inner.center());
        to(cx, point(inner.center().x, right.origin.y + right.size.height * 0.25));
        cx.simulate_mouse_up(point(inner.center().x, right.origin.y + right.size.height * 0.25), MouseButton::Left, none);
        draw(cx);
        assert!((ratio(cx, &[true]) - 0.25).abs() < 0.03, "the inner split at {}", ratio(cx, &[true]));
        assert!((ratio(cx, &[]) - 0.6).abs() < 0.02, "the root's stayed");

        // a double-click on a divider: every panel an even share (1 | 2 over 3: a third, then half each)
        let c = rect(cx, A_DIVIDER0).center();
        cx.simulate_click(c, none);
        cx.simulate_event(gpui::MouseDownEvent { button: MouseButton::Left, position: c, modifiers: none, click_count: 2, first_mouse: false });
        cx.simulate_event(gpui::MouseUpEvent { button: MouseButton::Left, position: c, modifiers: none, click_count: 2 });
        draw(cx);
        assert!((ratio(cx, &[]) - 1. / 3.).abs() < 1e-6 && (ratio(cx, &[true]) - 0.5).abs() < 1e-6, "even: {} {}", ratio(cx, &[]), ratio(cx, &[true]));
    }

    #[gpui::test]
    fn a_trace_popped_out_of_a_navigator_gets_a_panel_of_its_own_with_the_keys(cx: &mut TestAppContext) {
        let (root, cx) = open(cx);
        let (place, was) = root.read_with(cx, |r, _| (r.place.clone(), r.current_thread()));
        let focused_trace = |root: &Entity<Root>, cx: &mut VisualTestContext| -> Option<(String, bool)> {
            cx.update(|window, cx| {
                let r = root.read(cx);
                match r.panels.focused_panel() {
                    Some(Panel::Trace(v, t)) => {
                        assert_eq!(v.read(cx).thread(), Some(t.as_str()));
                        Some((t.clone(), v.focus_handle(cx).is_focused(window)))
                    }
                    _ => None,
                }
            })
        };
        // from the Traces screen: back to the panels it showed, the trace beside the thread
        root.update(cx, |r, _| r.open_place(Place::Traces));
        draw(cx);
        let nav = root.read_with(cx, |r, _| r.traces.clone()).expect("the navigator is made");
        nav.update(cx, |n, cx| n.open("thr_28818", true, cx));
        draw(cx);
        nav.update(cx, |n, cx| n.pop_out(n.opened().map(str::to_string), cx));
        draw(cx);
        root.read_with(cx, |r, _| {
            assert_eq!(r.place, place, "back where it was");
            assert_eq!(r.current_thread(), was, "on the thread it had open");
            assert_eq!(r.panels.count(), 2);
        });
        assert_eq!(focused_trace(&root, cx), Some(("thr_28818".into(), true)), "the trace's panel, with the keys");
        nav.read_with(cx, |n, _| assert!(n.opened().is_none(), "gone from the navigator's right"));
        let title = root.read_with(cx, |r, _| r.trace_title("thr_28818"));
        assert!(title.starts_with("Trace: ") && title.len() > "Trace: ".len(), "{title}");
        // from a Traces panel: the trace goes beside it
        cx.update(|window, cx| {
            root.update(cx, |r, cx| {
                r.split_panel(Axis::H);
                assert!(r.pick(Kind::Traces, window, cx));
            })
        });
        draw(cx);
        let nav2 = root.read_with(cx, |r, _| match r.panels.focused_panel() {
            Some(Panel::Traces(v)) => v.clone(),
            _ => panic!("a Traces panel"),
        });
        nav2.update(cx, |n, cx| n.pop_out(Some("thr_38611".into()), cx));
        draw(cx);
        assert_eq!(root.read_with(cx, |r, _| r.panels.count()), 4);
        assert_eq!(focused_trace(&root, cx), Some(("thr_38611".into(), true)));
        // Esc in it with nothing to close: the keys go back to the window
        cx.simulate_keystrokes("escape");
        draw(cx);
        cx.update(|window, cx| assert!(root.read(cx).focus.is_focused(window), "the window has the keys"));
    }

    #[gpui::test]
    fn a_thread_clicked_in_the_list_fills_the_empty_panel_with_the_focus(cx: &mut TestAppContext) {
        let (root, cx) = open(cx);
        let first = thread(&root, cx);
        act(&root, cx, "panels.split_right");
        let blank = root.read_with(cx, |r, _| r.panels.tiles.focused);
        assert!(root.read_with(cx, |r, _| r.panels.picking()));
        let row = root.read_with(cx, |r, _| r.rects.borrow().get(&(crate::root::A_THREAD_ROW + 2)).copied()).expect("the third row");
        cx.simulate_click(row.center(), gpui::Modifiers::none());
        draw(cx);
        root.read_with(cx, |r, _| {
            assert!(matches!(r.panels.key_of(blank).and_then(|k| r.panels.held.get(&k)), Some(Panel::Thread(None))), "a thread panel, the active one");
            assert_eq!(r.item_ix, Some(2), "with the thread clicked");
            assert_eq!(r.area, Area::List, "the keys stay in the list");
        });
        // the first panel kept its thread
        let left = root.read_with(cx, |r, _| r.panels.tiles.leaves()[0].content.key()).expect("the first panel");
        root.read_with(cx, |r, _| match r.panels.held.get(&left) {
            Some(Panel::Thread(Some(slot))) => assert_eq!(slot.thread, first),
            _ => panic!("the first panel is a thread panel with its own views"),
        });
    }

    #[gpui::test]
    fn closing_the_active_thread_panel_gives_the_window_another_and_reopen_brings_it_back(cx: &mut TestAppContext) {
        let (root, cx) = open(cx);
        let first = thread(&root, cx);
        act(&root, cx, "panels.split_right");
        let key = |k: &str| Keystroke::parse(k).unwrap();
        cx.update(|window, cx| root.update(cx, |r, cx| r.on_key(&key("1"), window, cx)));
        draw(cx);
        root.update(cx, |r, _| r.open_item(1));
        draw(cx);
        let second = thread(&root, cx);
        assert_ne!(first, second);
        act(&root, cx, "panels.close");
        assert_eq!(root.read_with(cx, |r, _| r.panels.count()), 1);
        assert_eq!(thread(&root, cx), first, "the other thread panel has the window's views: its thread is open");
        act(&root, cx, "panels.reopen");
        assert_eq!(root.read_with(cx, |r, _| r.panels.count()), 2, "Reopen brings the closed panel back");
        act(&root, cx, "panels.focus_right");
        assert_eq!(thread(&root, cx), second, "with its thread");
    }

    #[gpui::test]
    fn the_extensions_row_hosts_the_panes_and_their_controls_work_by_keys_and_clicks(cx: &mut TestAppContext) {
        use next_board::PaneInput;
        use next_ui::accesskit::{ActionRequest, TreeId};
        let fx = std::rc::Rc::new(std::cell::RefCell::new(next_board::FixtureBoard::new()));
        let (root, cx) = open_on(cx, fx.clone());
        let window = root.read_with(cx, |r, _| r.window_id);
        let by_id = |cx: &mut VisualTestContext, id: &str| {
            cx.update(|_, cx| next_ui::a11y::nodes(cx, window).into_iter().find(|(_, n)| n.author_id() == Some(id)).map(|(i, _)| i))
        };
        let focused_id = |cx: &mut VisualTestContext| {
            cx.update(|window, cx| {
                let f = next_ui::a11y::focused(cx, window);
                next_ui::a11y::nodes(cx, window.window_handle().window_id())
                    .into_iter()
                    .find(|(i, _)| *i == f)
                    .and_then(|(_, n)| n.author_id().map(str::to_string))
                    .unwrap_or_default()
            })
        };
        let tab_to = |cx: &mut VisualTestContext, id: &str| {
            for _ in 0..12 {
                if focused_id(cx) == id {
                    return;
                }
                cx.simulate_keystrokes("tab");
                draw(cx);
            }
            panic!("Tab never reached {id}");
        };
        // ⌘D's empty panel, then "ext" and ↩ in its picker
        act(&root, cx, "panels.split_right");
        let key = |k: &str| Keystroke::parse(k).unwrap();
        for k in ["e", "x", "t", "enter"] {
            cx.update(|window, cx| root.update(cx, |r, cx| r.on_key(&key(k), window, cx)));
        }
        draw(cx);
        let panes = root.read_with(cx, |r, _| match r.panels.focused_panel() {
            Some(Panel::Panes(v)) => v.clone(),
            _ => panic!("an Extensions panel"),
        });
        cx.update(|window, cx| assert!(panes.focus_handle(cx).is_focused(window), "the panel has the keys"));
        let named = cx.update(|_, cx| next_ui::a11y::nodes(cx, window).iter().any(|(_, n)| n.label() == Some("Panel: Extensions")));
        assert!(named, "the panel is named in the window's tree");
        // the fixture's Release 18, opened by a click on its button in the window's tree
        let open = by_id(cx, "pane-open-pane_6").expect("the panes' buttons are in the window's tree");
        let click = |n: NodeId| ActionRequest { action: A11yAction::Click, target_tree: TreeId::ROOT, target_node: n, data: None };
        cx.update(|window, cx| next_ui::a11y::perform(cx, window, click(open)));
        draw(cx);
        assert!(by_id(cx, "pane-button-go-ship").is_some(), "Release 18's controls are in the tree");
        // Tab goes round its 8 controls, never stopping on the credential
        let mut stops = vec![];
        for _ in 0..9 {
            cx.simulate_keystrokes("tab");
            draw(cx);
            stops.push(focused_id(cx));
        }
        assert!(stops.iter().all(|s| s.starts_with("pane-") && s != "pane-credential-token"), "{stops:?}");
        assert_eq!(stops[..8].iter().collect::<std::collections::HashSet<_>>().len(), 8, "{stops:?}");
        assert_eq!(stops[0], stops[8], "and round again: {stops:?}");
        // an action: Tab to Ship, ↩ taps it
        tab_to(cx, "pane-button-go-ship");
        cx.simulate_keystrokes("enter");
        draw(cx);
        assert_eq!(fx.borrow().pane_inputs, vec![("pane_6".to_string(), PaneInput::Tap { block: "go".into(), value: "ship".into() })]);
        // a form: Tab to its note, type, ↩ in the box sends it
        tab_to(cx, "pane-field-form-note");
        cx.simulate_input("ship it");
        cx.simulate_keystrokes("enter");
        draw(cx);
        let sent = fx.borrow().pane_inputs.last().cloned();
        let Some((pane, PaneInput::Submit { block, values })) = sent else { panic!("a submit: {sent:?}") };
        assert_eq!((pane.as_str(), block.as_str(), values["note"].as_str()), ("pane_6", "form", Some("ship it")));
        // a click on the credential, through the tree, does nothing
        let cred = by_id(cx, "pane-credential-token").expect("the credential's node");
        let before = fx.borrow().pane_inputs.len();
        cx.update(|window, cx| next_ui::a11y::perform(cx, window, click(cred)));
        assert_eq!(fx.borrow().pane_inputs.len(), before);
    }

    #[test]
    fn the_picker_finds_by_what_is_typed_and_keeps_each_row_s_number() {
        let found = |q: &str| Panels::rows(q).iter().map(|r| (r.0, r.2)).collect::<Vec<_>>();
        assert_eq!(found("tr"), [(14, "Traces")]);
        assert_eq!(found("work"), [(12, "Workflows")], "a row keeps its number");
        assert_eq!(found("th"), [(1, "Thread")]);
        assert_eq!(Panels::rows("").len(), ROWS.len());
        assert_eq!(roomy_axis(800., 400.), Axis::H);
        assert_eq!(roomy_axis(300., 700.), Axis::V);
    }
}

/// A panel picked up by its bar.
pub struct PanelDrag(pub TileId);

/// What a divider's drag carries: its split's path from the root.
pub struct PanelDivider(pub Vec<bool>);

/// a divider's width (the gap between panels), in rems: what you grab
pub const DIVIDER_REMS: f32 = 0.25;

/// What follows the pointer while a panel is dragged: its title.
pub struct PanelDragView(String);

impl gpui::Render for PanelDragView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx).clone();
        div().px_2().py_1().rounded_md().border_1().border_color(p.accent).bg(p.top).text_xs().child(self.0.clone())
    }
}
