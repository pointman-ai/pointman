//! Jump To's matching (the Mac app's JumpSheet, Slack's switcher): part of a channel, a DM, a thread, a person, a
//! project or an action, or a task's ref, and where each goes. Next has no sheet for it: since VEL-75 (James's pick b),
//! ⌘K (keys.toml's `go.jump`) puts the keys in the ⌘K bar, whose "Go to" rows are the top of what this finds for the
//! bar's words, over what the board's search found (search.rs). With nothing typed: the Inbox, then channels with
//! something new, then the rest.
//!
//! The Mac app matches channels, people and actions itself and asks the board's search for tasks and threads. Here the
//! board's threads and tasks are matched by title too, and a task by its ref (typed whole, it comes first of all, as the
//! Mac app's does). A person's profile isn't in Next yet: picking one says so.
//!
//! A child module of root.rs, so it reaches the window's own fields.

use gpui::{AnyElement, Context, FontWeight, Window, div, prelude::*};
use next_board::Board;
use next_theme::tokens::pt;

use super::{Area, Root};
use crate::links;
use crate::sidebar::Place;

/// at most this many rows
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

/// The actions Jump To finds, as the Mac app's JumpAction: their words and their keys.toml id. Not its Search the
/// Board: the bar that finds them searches the board too.
pub const ACTIONS: [(&str, &str); 5] = [
    ("New Thread", "new.thread"),
    ("New Direct Message", "new.dm"),
    ("New Channel", "new.channel"),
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
    /// ⌘K (Go › Jump To…): the ⌘K bar takes the keys (search.rs), where Jump To's matches are its Go to rows.
    pub(super) fn open_jump(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.refs = None;
        self.status.clear();
        self.search_focus(window, cx);
        true
    }

    fn pick_row(&mut self, place: &Place) {
        if let Some(ix) = self.rows.iter().position(|r| r.place() == Some(place)) {
            self.cursor = ix;
        }
    }

    /// Goes where a row says: a channel with its list, a thread with the keys in its reply box (you jumped there to
    /// reply, as the Mac app has it), a task's card, a project's board, an action done; a profile says it isn't here yet.
    pub fn open_jump_item(&mut self, item: &Item, window: &mut Window, cx: &mut Context<Self>) {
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
                    // VEL-144: with no panel showing the window's thread, it gets one
                    self.show_parked();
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
}

/// A row's mark (JumpRow's): the face of a person or of who a DM is with (an agent's as an agent's), else its kind's
/// symbol in `color`, `size` across.
pub fn mark(
    item: &Item,
    size: f32,
    color: gpui::Rgba,
    (channels, me, people): (&[next_board::Channel], &str, &[next_board::Member]),
    p: &next_theme::Palette,
) -> AnyElement {
    match (&item.target, item.detail.ends_with(DM)) {
        (Target::Profile(_), _) | (Target::Channel(_), true) => match face_of(&item.target, channels, me, people) {
            Some(m) => next_posts::post::face(&m.handle, &m.name, m.kind.as_known() == Some(next_board::pb::member::Kind::KIND_AGENT), size, p).into_any_element(),
            None => next_posts::post::face(&item.title, &item.title, false, size, p).into_any_element(),
        },
        (t, _) => div()
            .size(pt(size))
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .child(next_reply::icons::weighted(symbol_of(t), size * 0.6, FontWeight::MEDIUM, color))
            .into_any_element(),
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
