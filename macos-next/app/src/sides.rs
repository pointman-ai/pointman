//! Side threads (SideThread.swift's InPanelSides and SideSplit; James, thread 649 [18017], MB-592; the sticky header,
//! [17184], MB-573): a post's side thread opens inside its thread's panel, beside its main stream where the panel is
//! wide enough for two threads (660 pt), else under it. ⌥⌘← → (⌥⌘↑ ↓ when stacked) move the keys between the halves,
//! and on to the panels beside; ⇧⌘O moves it to a panel of its own, which stays when its thread's panel shows another
//! thread, while one inside closes then; ⌘W with its keys closes it, its thread keeping the panel. Its header (whose
//! post, Follow) stays at the top while its replies scroll. Its reply box answers its root.
//!
//! A child module of panels.rs, so it reaches the window's and the panels' own fields.

use gpui::{AnyElement, Context, Entity, Focusable, IntoElement, Window, div, prelude::*, px, relative};
use next_actions::{Outcome, Stroke};
use next_board::PaneBar;
use next_panes::tiles::{Axis, Content, TileId};
use next_posts::ThreadView;
use next_reply::{ReplyBox, Sent, Target};
use next_theme::tokens::{Radius, Space, TypeStyle, Typed, alpha, pt};
use next_theme::{icon, palette};
use next_ui::accesskit::{Action as A11yAction, Node, NodeId, Role};
use next_ui::track;

use super::super::{Area, Root};
use super::Panel;

/// the side threads' own nodes: 66_000 to 66_999, A_SIDES + a side's place (0..99) * 10 + one of these
pub const A_SIDES: u64 = 66_000;
pub const S_SIDE: u64 = 0;
pub const S_HEADER: u64 = 1;
pub const S_FOLLOW: u64 = 2;
pub const S_OUT: u64 = 3;
pub const S_CLOSE: u64 = 4;
/// the room the two halves share (the panel's body), measured each frame
pub const S_ROOM: u64 = 5;
pub const A_SIDES_END: u64 = 67_000;
/// the least width a panel has for its thread and side thread side by side (SideSplit.wide)
pub const WIDE: f32 = 660.;
/// a side thread's views' accessibility scope: this plus its panel's tile, apart from the panels' own (`scope_of`)
pub const SIDE_SCOPE: u64 = 2_000;

/// A side thread's own views: its posts (the post, then its replies) and its reply box, aimed at the post.
pub struct Side {
    pub thread: String,
    pub root: String,
    pub posts: Entity<ThreadView>,
    pub reply: Entity<ReplyBox>,
    /// the width of the room it shares with its thread inside a panel, as last drawn (side by side from WIDE)
    pub room: std::rc::Rc<std::cell::Cell<f32>>,
}

/// Where a side thread opens: inside its thread's panel, or in a panel of its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SidePlace {
    Inside,
    Panel,
}

impl Root {
    /// A side thread's views, on `root` in `thread`.
    pub(super) fn make_side(&mut self, thread: &str, root: &str, window: &mut Window, cx: &mut Context<Self>) -> Side {
        let board = self.board.clone();
        let posts = cx.new(|cx| ThreadView::new_side(board, thread, root, cx));
        next_ui::a11y::add_screen_for(cx, self.window_id, &posts);
        let me = cx.weak_entity();
        let (on, side_root) = (thread.to_string(), root.to_string());
        let side_thread = thread.to_string();
        posts.update(cx, |v, _| {
            v.on_event(move |e, cx| match e {
                next_posts::ctx::PostEvent::Open(link) => {
                    let _ = me.update(cx, |r, cx| r.open_link(&link, cx));
                }
                // dd-files: a file tile, in its panel, on the side thread's thread (asset_links.rs)
                next_posts::ctx::PostEvent::OpenFile { file, version } => {
                    let thread = side_thread.clone();
                    let _ = me.update(cx, |r, cx| r.open_post_file(&file, version, Some(thread), cx));
                }
                e @ next_posts::ctx::PostEvent::FileMenu { .. } => {
                    let thread = side_thread.clone();
                    let _ = me.update(cx, |r, cx| r.file_menu_event(e, Some(thread), cx));
                }
                // dd-files (VEL-120): a file card's Retry (file_menu.rs)
                next_posts::ctx::PostEvent::FileRetry { post, file } => {
                    let _ = me.update(cx, |r, cx| r.retry_file(&post, &file, cx));
                }
                // dd-files: a chart post's chart in its window (chart_window.rs)
                next_posts::ctx::PostEvent::OpenChart { post, block } => {
                    let thread = side_thread.clone();
                    let _ = me.update(cx, |r, cx| r.open_chart_window(Some(thread), &post, &block, cx));
                }
                // VEL-181: an agent's form (form_panel.rs)
                next_posts::ctx::PostEvent::Form(form) => {
                    let thread = side_thread.clone();
                    let _ = me.update(cx, |r, cx| r.want_form(form, Some(thread), cx));
                }
                // MB-1190: a command's card's Cancel or Try again (secret_form.rs)
                next_posts::ctx::PostEvent::Command { post, act } => {
                    let thread = side_thread.clone();
                    let _ = me.update(cx, |r, cx| r.command_act(&post, act, Some(thread), cx));
                }
                // MB-1056: a sign-in card's Ask for a new link (writes.rs)
                next_posts::ctx::PostEvent::AskNewLink { post, text } => {
                    let thread = side_thread.clone();
                    let _ = me.update(cx, |r, cx| r.ask_new_link(Some(thread), &post, &text, cx));
                }
                next_posts::ctx::PostEvent::React { post, emoji } => {
                    let _ = me.update(cx, |r, cx| r.react(&post, &emoji, cx));
                }
                // dd-posts: a decision's option (post_writes.rs)
                next_posts::ctx::PostEvent::Answer { post, option } => {
                    let _ = me.update(cx, |r, cx| r.answer_ask(&post, option, cx));
                }
                next_posts::ctx::PostEvent::Decide { post, approve } => {
                    let _ = me.update(cx, |r, cx| r.decide_permission(&post, approve, cx));
                }
                // dd-chips (VEL-102): a secret's chip (secret_keys.rs)
                next_posts::ctx::PostEvent::Secret { post, name, act } => {
                    let _ = me.update(cx, |r, cx| r.secret_event(&post, &name, act, cx));
                }
                // dd-calls (VEL-109): a call card's Join and Open (calls.rs)
                next_posts::ctx::PostEvent::JoinCall { call } => {
                    let _ = me.update(cx, |r, cx| r.card_join(&call, cx));
                }
                next_posts::ctx::PostEvent::OpenCall { call } => {
                    let _ = me.update(cx, |r, cx| r.card_open(&call, cx));
                }
                // dd-posts: a post's menu (post_menu.rs)
                e @ (next_posts::ctx::PostEvent::Menu { .. } | next_posts::ctx::PostEvent::More { .. } | next_posts::ctx::PostEvent::Reactors { .. } | next_posts::ctx::PostEvent::Other { .. }) => {
                    let _ = me.update(cx, |r, cx| r.post_menu_event(e, Some(on.clone()), Some(side_root.clone()), cx));
                }
                _ => {}
            })
        });
        let reply = next_reply::view(self.board.clone(), cx);
        cx.subscribe(&reply, |r: &mut Root, _, e: &Sent, cx| r.sent(&e.0, cx)).detach();
        let p2 = posts.clone();
        cx.subscribe_in(&reply, window, move |r: &mut Root, _, _: &next_reply::Left, window, cx| {
            // Esc in its reply box: the keys back up to its posts, none picked (k the newest), the draft kept
            r.area = Area::Thread;
            p2.update(cx, |v, cx| v.select(None, cx));
            window.focus(&p2.focus_handle(cx));
            cx.notify();
        })
        .detach();
        cx.observe(&reply, |_, _, cx| cx.notify()).detach();
        next_ui::a11y::add_screen_for(cx, self.window_id, &reply);
        let vim = self.settings.vim;
        reply.update(cx, |r, cx| {
            r.set_vim(vim, cx);
            r.open_quiet(Target::side(thread, root), cx);
        });
        Side { thread: thread.to_string(), root: root.to_string(), posts, reply, room: std::rc::Rc::new(std::cell::Cell::new(WIDE)) }
    }

    /// The thread a thread panel is on now (the window's, for the active one).
    fn panel_thread(&self, key: &str) -> Option<String> {
        match self.panels.held.get(key)? {
            Panel::Thread(None) => self.window_thread(),
            Panel::Thread(Some(slot)) => slot.thread.clone(),
            _ => None,
        }
    }

    /// Opens `root`'s side thread in `thread` (Root::open_side, the interface the jumps and the post keys use): inside the
    /// focused panel when that's `thread`'s, else in a panel of its own; at the post `at` (a reply), else at its newest;
    /// the keys in its reply box (`typing`, as starting one does) or its posts (to read).
    #[allow(clippy::too_many_arguments)]
    pub fn open_side(
        &mut self,
        thread: &str,
        root: &str,
        at: Option<&str>,
        place: SidePlace,
        typing: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // its first post's own channel, when core has said it, whichever way it was opened (a link, a mention, an
        // Inbox row): the header names it, and a stale or borrowed one named another (VEL-207, James [80945])
        let own = self.board.borrow().post_own_channel(root);
        let thread = own.as_deref().unwrap_or(thread);
        let focused = self.panels.focused_key();
        // already open: it comes forward
        let open = focused
            .clone()
            .filter(|k| self.panels.inside.get(k).is_some_and(|s| s.thread == thread && s.root == root))
            .or_else(|| {
                self.panels.tiles.leaves().iter().filter_map(|t| t.content.key()).find(
                    |k| matches!(self.panels.held.get(k), Some(Panel::Side(s)) if s.thread == thread && s.root == root),
                )
            });
        let key = match open {
            Some(k) => k,
            None => {
                let side = self.make_side(thread, root, window, cx);
                // inside the focused panel when it's the thread's, else the window's thread panel when that shows it
                let on = |k: &String| place == SidePlace::Inside && self.panel_thread(k).as_deref() == Some(thread);
                match focused.filter(on).or_else(|| self.panels.active.clone().filter(on)) {
                    Some(k) => {
                        self.panels.inside.insert(k.clone(), side);
                        k
                    }
                    None => {
                        let axis = self.room_for_new();
                        let tile = self.panels.tiles.split(axis);
                        let k = self.panels.fresh_key();
                        self.panels.held.insert(k.clone(), Panel::Side(side));
                        self.panels.tiles.set_content(tile, Content::Host(k.clone()));
                        self.panels.pickers.remove(&tile);
                        k
                    }
                }
            }
        };
        if let Some(tile) = self.panels.tiles.leaves().iter().find(|t| t.content.key().as_deref() == Some(key.as_str())).map(|t| t.id) {
            self.panels.tiles.zoomed = None;
            self.panels.tiles.focus(tile);
        }
        if let Some(side) = self.side_of_key(&key) {
            let posts = side.posts.clone();
            posts.update(cx, |v, cx| {
                v.reload_quiet(cx);
                match at {
                    // a reply: at it, now or once the side thread's posts come (a live board loads them as it opens:
                    // VEL-95, where it fell back to the newest)
                    Some(a) => v.select_post(a, cx),
                    None => {
                        let ix = v.posts().len().checked_sub(1);
                        v.select(ix, cx);
                    }
                }
            });
        }
        self.panels.keyed.insert(key.clone());
        self.area = Area::Thread;
        // opened: its replies are read (a channel's are as it opens)
        self.board.borrow_mut().read_thread(thread, root);
        self.side_keys(&key, typing, window, cx);
        cx.notify();
    }

    /// The side thread a panel holds: inside it, or its own.
    pub(super) fn side_of_key(&self, key: &str) -> Option<&Side> {
        self.panels.inside.get(key).or(match self.panels.held.get(key) {
            Some(Panel::Side(s)) => Some(s),
            _ => None,
        })
    }

    /// The side thread with the keys: the focused panel's own, or the one inside it while its half has them. None under
    /// a screen (Files…), which the panels are hidden by.
    pub fn keyed_side(&self) -> Option<(String, &Side)> {
        if self.shows_view() {
            return None;
        }
        let key = self.panels.focused_key()?;
        if let Some(Panel::Side(s)) = self.panels.held.get(&key) {
            return Some((key, s));
        }
        let s = self.panels.inside.get(&key).filter(|_| self.panels.keyed.contains(&key))?;
        Some((key, s))
    }

    /// The keys to a side thread: its reply box, or its posts.
    pub(crate) fn side_keys(&mut self, key: &str, typing: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(side) = self.side_of_key(key) else { return };
        let (posts, reply) = (side.posts.clone(), side.reply.clone());
        // a despawned agent's thread has no box (despawned_words): its posts have the keys
        if typing && despawned_words(side, cx).is_none() {
            reply.update(cx, |r, cx| r.focus(cx));
        } else {
            window.focus(&posts.focus_handle(cx));
        }
    }

    /// The keys back to a split panel's main stream: the window's own handle, on its posts.
    pub(crate) fn main_keys(&mut self, key: &str, window: &mut Window) {
        self.panels.keyed.remove(key);
        self.area = Area::Thread;
        window.focus(&self.focus);
    }

    /// A key while a side thread has the keys: what's typed goes in its reply box; in its posts, the posts' keys, the
    /// thread's own (post_keyed.rs: VEL-177, one key map), but Esc, which goes back to its post in the thread; keys with
    /// ⌘, ⌃ or ⌥ go on to the window's, but for the posts' own (⌥⇧P). None: not a side thread's.
    pub(in super::super) fn side_key(&mut self, ks: &gpui::Keystroke, stroke: &Stroke, window: &mut Window, cx: &mut Context<Self>) -> Option<bool> {
        let now = std::time::Instant::now();
        let mine = (!stroke.is_command() && !stroke.is_function()) || self.keys.place_starts("post", stroke);
        if self.area != Area::Thread || self.shows_view() || !mine || self.keys.waiting("window", now) {
            return None;
        }
        let (_, side) = self.keyed_side()?;
        if side.reply.focus_handle(cx).is_focused(window) {
            return Some(false);
        }
        // VEL-148: another text field has the focus (the thread's own reply box, clicked while the side thread had the
        // keys): its keys, Esc and ↩ too, aren't the side thread's posts'
        if super::super::field_has_keys(window) {
            return None;
        }
        // another panel's view has the focus (Pinned, given the keys after ↩ opened a pin's side thread in the thread's
        // panel): its keys (⌫ unpins there) go on to it, not to the side thread's posts. The window's own handle counts
        // as the side thread's, as it has the keys when kept sides open with the window, and so does no focus at all
        if window.focused(cx).is_some() && !side.posts.focus_handle(cx).contains_focused(window, cx) && !self.focus.is_focused(window) {
            return Some(false);
        }
        // a ringed item's ↩ and Esc, a decision's keys (VEL-158), a secret chip's, a permission card's, then Esc
        if self.post_first_key(ks, window, cx) {
            cx.notify();
            return Some(true);
        }
        match self.keys.feed(stroke, "post", false, false, now) {
            Outcome::Act(id) => {
                let done = self.run(&id, window, cx);
                cx.notify();
                Some(done)
            }
            Outcome::Hold => Some(true),
            Outcome::Pass => Some(false),
        }
    }

    /// Return on the selected post (post.open_side): its side thread inside its panel, to read when it has replies, else
    /// typing, to start one.
    pub(in super::super) fn open_selected_side(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let (Some(thread), Some(ix)) = (self.current_thread(), self.post_ix) else { return false };
        let (root, replies) = {
            let b = self.board.borrow();
            // a reply shown in the channel too: the thread it's in
            let Some(p) = b.posts(&thread).get(ix).cloned() else { return false };
            let root = p.in_thread.as_option().map(|r| r.id.clone()).filter(|r| !r.is_empty()).unwrap_or(p.id);
            let n = b.activity(&thread).iter().find(|a| a.post.as_option().is_some_and(|p| p.id == root)).and_then(|a| a.thread.as_option().map(|s| s.replies)).unwrap_or(0);
            (root, n)
        };
        self.open_side(&thread, &root, None, SidePlace::Inside, replies == 0, window, cx);
        true
    }

    /// ⌥⌘U (thread.side_root): from a side thread with the keys, its post in the thread, selected there with the keys
    /// (the thread's half of its panel, or the panel showing its thread).
    pub(in super::super) fn go_side_root(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some((key, side)) = self.keyed_side() else {
            self.status = "Go to the Thread's First Post: no thread has the keys".into();
            return false;
        };
        let (thread, root) = (side.thread.clone(), side.root.clone());
        if self.panels.inside.contains_key(&key) {
            self.main_keys(&key, window);
        } else if self.show_thread(&thread, cx) {
            self.panels.keyed.remove(&key);
            window.focus(&self.focus);
        }
        self.area = Area::Thread;
        if self.reveal(&thread, &root) {
            let ix = self.post_ix.unwrap_or_default();
            self.select_in_view(ix, cx);
        }
        cx.notify();
        true
    }

    /// How a panel holds its thread and side thread: side by side when it's wide enough, else one over the other.
    pub(super) fn side_axis(&self, tile: TileId) -> Axis {
        // the room as the split last measured it (the window's rects are forgotten before each frame draws)
        let width = self.panels.key_of(tile).and_then(|k| self.panels.inside.get(&k)).map(|s| s.room.get()).unwrap_or(WIDE);
        if width >= WIDE { Axis::H } else { Axis::V }
    }

    /// The window's keys that a side thread changes: across a split panel's halves (⌥⌘← → ↑ ↓), ⌘W closing the one
    /// inside with the keys, ⇧⌘O moving it to a panel of its own. None: theirs as ever.
    pub(in super::super) fn side_run(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) -> Option<bool> {
        let key = self.panels.focused_key()?;
        let tile = self.panels.tiles.focused;
        if self.shows_view() || !self.panels.inside.contains_key(&key) {
            return None;
        }
        let on_side = self.panels.keyed.contains(&key);
        match id {
            "panels.focus_left" | "panels.focus_right" | "panels.focus_up" | "panels.focus_down" => {
                let (axis, forward) = match id {
                    "panels.focus_left" => (Axis::H, false),
                    "panels.focus_right" => (Axis::H, true),
                    "panels.focus_up" => (Axis::V, false),
                    _ => (Axis::V, true),
                };
                // SideSplit.across: from one half the way to the other, as they're laid out; any other way goes on
                if axis != self.side_axis(tile) || on_side == forward {
                    return None;
                }
                if forward {
                    self.panels.keyed.insert(key.clone());
                    self.side_keys(&key, false, window, cx);
                } else {
                    self.main_keys(&key, window);
                }
                cx.notify();
                Some(true)
            }
            "panels.close" if on_side => {
                self.panels.inside.remove(&key);
                self.main_keys(&key, window);
                cx.notify();
                Some(true)
            }
            "panels.side_out" => {
                let side = self.panels.inside.remove(&key)?;
                self.panels.keyed.remove(&key);
                let axis = self.room_for_new();
                let new = self.panels.tiles.split(axis);
                let k = self.panels.fresh_key();
                self.panels.held.insert(k.clone(), Panel::Side(side));
                self.panels.tiles.set_content(new, Content::Host(k.clone()));
                self.panels.pickers.remove(&new);
                self.panels.tiles.focus(new);
                self.panels.keyed.insert(k.clone());
                self.area = Area::Thread;
                self.side_keys(&k, false, window, cx);
                cx.notify();
                Some(true)
            }
            _ => None,
        }
    }

    /// The side threads inside panels that no longer show their thread close (InPanelSides.keep): a panel switched to
    /// another thread, or closed.
    pub(in super::super) fn keep_sides(&mut self) {
        let gone: Vec<String> = self
            .panels
            .inside
            .iter()
            .filter(|(k, s)| {
                self.panels.tiles.leaves().iter().all(|t| t.content.key().as_deref() != Some(k.as_str()))
                    || self.panel_thread(k).as_deref() != Some(s.thread.as_str())
            })
            .map(|(k, _)| k.clone())
            .collect();
        for k in gone {
            self.panels.inside.remove(&k);
            self.panels.keyed.remove(&k);
        }
    }

    /// The posts' views of the open side threads `which` picks: inside their thread's panels and in panels of their own.
    fn side_views(&self, which: impl Fn(&Side) -> bool) -> Vec<Entity<ThreadView>> {
        self.panels
            .inside
            .values()
            .chain(self.panels.held.values().filter_map(|p| match p {
                Panel::Side(s) => Some(s),
                _ => None,
            }))
            .filter(|s| which(s))
            .map(|s| s.posts.clone())
            .collect()
    }

    /// A post sent in a side thread: each view of that side thread shows it, in sight at its end.
    pub(in super::super) fn side_sent(&mut self, thread: &str, root: &str, cx: &mut Context<Self>) {
        for v in self.side_views(|s| s.thread == thread && s.root == root) {
            v.update(cx, |v, cx| {
                v.reload_quiet(cx);
                v.jump_to_latest(cx);
            });
        }
        cx.notify();
    }

    /// The board changed: every open side thread shows what it holds now, keeping its place and selection. A live
    /// board loads a side thread's replies as it opens, so one opened from a link showed its first post alone, and the
    /// reply the link names never came; others' replies while it's open come this way too (VEL-95).
    pub(in super::super) fn sides_board_changed(&mut self, cx: &mut Context<Self>) {
        for v in self.side_views(|_| true) {
            v.update(cx, |v, cx| v.reload_quiet(cx));
        }
    }

    /// The side threads inside panels as the Mac app keeps them (InPanelSides' Codable: `open` a flat list of panel id
    /// then `{root, thread}`, `keyed` the panels whose side thread has the keys). None while there are none and none came.
    pub(super) fn kept_sides(&self) -> Option<serde_json::Value> {
        use serde_json::json;
        let mut open = vec![];
        let mut keyed = vec![];
        for t in self.panels.tiles.leaves() {
            let (Some(k), Some(id)) = (t.content.key(), self.panels.ids.get(&t.id)) else { continue };
            let Some(side) = self.panels.inside.get(&k) else { continue };
            let (Some(thread), Some(root)) =
                (crate::kept::thread_number(&side.thread), side.root.strip_prefix("post_").and_then(|n| n.parse::<i64>().ok()))
            else {
                continue;
            };
            open.push(json!(id));
            open.push(json!({"root": root, "thread": thread}));
            if self.panels.keyed.contains(&k) {
                keyed.push(json!(id));
            }
        }
        if open.is_empty() && self.panels.sides.is_none() {
            return None;
        }
        Some(json!({"keyed": keyed, "open": open}))
    }

    /// As the window opens: the side threads the Mac app (or Next) left inside panels, each inside its panel again while
    /// that panel still shows its thread.
    pub(super) fn open_kept_sides(&mut self, sides: &serde_json::Value, window: &mut Window, cx: &mut Context<Self>) {
        let open = sides.get("open").and_then(|v| v.as_array()).cloned().unwrap_or_default();
        let keyed: Vec<String> =
            sides.get("keyed").and_then(|v| v.as_array()).map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect()).unwrap_or_default();
        for pair in open.chunks(2) {
            let [id, side] = pair else { continue };
            let (Some(id), Some(thread), Some(root)) = (id.as_str(), side.get("thread").and_then(|v| v.as_i64()), side.get("root").and_then(|v| v.as_i64()))
            else {
                continue;
            };
            let (thread, root) = (format!("ch_{thread}"), format!("post_{root}"));
            let Some(key) = self.panels.ids.iter().find(|(_, v)| v.as_str() == id).and_then(|(t, _)| self.panels.key_of(*t)) else { continue };
            if self.panel_thread(&key).as_deref() != Some(thread.as_str()) {
                continue;
            }
            let side = self.make_side(&thread, &root, window, cx);
            self.panels.inside.insert(key.clone(), side);
            if keyed.iter().any(|k| k == id) {
                self.panels.keyed.insert(key);
            }
        }
    }

    /// A side thread's place among those shown, for its nodes' ids: its panel's tile.
    fn side_place(tile: TileId) -> u64 {
        tile % 100
    }

    /// The side thread's half: its header (whose post it is, Follow, to a panel of its own, close), its posts and its
    /// reply box. The header stays where it is while the posts scroll under it.
    pub(super) fn side_element(&self, side: &Side, tile: TileId, inside: bool, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx).clone();
        let base = A_SIDES + Self::side_place(tile) * 10;
        // SideThread.swift:513's header: what it is and whose post, the thread it's in, Follow, and (inside a panel) out
        // and close; then the post it's on as a quote's line, which goes to it in the thread
        let (title, thread_title, root, agent) = {
            let v = side.posts.read(cx);
            let first = v.posts().first();
            let handle = first.and_then(|f| f.author.as_option()).map(|a| v.ctx().member_handle(&a.id, &a.name));
            let title = "Thread".to_string();
            let root = first.map(|f| {
                let a = f.author.as_option();
                let h = handle.clone().unwrap_or_default();
                let name = a.map(|a| v.ctx().member_name(&a.id, &h)).unwrap_or_else(|| "Someone".into());
                let agent = a.is_some_and(|a| v.ctx().member_is_agent(&a.id) || v.ctx().member_is_robot(&a.id));
                // MB-1153: an agent's thread's first post is its spawn: "spawned @gtmcontent", not "[spawn]"
                let words: String = match next_posts::roster::spawn_of(f).and_then(|s| s.agent.as_option()) {
                    Some(a) => format!("spawned @{}", v.ctx().member_handle(&a.id, &a.name)),
                    None => next_board::post_text(f).replace('\n', " ").chars().take(160).collect(),
                };
                (h, name, agent, words)
            });
            // MB-1153: an agent's thread is titled with the agent and its live state, as its roster row says it
            let agent = first.and_then(|f| next_posts::roster::spawn_of(f)).map(|s| {
                let h = s.agent.as_option().map(|a| v.ctx().member_handle(&a.id, &a.name)).unwrap_or_default();
                (format!("@{h}"), s.clone())
            });
            (title, v.thread_title(), root, agent)
        };
        // MB-1153: a despawned agent's thread: replying to it wakes no one, so its box says that instead
        let despawned = despawned_words(side, cx);
        let following = self.board.borrow().following(&side.root);
        let icon_button = |symbol: &'static str, part: u64| {
            div()
                .id(("side-button", (base + part) as usize))
                .relative()
                .flex()
                .items_center()
                .justify_center()
                .size(pt(24.))
                .cursor_pointer()
                .child(track(&self.rects, base + part))
                .child(icon(symbol).color(p.dim))
        };
        let follow = div()
            .id(("side-button", (base + S_FOLLOW) as usize))
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .gap(pt(Space::XS))
            .px(pt(Space::S))
            .py(pt(3.))
            .rounded(pt(Radius::CHIP))
            .bg(alpha(p.text, 0.08))
            .cursor_pointer()
            .typed(TypeStyle::Footnote, &p)
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .child(track(&self.rects, base + S_FOLLOW))
            .child(icon(if following == Some(true) { "bell.fill" } else { "bell" }).size(TypeStyle::Footnote.size()).weight(gpui::FontWeight::SEMIBOLD))
            .child(follow_label(following))
            .on_click({
                let root = side.root.clone();
                cx.listener(move |r, _, _, cx| {
                    r.toggle_follow(&root, cx);
                })
            });
        let top = div()
            .flex()
            .items_center()
            .gap(pt(Space::S))
            .child(icon("bubble.left.and.bubble.right").color(p.dim))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap(pt(1.))
                    .child(match agent {
                        Some((handle, spawn)) => div()
                            .flex()
                            .items_center()
                            .gap(pt(Space::S))
                            .min_w_0()
                            .child(div().typed(TypeStyle::Headline, &p).truncate().child(handle))
                            .child(next_posts::roster::live_view(&spawn, &format!("side-{}", side.root), &p, next_posts::reduce_motion())),
                        None => div().typed(TypeStyle::Headline, &p).truncate().child(title),
                    })
                    .when_some(thread_title, |d, t| d.child(div().typed(TypeStyle::Caption, &p).text_color(p.dim).truncate().child(format!("in {t}")))),
            )
            .child(follow)
            .when(inside, |d| {
                d.child(icon_button("rectangle.portrait.and.arrow.right", S_OUT).on_click(cx.listener(move |r, _, window, cx| {
                    r.panels.tiles.focus(tile);
                    r.side_run("panels.side_out", window, cx);
                })))
            })
            .child(icon_button("xmark", S_CLOSE).on_click(cx.listener(move |r, _, window, cx| {
                r.close_side_at(tile, window, cx);
            })));
        // Replies.swift:189's SideRootLine: a bar, its poster's face, the name in secondary and the words in tertiary
        let root_line = root.map(|(h, name, agent, words)| {
            div()
                .id(("side-root", (base + S_HEADER) as usize))
                .flex()
                .items_center()
                .gap(pt(6.))
                .typed(TypeStyle::Footnote, &p)
                .cursor_pointer()
                .child(div().flex_none().w(pt(2.)).h(pt(16.)).rounded(pt(1.)).bg(p.faint))
                .child(next_posts::post::face(&h, &name, agent, 16., &p))
                .child(div().flex_none().font_weight(gpui::FontWeight::SEMIBOLD).text_color(p.dim).child(name))
                .child(div().flex_1().min_w_0().truncate().text_color(p.faint).child(words))
                .child(icon("arrow.up.forward").size(TypeStyle::Caption2.size()).weight(gpui::FontWeight::SEMIBOLD).color(p.faint))
                .on_click(cx.listener(move |r, _, window, cx| {
                    r.panels.tiles.focus(tile);
                    if let Some(k) = r.panels.focused_key() {
                        r.panels.keyed.insert(k);
                    }
                    r.go_side_root(window, cx);
                }))
        });
        // beside the thread at a panel's top, its top right is the panel's: rounded as the panel is (VEL-202; GPUI's mask
        // is square, so a square corner would paint past it)
        // (the panel's top while no bar is always over it: a lone panel never has one)
        let corner = inside && self.side_axis(tile) == Axis::H && (self.panels.count() == 1 || self.look.bar != PaneBar::Always);
        let header = div()
            .relative()
            .flex()
            .flex_col()
            .gap(pt(Space::S))
            .px(pt(Space::L))
            .pt(pt(Space::M))
            .pb(pt(Space::S))
            .when(corner, |d| d.rounded_tr(pt(Radius::CARD)))
            .bg(p.top)
            .child(track(&self.rects, base + S_HEADER))
            .child(top)
            .children(root_line)
            .child(div().absolute().bottom_0().left(pt(Space::L)).right(pt(Space::L)).h(px(1.)).bg(p.edge));
        div()
            .relative()
            .size_full()
            .min_w_0()
            .min_h_0()
            .flex()
            .flex_col()
            // no box round it while it has the keys (James [80874]): its reply box's highlight says where they are
            .child(track(&self.rects, base + S_SIDE))
            .child(header)
            .child(div().relative().flex_1().w_full().min_h_0().child(side.posts.clone()))
            .child(match despawned {
                Some(words) => div()
                    .debug_selector(|| "side-despawned".to_string())
                    .px(pt(Space::L))
                    .py(pt(Space::M))
                    .border_t_1()
                    .border_color(p.edge)
                    .typed(TypeStyle::Footnote, &p)
                    .text_color(p.dim)
                    .child(words),
                None => div().relative().child(side.reply.clone()),
            })
            .into_any_element()
    }

    /// A thread panel with a side thread inside: the two halves, side by side or one over the other.
    pub(super) fn split_element(&self, main: AnyElement, side: &Side, tile: TileId, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx).clone();
        let axis = self.side_axis(tile);
        let share = if axis == Axis::H { 0.5 } else { 0.45 };
        let main = div().relative().min_w_0().min_h_0().flex().flex_col().child(main);
        let main = if axis == Axis::H { main.h_full().w(relative(share)) } else { main.w_full().h(relative(share)) };
        let line = if axis == Axis::H { div().w(px(1.)).h_full().bg(p.edge) } else { div().h(px(1.)).w_full().bg(p.edge) };
        // the panel grown or shrunk past WIDE (a resize, a divider): drawn again the other way
        let me = cx.entity().downgrade();
        let room = side.room.clone();
        let measure = gpui::canvas(
            |_, _, _| (),
            move |bounds, _, _, cx| {
                room.set(f32::from(bounds.size.width));
                let want = if f32::from(bounds.size.width) >= WIDE { Axis::H } else { Axis::V };
                if want != axis {
                    let _ = me.update(cx, |_, cx| cx.notify());
                }
            },
        )
        .absolute()
        .size_full();
        div()
            .relative()
            .size_full()
            .flex()
            .when(axis == Axis::V, |d| d.flex_col())
            .child(track(&self.rects, A_SIDES + Self::side_place(tile) * 10 + S_ROOM))
            .child(measure)
            .child(main)
            .child(line)
            .child(div().relative().flex_1().min_w_0().min_h_0().flex().flex_col().child(self.side_element(side, tile, true, cx)))
            .into_any_element()
    }

    /// "configurate's post: Should the inbox show every post?"
    fn side_title(&self, side: &Side, cx: &gpui::App) -> String {
        let v = side.posts.read(cx);
        let Some(first) = v.posts().first() else { return "a post".into() };
        // MB-1153: an agent's thread, opened from its roster row: its name and its live state, "@gtmcontent · Working"
        if let Some(s) = next_posts::roster::spawn_of(first) {
            let agent = s.agent.as_option().map(|a| v.ctx().member_handle(&a.id, &a.name)).unwrap_or_default();
            return format!("@{agent} · {}", next_posts::roster::live_look(s, next_theme::palette(cx)).0);
        }
        let who = first.author.as_option().map(|a| v.ctx().member_handle(&a.id, &a.name)).unwrap_or_else(|| "someone".into());
        let words: String = next_board::post_text(first).lines().next().unwrap_or_default().chars().take(80).collect();
        if words.is_empty() { format!("{who}'s post") } else { format!("{who}'s post: {words}") }
    }

    /// The close button: the side thread inside a panel closes (its thread keeps the panel), a side thread's own panel
    /// closes.
    fn close_side_at(&mut self, tile: TileId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(key) = self.panels.key_of(tile) else { return };
        if self.panels.inside.remove(&key).is_some() {
            self.panels.tiles.focus(tile);
            self.main_keys(&key, window);
        } else {
            self.close_panel(Some(tile), window, cx);
        }
        cx.notify();
    }

    /// Each side thread shown, with its panel's tile and whether it's inside that panel.
    pub(super) fn shown_sides(&self) -> Vec<(TileId, bool, &Side)> {
        let mut out = vec![];
        for t in self.panels.tiles.leaves() {
            let Some(k) = t.content.key() else { continue };
            if let Some(s) = self.panels.inside.get(&k) {
                out.push((t.id, true, s));
            } else if let Some(Panel::Side(s)) = self.panels.held.get(&k) {
                out.push((t.id, false, s));
            }
        }
        out
    }

    /// The side threads' views in the tree, each in its own scope.
    pub(in super::super) fn side_screens(&self, cx: &gpui::App) -> Vec<gpui::EntityId> {
        let mut out = vec![];
        for (tile, _, s) in self.shown_sides() {
            for e in [s.posts.entity_id(), s.reply.entity_id()] {
                next_ui::a11y::set_scope(cx, self.window_id, e, SIDE_SCOPE + tile % 1000);
                out.push(e);
            }
        }
        out
    }

    /// The side threads' own nodes: each one's group, named for its post, with its header's buttons.
    pub(in super::super) fn side_nodes(&self, nodes: &mut Vec<(NodeId, Node)>, kids: &mut Vec<NodeId>, cx: &gpui::App) {
        let rects = self.rects.borrow();
        for (tile, inside, s) in self.shown_sides() {
            let base = A_SIDES + Self::side_place(tile) * 10;
            let Some(b) = rects.get(&(base + S_SIDE)) else { continue };
            let mut parts = vec![];
            for (part, role, label) in [
                (S_HEADER, Role::Heading, format!("Thread: {}", self.side_title(s, cx))),
                (S_FOLLOW, Role::Button, follow_label(self.board.borrow().following(&s.root)).to_string()),
                (S_OUT, Role::Button, "Open the thread in a panel of its own".to_string()),
                (S_CLOSE, Role::Button, "Close the thread".to_string()),
            ] {
                if part == S_OUT && !inside {
                    continue;
                }
                let Some(r) = rects.get(&(base + part)) else { continue };
                let mut n = Node::new(role);
                n.set_label(label);
                n.set_bounds(next_ui::arect(*r));
                if role == Role::Button {
                    n.add_action(A11yAction::Click);
                }
                nodes.push((NodeId(base + part), n));
                parts.push(NodeId(base + part));
            }
            let mut g = Node::new(Role::Group);
            g.set_label(format!("Thread: {}", self.side_title(s, cx)));
            g.set_bounds(next_ui::arect(*b));
            g.set_children(parts);
            nodes.push((NodeId(base + S_SIDE), g));
            kids.push(NodeId(base + S_SIDE));
        }
    }

    /// A click from the tree on a side thread's button: kept for after the frame (`side_act`).
    pub(in super::super) fn side_click(&mut self, node: u64) -> bool {
        if !(A_SIDES..A_SIDES_END).contains(&node) || !matches!(node % 10, S_FOLLOW | S_OUT | S_CLOSE) {
            return false;
        }
        self.deferred = Some(node);
        true
    }

    /// The click `side_click` kept.
    pub(in super::super) fn side_act(&mut self, node: u64, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !(A_SIDES..A_SIDES_END).contains(&node) {
            return false;
        }
        let place = (node - A_SIDES) / 10;
        let Some(tile) = self.panels.tiles.leaves().iter().map(|t| t.id).find(|t| Self::side_place(*t) == place) else { return false };
        match node % 10 {
            S_FOLLOW => {
                let Some(root) = self.shown_sides().iter().find(|(t, _, _)| *t == tile).map(|(_, _, s)| s.root.clone()) else { return false };
                self.toggle_follow(&root, cx)
            }
            S_OUT => {
                self.panels.tiles.focus(tile);
                self.side_run("panels.side_out", window, cx).unwrap_or(false)
            }
            S_CLOSE => {
                self.close_side_at(tile, window, cx);
                true
            }
            _ => false,
        }
    }
}

/// The header's Follow: Following while you do (Swift's SideThread header).
fn follow_label(on: Option<bool>) -> &'static str {
    if on == Some(true) { "Following" } else { "Follow" }
}

/// MB-1153: what a despawned agent's thread says in its reply box's place, "@gtmcontent is despawned: replies here wake
/// no one."; None: any other thread, which has its box
pub(crate) fn despawned_words(side: &Side, cx: &gpui::App) -> Option<String> {
    let v = side.posts.read(cx);
    let s = v.posts().first().and_then(next_posts::roster::spawn_of).filter(|s| s.state.to_i32() == 4)?;
    let agent = s.agent.as_option().map(|a| v.ctx().member_handle(&a.id, &a.name)).unwrap_or_default();
    Some(format!("@{agent} is despawned: replies here wake no one."))
}
