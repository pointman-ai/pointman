//! Jump To… (⌘K, keys.toml's `go.jump`; the Mac app's JumpSheet, Slack's switcher): type part of a channel, a DM, a
//! thread, a person, a project or an action, or a task's ref; ↑↓ (⌃N ⌃P) pick, ↩ goes, Esc closes and gives the keys
//! back. With nothing typed: the Inbox, then channels with something new, then the rest.
//!
//! The Mac app matches channels, people and actions itself and asks the board's search for tasks and threads. Next has
//! no search yet (VEL-44), so it matches the board's threads and tasks itself too: by title, and a task by its ref
//! (typed whole, it comes first of all, as the Mac app's does). A person's profile isn't in Next yet: picking one says so.
//!
//! A child module of root.rs, so it reaches the window's own fields.

use gpui::{AnyElement, Context, Focusable, FontWeight, Window, div, prelude::*, px};
use next_reply::looks;
use next_theme::tokens::{TypeStyle, alpha, pt};
use next_board::Board;
use next_theme::palette;
use next_ui::accesskit::{Action as A11yAction, Node, NodeId, Role};
use next_ui::track;

use super::{Area, Root};
use crate::links;
use crate::sidebar::Place;

/// the sheet's node ids: 61_000 to 61_999
pub const A_JUMP: u64 = 61_000;
pub const A_JUMP_FIELD: u64 = 61_001;
/// its rows: A_JUMP_ROW0 + the row's place (up to 30)
pub const A_JUMP_ROW0: u64 = 61_010;
const ROWS: usize = 30;

/// a DM's row says so, and gets the face of who it's with
const DM: &str = "Direct message";

/// The SF Symbol a row's kind shows (JumpSheet.swift's JumpItem icons)
fn symbol_of(t: &Target) -> &'static str {
    match t {
        Target::Inbox => "tray",
        Target::Channel(_) => "number",
        Target::Thread(_) => "text.bubble",
        Target::Task(_) => "checklist",
        Target::Project(_) => "folder",
        Target::Profile(_) => "person",
        Target::Action(id) => match id.as_str() {
            "new.thread" => "square.and.pencil",
            "new.dm" => "bubble.left.and.bubble.right",
            "go.search" => "magnifyingglass",
            "view.shortcuts" => "keyboard",
            "view.refresh" => "arrow.clockwise",
            _ => "number",
        },
    }
}

/// What a row opens.
#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    Inbox,
    Channel(String),
    Thread(String),
    /// a task, by its ref (VEL-48)
    Task(String),
    Project(String),
    /// a person, by handle
    Profile(String),
    /// one of keys.toml's actions, by id
    Action(String),
}

/// One row: its words, a quieter line, and what it opens.
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub id: String,
    pub title: String,
    pub detail: String,
    pub target: Target,
}

/// The sheet while it's up: what's typed and the row it's on.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Jump {
    pub query: String,
    pub at: usize,
    /// the reply box had the keys: Esc gives them back to it
    pub typing: bool,
}

/// The actions Jump To finds, as the Mac app's JumpAction: their words and their keys.toml id.
pub const ACTIONS: [(&str, &str); 6] = [
    ("New Thread", "new.thread"),
    ("New Direct Message", "new.dm"),
    ("New Channel", "new.channel"),
    ("Search the Board", "go.search"),
    ("Keyboard Shortcuts", "view.shortcuts"),
    ("Refresh", "view.refresh"),
];

/// How well `text` matches what's typed: its start 3, a word's start 2, anywhere 1; None when it doesn't (Jump.score).
pub fn score(text: &str, query: &str) -> Option<i32> {
    let (t, q) = (text.to_lowercase(), query.to_lowercase());
    if q.is_empty() {
        return Some(0);
    }
    if t.starts_with(&q) {
        return Some(3);
    }
    if t.split(|c: char| !c.is_alphanumeric()).any(|w| w.starts_with(&q)) {
        return Some(2);
    }
    t.contains(&q).then_some(1)
}

/// "thread 40", "#40" or "40": a thread's number
fn thread_number(q: &str) -> Option<u64> {
    let q = q.trim().to_lowercase();
    let q = q.strip_prefix("thread").map(str::trim_start).or(q.strip_prefix('#')).unwrap_or(&q);
    q.parse().ok()
}

fn plural(n: i32, noun: &str) -> String {
    format!("{n} {noun}{}", if n == 1 { "" } else { "s" })
}

/// A channel's or a DM's row (Jump.channel): a channel by its name beside its # (no second #), a DM by the name of who
/// it's with, whose face it shows.
fn channel_item(c: &next_board::Channel, me: &str, people: &[next_board::Member]) -> Item {
    let dm = c.kind.as_known() == Some(next_board::pb::channel::Kind::KIND_DM);
    let news = if c.mentions > 0 {
        format!("@{} · ", c.mentions)
    } else if c.unread > 0 {
        format!("{} new · ", c.unread)
    } else {
        String::new()
    };
    let what = if dm { DM.to_string() } else { plural(c.thread_count, "thread") };
    let title = match dm_member(c, me, people) {
        Some(m) if dm && !m.name.is_empty() => m.name.clone(),
        _ => next_board::title(c),
    };
    Item { id: format!("channel-{}", c.id), title, detail: news + &what, target: Target::Channel(c.id.clone()) }
}

/// Who a DM is with, as the board knows them: the channel's members are refs, by handle (or id).
fn dm_member<'a>(c: &next_board::Channel, me: &str, people: &'a [next_board::Member]) -> Option<&'a next_board::Member> {
    let other = c.members.iter().find(|m| m.name != me).or(c.members.first())?;
    people.iter().find(|m| m.handle == other.name || (!other.id.is_empty() && m.id == other.id))
}

/// The member a row shows the face of (JumpItem.member): a profile's, or who a DM is with.
fn face_of<'a>(t: &Target, channels: &[next_board::Channel], me: &str, people: &'a [next_board::Member]) -> Option<&'a next_board::Member> {
    match t {
        Target::Profile(h) => people.iter().find(|m| &m.handle == h),
        Target::Channel(id) => channels
            .iter()
            .find(|c| &c.id == id && c.kind.as_known() == Some(next_board::pb::channel::Kind::KIND_DM))
            .and_then(|c| dm_member(c, me, people)),
        _ => None,
    }
}

/// Best first, keeping each's order among equals; at most `n`.
fn best(mut v: Vec<(i32, Item)>, n: usize) -> Vec<Item> {
    v.sort_by(|a, b| b.0.cmp(&a.0));
    v.into_iter().take(n).map(|(_, i)| i).collect()
}

/// What Jump To lists for what's typed, from the board (Jump.local, objects, remote and merged).
pub fn items(b: &dyn Board, query: &str) -> Vec<Item> {
    let q = query.trim();
    let channels = b.channels();
    let me = b.me();
    let people = b.members();
    let inbox = || Item { id: "inbox".into(), title: "Inbox".into(), detail: "Mentions, DMs and replies".into(), target: Target::Inbox };
    if q.is_empty() {
        let (fresh, rest): (Vec<_>, Vec<_>) = channels.iter().partition(|c| c.unread > 0);
        return std::iter::once(inbox()).chain(fresh.into_iter().chain(rest).take(9).map(|c| channel_item(c, &me, &people))).collect();
    }
    // what's here: a thread's number, the Inbox, channels and DMs, people, actions
    let mut local: Vec<(i32, Item)> = vec![];
    if let Some(n) = thread_number(q) {
        local.push((9, Item { id: format!("thread-{n}"), title: format!("Thread {n}"), detail: "Open it".into(), target: Target::Thread(format!("thr_{n}")) }));
    }
    if let Some(s) = score("Inbox", q).filter(|s| *s >= 2) {
        local.push((s, inbox()));
    }
    for c in &channels {
        if let Some(s) = score(&next_board::title(c), q) {
            local.push((s, channel_item(c, &me, &people)));
        }
    }
    let dm_with: Vec<String> = channels
        .iter()
        .filter(|c| c.kind.as_known() == Some(next_board::pb::channel::Kind::KIND_DM) && c.members.len() <= 2)
        .flat_map(|c| c.members.iter().map(|m| m.name.clone()))
        .collect();
    for m in b.members() {
        if m.handle == me || dm_with.contains(&m.name) || dm_with.contains(&m.handle) {
            continue;
        }
        if let Some(s) = score(&m.name, q).max(score(&m.handle, q)) {
            local.push((s, Item { id: format!("member-{}", m.handle), title: m.name.clone(), detail: format!("@{} · profile", m.handle), target: Target::Profile(m.handle.clone()) }));
        }
    }
    // by the start of a word only: "board" isn't Keyboard Shortcuts
    for (name, id) in ACTIONS {
        if let Some(s) = score(name, q).filter(|s| *s >= 2) {
            local.push((s - 1, Item { id: format!("action-{id}"), title: name.into(), detail: "Action".into(), target: Target::Action(id.into()) }));
        }
    }
    let mut local = best(local, 8);
    // projects (Jump.objects)
    let mut objects = vec![];
    for p in b.projects() {
        let name = p.work.as_option().map(|w| w.title.clone()).unwrap_or_default();
        if let Some(s) = score(&name, q).max(score(&p.key, q)) {
            objects.push((s, Item { id: format!("project-{}", p.key), title: name, detail: format!("{} · project", p.key), target: Target::Project(p.key.clone()) }));
        }
    }
    local.extend(best(objects, 4));
    // what the board's search would find, from what Next has: tasks by ref or title, then threads by title
    let mut tasks = vec![];
    let mut named = vec![];
    for p in b.projects() {
        for t in b.tasks(&p.key) {
            let title = t.work.as_option().map(|w| w.title.clone()).unwrap_or_default();
            let state = t.work.as_option().and_then(|w| w.state.as_option().map(|s| s.name.clone())).unwrap_or_default();
            let item = Item { id: format!("task-{}", t.r#ref), title: format!("{} · {title}", t.r#ref), detail: state, target: Target::Task(t.r#ref.clone()) };
            if t.r#ref.eq_ignore_ascii_case(q) {
                named.push(item);
            } else if let Some(s) = score(&title, q).filter(|s| *s >= 2).or(score(&t.r#ref, q).filter(|s| *s == 3)) {
                tasks.push((s, item));
            }
        }
    }
    let mut threads = vec![];
    for c in &channels {
        for t in b.threads(&c.id) {
            if let Some(s) = score(&t.title, q).filter(|s| *s >= 2) {
                let number = t.id.trim_start_matches("thr_");
                threads.push((s, Item { id: format!("thread-{number}"), title: t.title.clone(), detail: format!("#{} · thread {number}", next_board::title(c)), target: Target::Thread(t.id.clone()) }));
            }
        }
    }
    let seen: Vec<String> = local.iter().map(|i| i.id.clone()).collect();
    let found: Vec<Item> = best(tasks, 8).into_iter().chain(best(threads, 8)).filter(|i| !seen.contains(&i.id)).collect();
    named.into_iter().chain(local).chain(found).take(ROWS).collect()
}

impl Root {
    /// ⌘K: the sheet over the window, the keys in its field.
    pub(super) fn open_jump(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let typing = self.reply.focus_handle(cx).is_focused(window);
        self.jump = Some(Jump { typing, ..Jump::default() });
        self.refs = None;
        window.focus(&self.focus);
        self.status.clear();
        true
    }

    /// The rows for what's typed now.
    pub fn jump_items(&self) -> Vec<Item> {
        self.jump.as_ref().map(|j| items(&*self.board.borrow(), &j.query)).unwrap_or_default()
    }

    /// Closes the sheet; the keys go back where they were (the reply box, if it had them).
    pub fn close_jump(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(j) = self.jump.take()
            && j.typing
        {
            self.reply.update(cx, |b, cx| b.focus(cx));
            return;
        }
        window.focus(&self.focus);
    }

    fn pick_row(&mut self, place: &Place) {
        if let Some(ix) = self.rows.iter().position(|r| r.place() == Some(place)) {
            self.cursor = ix;
        }
    }

    /// Goes where a row says: a channel with its list, a thread with the keys in its reply box (you jumped there to
    /// reply, as the Mac app has it), a task's card, a project's board, an action done; a profile says it isn't here yet.
    pub fn open_jump_item(&mut self, item: &Item, window: &mut Window, cx: &mut Context<Self>) {
        self.jump = None;
        window.focus(&self.focus);
        match &item.target {
            Target::Inbox => {
                self.pick_row(&Place::Inbox);
                self.open_place(Place::Inbox);
                self.area = Area::List;
            }
            Target::Channel(id) => {
                self.open_channel_by_id(id);
                self.area = Area::List;
            }
            Target::Thread(id) => {
                if self.open_thread_found(id) {
                    self.area = Area::Thread;
                    self.reply.update(cx, |b, cx| b.focus(cx));
                } else {
                    self.status = format!("Couldn't find thread {} on this board", id.trim_start_matches("thr_"));
                }
            }
            Target::Task(r) => {
                self.open_link(&format!("messageboard://item/{r}"), cx);
            }
            Target::Project(key) => {
                let place = Place::Project(key.clone());
                self.pick_row(&place);
                self.open_place(place);
                self.area = Area::List;
            }
            Target::Profile(_) => self.status = links::not_here("member"),
            Target::Action(id) => {
                let id = id.clone();
                if !self.run(&id, window, cx) && self.status.is_empty() {
                    self.status = format!("{}: not in Pointman Next yet", item.title);
                }
            }
        }
        cx.notify();
    }

    /// A key while the sheet is up: all of them are its (it's over the window), but ⌘ keys go on to the window.
    pub(super) fn jump_key(&mut self, ks: &gpui::Keystroke, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(mut j) = self.jump.clone() else { return false };
        let plain = ks.modifiers.number_of_modifiers() == 0 || (ks.modifiers.shift && ks.modifiers.number_of_modifiers() == 1);
        let ctrl_only = ks.modifiers.control && ks.modifiers.number_of_modifiers() == 1;
        let rows = self.jump_items();
        let last = rows.len().saturating_sub(1);
        match ks.key.as_str() {
            "down" if plain => j.at = (j.at + 1).min(last),
            "n" if ctrl_only => j.at = (j.at + 1).min(last),
            "up" if plain => j.at = j.at.saturating_sub(1),
            "p" if ctrl_only => j.at = j.at.saturating_sub(1),
            "enter" if plain => {
                if let Some(item) = rows.get(j.at).cloned() {
                    self.open_jump_item(&item, window, cx);
                }
                return true;
            }
            "escape" if plain => {
                self.close_jump(window, cx);
                cx.notify();
                return true;
            }
            "backspace" if plain => {
                j.query.pop();
                j.at = 0;
            }
            _ if plain => {
                let typed = ks.key_char.clone().unwrap_or_else(|| match ks.key.as_str() {
                    "space" => " ".into(),
                    k if k.chars().count() == 1 && ks.modifiers.shift => k.to_uppercase(),
                    k if k.chars().count() == 1 => k.into(),
                    _ => String::new(),
                });
                if typed.is_empty() || typed.chars().any(char::is_control) {
                    return true;
                }
                j.query.push_str(&typed);
                j.at = 0;
            }
            _ if ks.modifiers.platform => return false,
            _ => return true,
        }
        self.jump = Some(j);
        cx.notify();
        true
    }

    /// The sheet over the window, while it's up (JumpSheet.swift:217): the field with its magnifier, the rows, the keys.
    pub(super) fn jump_element(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let j = self.jump.as_ref()?;
        // a window that isn't key draws no caret (AppKit's fields)
        let active = window.is_window_active();
        let p = palette(cx).clone();
        let rows = self.jump_items();
        let (channels, me, people) = {
            let b = self.board.borrow();
            (b.channels(), b.me(), b.members())
        };
        let caption = |text: &str| div().text_size(TypeStyle::Caption.rems()).font_weight(FontWeight::MEDIUM).text_color(p.dim).child(text.to_string());
        let list = rows.iter().enumerate().map(|(pos, item)| {
            let on = pos == j.at;
            let it = item.clone();
            // its keys, where it's an action (JumpAction.keys)
            let detail = match &item.target {
                Target::Action(id) => self.keys.keys(id).first().map(|k| k.symbol()).unwrap_or_default(),
                _ => item.detail.clone(),
            };
            // a face for a person or a DM, an agent's as an agent's, else its kind's symbol (JumpRow: Avatar 24)
            let mark = match (&item.target, item.detail.ends_with(DM)) {
                (Target::Profile(_), _) | (Target::Channel(_), true) => {
                    let face = match face_of(&item.target, &channels, &me, &people) {
                        Some(m) => next_posts::post::face(&m.handle, &m.name, m.kind.as_known() == Some(next_board::pb::member::Kind::KIND_AGENT), 24., &p),
                        None => next_posts::post::face(&item.title, &item.title, false, 24., &p),
                    };
                    face.into_any_element()
                }
                (t, _) => div().size(pt(24.)).flex().flex_none().items_center().justify_center().child(next_reply::icons::weighted(symbol_of(t), 13., FontWeight::MEDIUM, if on { p.ink } else { p.dim })).into_any_element(),
            };
            // a task's ref first, in semibold, as its chip says it
            let title = match &item.target {
                Target::Task(r) if item.title.starts_with(r.as_str()) => div()
                    .flex()
                    .gap(pt(6.))
                    .min_w_0()
                    .child(div().flex_none().font_weight(FontWeight::SEMIBOLD).child(r.clone()))
                    .child(div().min_w_0().truncate().child(item.title[r.len()..].trim_start_matches(" \u{b7} ").to_string())),
                _ => div().min_w_0().truncate().child(item.title.clone()),
            };
            div()
                .id(("jump-row", pos))
                .relative()
                .flex()
                .items_center()
                .gap(pt(10.))
                .px(pt(10.))
                .py(pt(7.))
                .rounded(pt(7.))
                .cursor_pointer()
                .text_size(TypeStyle::Body.rems())
                .text_color(if on { p.ink } else { p.text })
                .when(on, |d| d.bg(p.accent))
                .child(track(&self.rects, A_JUMP_ROW0 + pos as u64))
                .child(mark)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_baseline()
                        .gap(pt(10.))
                        .child(title)
                        .child(div().flex_none().text_size(TypeStyle::Callout.rems()).font_weight(FontWeight::MEDIUM).text_color(if on { alpha(p.ink, 0.8) } else { p.dim }).child(detail)),
                )
                .when(on, |d| d.child(div().flex_none().text_size(TypeStyle::Callout.rems()).font_weight(FontWeight::SEMIBOLD).text_color(alpha(p.ink, 0.8)).child("\u{21B5}")))
                .on_click(cx.listener(move |root, _, window, cx| root.open_jump_item(&it, window, cx)))
        });
        let field = div()
            .relative()
            .flex()
            .items_center()
            .gap(pt(10.))
            .p(pt(14.))
            // JumpSheet.swift:223 `.font(.title3)`: the app's title3 is semibold (Type.swift), prompt and words alike
            .text_size(TypeStyle::Title3.rems())
            .font_weight(TypeStyle::Title3.weight())
            .child(track(&self.rects, A_JUMP_FIELD))
            .child(next_reply::icons::symbol("magnifyingglass", TypeStyle::Title3.size(), p.dim))
            .child(
                div()
                    .flex()
                    .items_center()
                    .min_w_0()
                    .when(!j.query.is_empty(), |d| d.child(div().min_w_0().truncate().child(j.query.clone())))
                    // the caret where the words end, as a field with the keys shows it, while the window is key
                    .when(active, |d| d.child(div().flex_none().w(px(2.)).h(pt(TypeStyle::Title3.size() + 3.)).bg(p.highlight)))
                    .when(j.query.is_empty(), |d| d.child(div().text_color(looks::prompt(&p)).child("Jump to a task, thread, channel, person or action"))),
            );
        let sheet = super::sheets::sheet_card(&p)
            .w(pt(620.))
            .child(track(&self.rects, A_JUMP))
            .child(div().border_b_1().border_color(p.edge).child(field))
            .child(
                div()
                    .id("jump-rows")
                    .relative()
                    .flex()
                    .flex_col()
                    .gap(pt(2.))
                    .p(pt(6.))
                    .h(pt(420.))
                    .overflow_y_scroll()
                    .children(list)
                    .when(rows.is_empty(), |d| {
                        d.justify_center().items_center().child(div().text_color(p.dim).child(format!("Nothing matches \u{201C}{}\u{201D}", j.query)))
                    }),
            )
            .child(
                div()
                    .flex()
                    .gap(pt(14.))
                    .px(pt(14.))
                    .py(pt(8.))
                    .border_t_1()
                    .border_color(p.edge)
                    .child(caption("\u{2191}\u{2193} move"))
                    .child(caption("\u{21B5} open"))
                    .child(caption("esc close"))
                    .child(div().flex_1())
                    .child(caption(&self.keys.keys("view.shortcuts").first().map(|k| format!("{} every key", k.symbol())).unwrap_or_else(|| "\u{2318}/ every key".into()))),
            );
        Some(super::sheets::over_window(&p, sheet).into_any_element())
    }

    /// The sheet's nodes, while it's up: a dialog, its field (with the focus) and its rows.
    pub(super) fn jump_nodes(&self, nodes: &mut Vec<(NodeId, Node)>) -> Option<(NodeId, NodeId)> {
        let j = self.jump.as_ref()?;
        let rects = self.rects.borrow();
        let mut kids = vec![];
        let mut field = Node::new(Role::SearchInput);
        field.set_label("Jump to a task, thread, channel, person or action");
        field.set_value(j.query.clone());
        field.set_author_id("jump-field");
        if let Some(b) = rects.get(&A_JUMP_FIELD) {
            field.set_bounds(next_ui::arect(*b));
        }
        nodes.push((NodeId(A_JUMP_FIELD), field));
        kids.push(NodeId(A_JUMP_FIELD));
        for (pos, item) in self.jump_items().into_iter().enumerate().take(ROWS) {
            let id = A_JUMP_ROW0 + pos as u64;
            let Some(b) = rects.get(&id) else { continue };
            let mut row = Node::new(Role::ListItem);
            row.set_label(format!("{}, {}", item.title, item.detail));
            row.set_selected(pos == j.at);
            row.add_action(A11yAction::Click);
            row.set_bounds(next_ui::arect(*b));
            nodes.push((NodeId(id), row));
            kids.push(NodeId(id));
        }
        let mut dialog = Node::new(Role::Dialog);
        dialog.set_label("Jump To");
        dialog.set_author_id("jump-sheet");
        if let Some(b) = rects.get(&A_JUMP) {
            dialog.set_bounds(next_ui::arect(*b));
        }
        dialog.set_children(kids);
        nodes.push((NodeId(A_JUMP), dialog));
        Some((NodeId(A_JUMP), NodeId(A_JUMP_FIELD)))
    }

    /// A click from the tree on one of the sheet's rows: true if it was one. Opening moves the keys, so it waits for
    /// the window (the next frame).
    pub(super) fn jump_click(&mut self, node: u64) -> bool {
        if self.jump.is_none() || !(A_JUMP_ROW0..A_JUMP_ROW0 + ROWS as u64).contains(&node) {
            return false;
        }
        let Some(item) = self.jump_items().get((node - A_JUMP_ROW0) as usize).cloned() else { return false };
        self.jump_deferred = Some(item);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn titles(q: &str) -> Vec<String> {
        let b = next_board::fixture();
        let b = b.borrow();
        items(&*b, q).into_iter().map(|i| i.title).collect()
    }

    #[test]
    fn scores_as_the_mac_app_does() {
        assert_eq!(score("Planning", "plan"), Some(3));
        assert_eq!(score("Keyboard Shortcuts", "short"), Some(2));
        assert_eq!(score("Keyboard Shortcuts", "board"), Some(1));
        assert_eq!(score("Inbox", "zz"), None);
        assert_eq!(thread_number("thread 40"), Some(40));
        assert_eq!(thread_number("#40"), Some(40));
        assert_eq!(thread_number("40"), Some(40));
        assert_eq!(thread_number("forty"), None);
    }

    #[test]
    fn with_nothing_typed_the_inbox_then_channels_with_something_new() {
        let t = titles("");
        assert_eq!(t[0], "Inbox");
        assert!(t.len() > 2 && t.len() <= 10, "{t:?}");
    }

    #[test]
    fn what_is_typed_finds_channels_threads_tasks_people_and_actions() {
        let b = next_board::fixture();
        let b = b.borrow();
        let find = |q: &str| items(&*b, q);
        // a task's ref typed whole comes first of all
        let vel = find("vel-44");
        assert_eq!(vel[0].target, Target::Task("VEL-44".into()), "{vel:?}");
        // a thread by its number, and by its title
        assert_eq!(find("28818")[0].target, Target::Thread("thr_28818".into()));
        assert!(find("release").iter().any(|i| i.target == Target::Thread("thr_31001".into())), "{:?}", find("release"));
        // a thread's title alone: it's first (keys-smoke-ax's g_search_jump_to types this)
        assert_eq!(find("planning")[0].target, Target::Thread("thr_28818".into()), "{:?}", find("planning"));
        // a channel
        assert!(find("pm-vel").iter().any(|i| matches!(&i.target, Target::Channel(_)) && i.title == "pm-velocity"), "{:?}", find("pm-vel"));
        // an action by a word's start, not inside one
        assert!(find("short").iter().any(|i| i.target == Target::Action("view.shortcuts".into())));
        assert!(!find("board").iter().any(|i| i.target == Target::Action("view.shortcuts".into())));
        // the Inbox by its name
        assert_eq!(find("inb")[0].target, Target::Inbox);
        assert!(find("zzqx").is_empty());
    }

    /// JumpRow's Avatar is the member's own: a DM with an agent shows the agent's face, a person's DM theirs.
    #[test]
    fn a_dm_and_a_profile_show_their_members_face() {
        let b = next_board::fixture();
        let b = b.borrow();
        let (channels, me, people) = (b.channels(), b.me(), b.members());
        let face = |t: Target| face_of(&t, &channels, &me, &people).map(|m| (m.handle.clone(), m.kind.as_known() == Some(next_board::pb::member::Kind::KIND_AGENT)));
        assert_eq!(face(Target::Channel("ch_11".into())), Some(("airlane".into(), true)));
        assert_eq!(face(Target::Channel("ch_10".into())), Some(("james-briggs".into(), false)));
        assert_eq!(face(Target::Profile("velocity".into())), Some(("velocity".into(), true)));
        // a channel that isn't a DM has no face
        assert_eq!(face(Target::Channel("ch_2".into())), None);
    }
}
