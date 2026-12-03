//! Start a Call…'s agent picker (CallStart.swift's CallStartList and StartCallPicker, its Mac popover). Piece 3 of
//! VEL-109.
//!
//! Under the thread's Call button, or over the window when asked from a row's menu or by ⇧⌘H with no button on screen:
//! "Start a call in “<title>”", "Anyone who can see this channel can join.", then the agents: the thread's own first
//! (who posted in it, newest first, each "posted 4 min. ago"), then every other agent by name, each "@loupe · mac-m4".
//! The thread's newest three are ticked as it opens; a call takes at most 8. Under them what's kept ("Transcribed into
//! this thread. No sound is kept."), Start Call ↩ and Just Me ⌥↩, and the key line. j k (↓ ↑) move, space ticks, ↩
//! starts with those ticked, ⌥↩ with just you, Esc closes it. Not the Mac's own (@mac) or robots.
//!
//! The app keeps the picker (`Picker`) and does what its keys and clicks ask (`Asked`, `Click`): this file only draws
//! it (`element`) and says its tree (`nodes`), with Swift's accessibility ids (call-start, call-start-go,
//! call-start-alone, call-start-<handle>, call-start-note).

use std::rc::Rc;

use gpui::{AnyElement, App, FontWeight, Keystroke, Pixels, Point, Window, div, prelude::*, px};
use next_board::{Member, Post, pb};
use next_theme::tokens::{Fill, Radius, Space, TypeStyle, Typed, alpha, pt};
use next_theme::{Palette, icon};
use next_ui::accesskit::{Action as A11yAction, Node, NodeId, Role};
use next_ui::{Rects, arect, track};

/// StartCall takes at most this many agents (calls_service.proto)
pub const MOST: usize = 8;
/// the thread's newest agents ticked as the picker opens (VOICE-10's "Call @a, @b, @c")
pub const TICKED: usize = 3;

pub const WHO_CAN_JOIN: &str = "Anyone who can see this channel can join.";
pub const KEPT: &str = "Transcribed into this channel. No sound is kept.";
pub const KEY_LINE: &str = "j k move · space pick · ↩ start · ⌥↩ just you · esc cancel";
/// a start on a board with no calls (the picker's own words, with Swift's full stop)
pub const NOT_ON_BOARD: &str = "Calls aren't on this board yet.";

/// the picker's node ids, in the window's tree (calls' band, 310_000 to 319_999: the call panel has 300_000 to 309_999):
/// the picker, Start Call, Just Me, its note, then its rows
pub const A_START: u64 = 310_000;
pub const A_START_GO: u64 = 310_001;
pub const A_START_ALONE: u64 = 310_002;
pub const A_START_NOTE: u64 = 310_003;
pub const A_START_ROW0: u64 = 310_010;
/// the rows that get a node (the list scrolls past them)
pub const ROWS: usize = 60;
pub const A_START_END: u64 = A_START_ROW0 + ROWS as u64;

/// "A call takes at most 8 agents."
pub fn too_many() -> String {
    format!("A call takes at most {MOST} agents.")
}

/// "Start a call in “VEL-29 shell”"; "Start a call" for a thread not known
pub fn title(thread: Option<&str>) -> String {
    match thread {
        Some(t) if !t.is_empty() => format!("Start a call in \u{201c}{t}\u{201d}"),
        _ => "Start a call".into(),
    }
}

/// An agent in the picker (CallStartList.Row).
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    /// `mem_N`: what StartCall takes
    pub member: String,
    pub handle: String,
    pub name: String,
    /// where it runs: its machine, else its session's
    pub machine: Option<String>,
    /// it posted in this thread: when, last (seconds)
    pub here: Option<i64>,
    /// its picture's link (`avatar_url`), for its face
    pub avatar: Option<String>,
}

impl Row {
    /// "@loupe · mac-m4": an agent on any machine comes into a call (VOICE-23), so each row says where it runs
    pub fn subtitle(&self) -> String {
        match &self.machine {
            Some(m) => format!("@{} · {m}", self.handle),
            None => format!("@{}", self.handle),
        }
    }
}

fn machine_name(m: &pb::MachineRef) -> Option<String> {
    let name = if m.name.is_empty() { m.id.clone() } else { m.name.clone() };
    (!name.is_empty()).then_some(name)
}

fn is_agent(m: &Member) -> bool {
    m.kind == pb::member::Kind::KIND_AGENT && m.handle != "mac"
}

fn row_of(m: &Member, here: Option<i64>) -> Row {
    let machine = m.machine.as_option().and_then(machine_name).or_else(|| m.session.as_option().and_then(|s| s.machine.as_option()).and_then(machine_name));
    Row { member: m.id.clone(), handle: m.handle.clone(), name: if m.name.is_empty() { m.handle.clone() } else { m.name.clone() }, machine, here, avatar: m.avatar_url.clone() }
}

/// CallStartList.rows: the thread's own agents first (who posted in it, newest first), then the other agents by name.
/// A post's author is the board's member by id, else by handle (a MemberRef's name is its handle).
pub fn rows(posts: &[Post], members: &[Member]) -> Vec<Row> {
    let mut here: Vec<Row> = vec![];
    for p in posts.iter().rev() {
        let Some(a) = p.author.as_option() else { continue };
        let by_id = members.iter().find(|m| !a.id.is_empty() && m.id == a.id);
        let Some(m) = by_id.or_else(|| members.iter().find(|m| !a.name.is_empty() && m.handle == a.name)).filter(|m| is_agent(m)) else { continue };
        if here.iter().any(|r| r.member == m.id) {
            continue;
        }
        here.push(row_of(m, p.created_at.as_option().map(|t| t.seconds)));
    }
    let mut others: Vec<Row> = members.iter().filter(|m| is_agent(m) && !here.iter().any(|r| r.member == m.id)).map(|m| row_of(m, None)).collect();
    others.sort_by_key(|r| r.name.to_lowercase());
    here.extend(others);
    here
}

/// The ones ticked as it opens: the thread's newest agents.
pub fn first_picks(rows: &[Row]) -> Vec<String> {
    rows.iter().filter(|r| r.here.is_some()).take(TICKED).map(|r| r.member.clone()).collect()
}

/// One ticked or unticked: in the order they were ticked; None past `MOST`.
pub fn toggle(id: &str, picks: &[String]) -> Option<Vec<String>> {
    if picks.iter().any(|p| p == id) {
        return Some(picks.iter().filter(|p| *p != id).cloned().collect());
    }
    (picks.len() < MOST).then(|| picks.iter().cloned().chain([id.to_string()]).collect())
}

/// "just now", "4 min. ago", "3 hr. ago", "2 days ago": Swift's `Fmt.ago` (next-pinned's `ago`)
pub fn ago(then: i64, now: i64) -> String {
    let s = now - then;
    if s < 45 {
        return "just now".into();
    }
    let (n, unit) = match s {
        45..3_600 => (((s as f64) / 60.).round().clamp(1., 59.) as i64, "min."),
        3_600..86_400 => (s / 3_600, "hr."),
        86_400..604_800 => (s / 86_400, if s < 172_800 { "day" } else { "days" }),
        604_800..2_592_000 => (s / 604_800, "wk."),
        2_592_000..31_536_000 => (s / 2_592_000, "mo."),
        _ => (s / 31_536_000, "yr."),
    };
    format!("{n} {unit} ago")
}

/// The picker while it's up.
#[derive(Clone, Debug, PartialEq)]
pub struct Picker {
    pub thread: String,
    /// "Start a call in “VEL-29 shell”"
    pub title: String,
    pub rows: Vec<Row>,
    /// ticked (`mem_N`), in the order ticked; None: the first picks, as it opened
    pub picks: Option<Vec<String>>,
    /// the row j and k are on
    pub cursor: usize,
    /// a start asked, not answered yet
    pub starting: bool,
    /// what's said when one can't be ticked, or the start fails
    pub note: Option<String>,
    /// under the Call button (window points), else over the window
    pub at: Option<Point<Pixels>>,
}

/// What a key or a click on the picker asks of the app.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Asked {
    /// nothing more: it moved, ticked, or the key was the picker's and does nothing
    Nothing,
    /// Start Call with those ticked; Just Me (`alone`) with none
    Start { alone: bool },
    /// Esc: it closes, nothing started
    Close,
    /// not the picker's (a ⌘ key): the window's
    Pass,
}

/// A click in the picker: a row (it's ticked, the cursor on it), Start Call, or Just Me.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Click {
    Row(usize),
    Start { alone: bool },
}

/// Where the picker's clicks go, with the window: the app's `call_start_click`.
pub type OnClick = Rc<dyn Fn(Click, &mut Window, &mut App)>;

impl Picker {
    pub fn new(thread: &str, thread_title: Option<&str>, rows: Vec<Row>, at: Option<Point<Pixels>>) -> Picker {
        Picker { thread: thread.to_string(), title: title(thread_title), rows, picks: None, cursor: 0, starting: false, note: None, at }
    }

    /// who's ticked now
    pub fn picked(&self) -> Vec<String> {
        self.picks.clone().unwrap_or_else(|| first_picks(&self.rows))
    }

    /// who StartCall brings in: those ticked, or none for Just Me
    pub fn agents(&self, alone: bool) -> Vec<String> {
        if alone { vec![] } else { self.picked() }
    }

    /// Row `ix` ticked or unticked; past 8, the note says so and nothing changes.
    pub fn tick(&mut self, ix: usize) {
        let Some(id) = self.rows.get(ix).map(|r| r.member.clone()) else { return };
        match toggle(&id, &self.picked()) {
            Some(next) => {
                self.note = None;
                self.picks = Some(next);
            }
            None => self.note = Some(too_many()),
        }
    }

    /// A click: a row ticks (the cursor goes to it), a button asks to start.
    pub fn click(&mut self, c: Click) -> Asked {
        match c {
            Click::Row(ix) => {
                self.cursor = ix.min(self.rows.len().saturating_sub(1));
                self.tick(ix);
                Asked::Nothing
            }
            Click::Start { alone } if !self.starting => Asked::Start { alone },
            Click::Start { .. } => Asked::Nothing,
        }
    }

    /// A key while it's up (StartCallPicker's onKeyPress): j k ↓ ↑ move, space ticks, ↩ starts, ⌥↩ with just you, Esc
    /// closes. Every other key is the picker's and does nothing, but ⌘ keys go on to the window.
    pub fn key(&mut self, ks: &Keystroke) -> Asked {
        let m = &ks.modifiers;
        if m.platform || m.control {
            return Asked::Pass;
        }
        let plain = m.number_of_modifiers() == 0;
        let last = self.rows.len().saturating_sub(1);
        match ks.key.as_str() {
            "j" | "down" if plain => self.cursor = (self.cursor + 1).min(last),
            "k" | "up" if plain => self.cursor = self.cursor.saturating_sub(1),
            "space" if plain => {
                if self.cursor < self.rows.len() {
                    self.tick(self.cursor);
                }
            }
            "enter" if plain && !self.starting => return Asked::Start { alone: false },
            "enter" if m.alt && m.number_of_modifiers() == 1 && !self.starting => return Asked::Start { alone: true },
            "escape" if plain => return Asked::Close,
            _ => {}
        }
        Asked::Nothing
    }
}

/// The picker's card (the app puts it under the Call button, or over the window): its rows, buttons and words. A click
/// goes to `on` with the window.
pub fn element(k: &Picker, p: &Palette, rects: &Rects, now: i64, picture: &dyn Fn(&Row) -> Option<std::path::PathBuf>, on: OnClick) -> AnyElement {
    let picked = k.picked();
    let rows = k.rows.iter().enumerate().map(|(i, r)| {
        let (on, ticked, here) = (on.clone(), picked.contains(&r.member), i == k.cursor);
        div()
            .id(("call-start-row", i))
            .debug_selector(move || format!("call-start-row-{i}"))
            .relative()
            .flex()
            .items_center()
            .gap(pt(Space::S))
            .py(pt(5.))
            .px(pt(Space::S))
            .rounded(pt(Radius::CONTROL))
            .cursor_pointer()
            .when(here, |d| d.bg(alpha(p.highlight, 0.18)))
            .when(i < ROWS, |d| d.child(track(rects, A_START_ROW0 + i as u64)))
            .child(icon(if ticked { "checkmark.square.fill" } else { "square" }).size(TypeStyle::Body.size()).color(if ticked { p.accent } else { p.dim }))
            .child(next_posts::post::face_with(&r.handle, &r.name, true, picture(r), 22., p))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .child(div().truncate().child(r.name.clone()))
                    .child(div().typed(TypeStyle::Caption, p).text_color(p.dim).truncate().child(r.subtitle())),
            )
            .when_some(r.here, |d, at| d.child(div().flex_none().typed(TypeStyle::Caption, p).text_color(p.dim).child(format!("posted {}", ago(at, now)))))
            .on_click(move |_, window, cx| {
                cx.stop_propagation();
                on(Click::Row(i), window, cx)
            })
    });
    let button = |id: &'static str, node: u64, words: &'static str, key: &'static str, prominent: bool, alone: bool| {
        let on = on.clone();
        div()
            .id(id)
            .debug_selector(move || id.to_string())
            .relative()
            .flex()
            .items_center()
            .gap(pt(Space::XS))
            .px(pt(Space::M))
            .py(pt(Space::XS))
            .rounded(pt(Radius::CONTROL))
            .cursor_pointer()
            .when(prominent, |d| d.bg(p.accent).text_color(p.ink))
            .when(!prominent, |d| d.bg(alpha(p.text, Fill::HOVER_TARGET)).text_color(p.text))
            .when(k.starting, |d| d.opacity(0.5))
            .child(track(rects, node))
            .child(div().font_weight(FontWeight::MEDIUM).child(words))
            .child(div().text_color(if prominent { alpha(p.ink, 0.6) } else { p.dim }).child(key))
            .on_click(move |_, window, cx| {
                cx.stop_propagation();
                on(Click::Start { alone }, window, cx)
            })
    };
    div()
        .id("call-start")
        .occlude()
        .relative()
        .w(pt(360.))
        .flex()
        .flex_col()
        .gap(pt(Space::S))
        .p(pt(Space::M))
        .rounded(pt(Radius::CONTROL))
        .border_1()
        .border_color(p.edge)
        .bg(p.surface)
        .shadow_md()
        .typed(TypeStyle::Body, p)
        .text_color(p.text)
        .child(track(rects, A_START))
        .child(div().typed(TypeStyle::Headline, p).truncate().child(k.title.clone()))
        .child(div().typed(TypeStyle::Caption, p).text_color(p.dim).child(WHO_CAN_JOIN))
        .child(div().id("call-start-rows").flex().flex_col().gap(px(2.)).max_h(pt(300.)).overflow_y_scroll().children(rows))
        .when_some(k.note.clone(), |d, note| {
            d.child(div().relative().typed(TypeStyle::Caption, p).text_color(p.alert).child(track(rects, A_START_NOTE)).child(note))
        })
        .child(
            div()
                .flex()
                .items_center()
                .gap(pt(Space::XS))
                .typed(TypeStyle::Caption, p)
                .text_color(p.dim)
                .child(icon("captions.bubble").size(TypeStyle::Caption.size()).color(p.dim))
                .child(KEPT),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(pt(Space::S))
                .child(button("call-start-go", A_START_GO, "Start Call", "↩", true, false))
                .child(button("call-start-alone", A_START_ALONE, "Just Me", "⌥↩", false, true))
                .when(k.starting, |d| d.child(div().flex_1()).child(div().typed(TypeStyle::Caption, p).text_color(p.dim).child("Starting…"))),
        )
        .child(div().typed(TypeStyle::Caption2, p).text_color(p.faint).child(KEY_LINE))
        .into_any_element()
}

/// The picker's nodes: a Dialog ("call-start") of its rows (each "call-start-<handle>", selected when ticked), Start
/// Call, Just Me and its note. The focus: the row the cursor is on, else Start Call.
pub fn nodes(k: &Picker, rects: &Rects, nodes: &mut Vec<(NodeId, Node)>) -> (NodeId, NodeId) {
    let rects = rects.borrow();
    let picked = k.picked();
    let mut inside = vec![];
    for (i, r) in k.rows.iter().enumerate().take(ROWS) {
        let id = A_START_ROW0 + i as u64;
        let mut n = Node::new(Role::CheckBox);
        n.set_label(match r.here {
            Some(_) => format!("{}, {}, in this channel", r.name, r.subtitle()),
            None => format!("{}, {}", r.name, r.subtitle()),
        });
        n.set_author_id(format!("call-start-{}", r.handle));
        n.set_toggled(if picked.contains(&r.member) { next_ui::accesskit::Toggled::True } else { next_ui::accesskit::Toggled::False });
        n.set_selected(picked.contains(&r.member));
        n.add_action(A11yAction::Click);
        if let Some(b) = rects.get(&id) {
            n.set_bounds(arect(*b));
        }
        nodes.push((NodeId(id), n));
        inside.push(NodeId(id));
    }
    for (id, author, label) in [(A_START_GO, "call-start-go", "Start Call"), (A_START_ALONE, "call-start-alone", "Just Me")] {
        let mut n = Node::new(Role::Button);
        n.set_label(label);
        n.set_author_id(author);
        n.add_action(A11yAction::Click);
        if let Some(b) = rects.get(&id) {
            n.set_bounds(arect(*b));
        }
        nodes.push((NodeId(id), n));
        inside.push(NodeId(id));
    }
    if let Some(note) = &k.note {
        let mut n = Node::new(Role::Label);
        n.set_label(note.clone());
        n.set_author_id("call-start-note");
        if let Some(b) = rects.get(&A_START_NOTE) {
            n.set_bounds(arect(*b));
        }
        nodes.push((NodeId(A_START_NOTE), n));
        inside.push(NodeId(A_START_NOTE));
    }
    let mut dialog = Node::new(Role::Dialog);
    dialog.set_label(k.title.clone());
    dialog.set_author_id("call-start");
    if let Some(b) = rects.get(&A_START) {
        dialog.set_bounds(arect(*b));
    }
    dialog.set_children(inside);
    nodes.push((NodeId(A_START), dialog));
    let focus = if k.cursor < k.rows.len().min(ROWS) { NodeId(A_START_ROW0 + k.cursor as u64) } else { NodeId(A_START_GO) };
    (NodeId(A_START), focus)
}

/// A node of the picker pressed from the accessibility tree: what a click on it is. None: not one of its.
pub fn press(k: &Picker, id: u64) -> Option<Click> {
    match id {
        A_START_GO => Some(Click::Start { alone: false }),
        A_START_ALONE => Some(Click::Start { alone: true }),
        i if (A_START_ROW0..A_START_ROW0 + k.rows.len().min(ROWS) as u64).contains(&i) => Some(Click::Row((i - A_START_ROW0) as usize)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use next_board::Board as _;
    use serde_json::json;

    fn member(id: &str, handle: &str, name: &str, kind: &str, machine: Option<&str>) -> Member {
        let mut v = json!({"id": id, "handle": handle, "name": name, "kind": kind});
        if let Some(m) = machine {
            v["machine"] = json!({"id": "machine_1", "name": m});
        }
        serde_json::from_value(v).unwrap()
    }

    fn post(author: &str, at: &str) -> Post {
        serde_json::from_value(json!({"id": "post_1", "author": {"id": author}, "createdAt": at})).unwrap()
    }

    fn members() -> Vec<Member> {
        vec![
            member("mem_2", "james", "James", "KIND_PERSON", None),
            member("mem_16", "loupe", "Loupe", "KIND_AGENT", Some("mac-m4")),
            member("mem_17", "cairn", "Cairn", "KIND_AGENT", None),
            member("mem_18", "airlane", "airlane", "KIND_AGENT", Some("jamess-macbook-air")),
            member("mem_19", "mac", "Mac", "KIND_AGENT", None),
            member("mem_20", "board", "Board", "KIND_ROBOT", None),
        ]
    }

    /// CallStartList.rows: the thread's own agents first, newest first, once each; then the others by name; not @mac,
    /// robots or people. The thread's newest three ticked as it opens.
    #[test]
    fn the_threads_own_agents_come_first_newest_first_then_the_rest_by_name() {
        let posts = [post("mem_17", "2026-11-12T10:00:00Z"), post("mem_2", "2026-11-12T10:01:00Z"), post("mem_16", "2026-11-12T10:02:00Z"), post("mem_17", "2026-11-12T10:03:00Z"), post("mem_19", "2026-11-12T10:04:00Z")];
        let rows = rows(&posts, &members());
        assert_eq!(rows.iter().map(|r| r.handle.as_str()).collect::<Vec<_>>(), ["cairn", "loupe", "airlane"]);
        assert!(rows[0].here.is_some() && rows[1].here.is_some() && rows[2].here.is_none());
        assert_eq!(rows[1].subtitle(), "@loupe · mac-m4");
        assert_eq!(rows[0].subtitle(), "@cairn");
        assert_eq!(first_picks(&rows), ["mem_17", "mem_16"], "the thread's own, at most three");
        let none = super::rows(&[], &members());
        assert_eq!(none.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(), ["airlane", "Cairn", "Loupe"], "by name, case aside");
        assert!(first_picks(&none).is_empty());
    }

    /// CallStartList.toggle: in the order ticked, refused past 8; the picker's note says so.
    #[test]
    fn ticks_keep_their_order_and_stop_at_eight() {
        let picks: Vec<String> = (1..=8).map(|i| format!("mem_{i}")).collect();
        assert_eq!(toggle("mem_9", &picks), None);
        assert_eq!(toggle("mem_3", &picks).unwrap().len(), 7);
        assert_eq!(toggle("mem_9", &picks[..2]), Some(vec!["mem_1".into(), "mem_2".into(), "mem_9".into()]));
        let rows: Vec<Row> = (1..=9).map(|i| Row { member: format!("mem_{i}"), handle: format!("a{i}"), name: format!("A{i}"), machine: None, here: None, avatar: None }).collect();
        let mut k = Picker::new("ch_1", Some("Ideas"), rows, None);
        assert_eq!(k.title, "Start a call in \u{201c}Ideas\u{201d}");
        for i in 0..8 {
            k.tick(i);
        }
        assert_eq!(k.picked().len(), 8);
        k.tick(8);
        assert_eq!((k.picked().len(), k.note.clone()), (8, Some("A call takes at most 8 agents.".into())));
        k.tick(0);
        assert_eq!((k.picked().len(), k.note.clone()), (7, None), "unticked: the note goes");
    }

    fn ks(s: &str) -> Keystroke {
        Keystroke::parse(s).unwrap()
    }

    /// The popover's keys: j k move (not past either end), space ticks, ↩ starts with those ticked, ⌥↩ with just you,
    /// Esc closes, ⌘ keys go on; any other key is the picker's.
    #[test]
    fn its_keys_move_tick_start_and_close() {
        let posts = [post("mem_16", "2026-11-12T10:02:00Z")];
        let mut k = Picker::new("ch_1", None, rows(&posts, &members()), None);
        assert_eq!(k.title, "Start a call");
        assert_eq!(k.picked(), ["mem_16"], "loupe posted here: ticked");
        assert_eq!(k.key(&ks("k")), Asked::Nothing);
        assert_eq!(k.cursor, 0, "not past the top");
        assert_eq!(k.key(&ks("j")), Asked::Nothing);
        assert_eq!(k.key(&ks("space")), Asked::Nothing);
        assert_eq!(k.picked(), ["mem_16", k.rows[1].member.as_str()]);
        assert_eq!(k.key(&ks("down")), Asked::Nothing);
        assert_eq!(k.key(&ks("down")), Asked::Nothing);
        assert_eq!(k.cursor, 2, "not past the last");
        assert_eq!(k.key(&ks("x")), Asked::Nothing, "the picker's: nothing");
        assert_eq!(k.key(&ks("cmd-w")), Asked::Pass);
        assert_eq!(k.key(&ks("enter")), Asked::Start { alone: false });
        assert_eq!(k.key(&ks("alt-enter")), Asked::Start { alone: true });
        assert_eq!(k.agents(true), Vec::<String>::new());
        assert_eq!(k.key(&ks("escape")), Asked::Close);
        k.starting = true;
        assert_eq!(k.key(&ks("enter")), Asked::Nothing, "once");
        assert_eq!(k.click(Click::Row(0)), Asked::Nothing);
        assert_eq!(k.picked(), [k.rows[1].member.as_str()], "a click on a row ticks it");
    }

    /// The fixture board: "VEL-29 shell" (ch_30001) has velocity's posts, so velocity is first and ticked.
    #[test]
    fn the_fixtures_shell_thread_puts_velocity_first() {
        let b = next_board::FixtureBoard::new();
        let rows = rows(&b.posts("ch_30001"), &b.members());
        assert_eq!(rows.first().map(|r| r.handle.as_str()), Some("velocity"), "{rows:?}");
        assert_eq!(first_picks(&rows).first().map(String::as_str), Some(rows[0].member.as_str()));
        assert!(rows.iter().all(|r| r.handle != "mac"));
    }

    #[test]
    fn ago_says_it_as_swift() {
        assert_eq!((ago(100, 120), ago(0, 240), ago(0, 7_200), ago(0, 200_000)), ("just now".into(), "4 min. ago".into(), "2 hr. ago".into(), "2 days ago".into()));
    }
}
