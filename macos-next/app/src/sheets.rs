//! New Thread (⌘N), New Channel (⌥⌘N) and New Direct Message (⇧⌘N), keys.toml's `new.*`: the Mac app's NewThreadSheet,
//! NewChannelSheet and NewDMSheet (Sheets.swift), each a sheet over the window that writes to the board.
//!
//! - New Thread: its Title, then its text (Tab and ⇧Tab between them; Return in the title goes to the text, Return in
//!   the text breaks the line), posted in the open channel, else the first channel that isn't a DM. ⌘↩ posts once
//!   there's a title. Files can't go with it from here yet: the sheet says so. Esc puts it away and keeps what's typed
//!   for the next ⌘N (Swift's keepsDraft); posting clears it.
//! - New Channel: Name and Topic (Tab between them). Return creates it, and does nothing while the name is blank.
//! - New Direct Message: a field narrows everyone but you by name or @handle, people and agents first, then robots;
//!   ↑↓ pick and Return opens the DM with them (the one you have, else a new one).
//!
//! As in Swift, each waits for core's answer, then closes and opens what it made. A refusal keeps the sheet open with
//! what you typed and core's words under it. Every key is the sheet's while it's up (⌘V and the other editing keys
//! go to its field, ⌘Q quits).
//!
//! A child module of root.rs, so it reaches the window's own fields.

use std::cell::RefCell;

use gpui::{AnyElement, Context, Entity, Focusable, Window, div, prelude::*, rems};
use next_board::{Member, pb};
use next_theme::palette;
use next_ui::accesskit::{Action as A11yAction, ActionData, ActionRequest, Node, NodeId, Role};
use next_ui::text_input::{Changed, TextInput};
use next_ui::track;

use super::{Area, Root};
use crate::sidebar::Place;

/// the sheets' node ids: 68_000 to 68_999
pub const A_SHEET: u64 = 68_000;
/// its fields, in Tab's order: A_SHEET_FIELD0 + the field's place
pub const A_SHEET_FIELD0: u64 = 68_001;
/// New Thread's "Post in #channel"
pub const A_SHEET_WHERE: u64 = 68_003;
/// New Thread's word about files
pub const A_SHEET_NOTE: u64 = 68_004;
/// core's refusal
pub const A_SHEET_ERROR: u64 = 68_005;
pub const A_SHEET_CANCEL: u64 = 68_006;
/// Post, Create
pub const A_SHEET_GO: u64 = 68_007;
/// New DM's Robots heading
pub const A_SHEET_ROBOTS: u64 = 68_008;
/// New DM's rows: A_SHEET_ROW0 + the row's place
pub const A_SHEET_ROW0: u64 = 68_100;
pub const A_SHEET_END: u64 = 69_000;
const ROWS: usize = (A_SHEET_END - A_SHEET_ROW0) as usize;

/// What the sheet makes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Thread,
    Channel,
    Dm,
}

impl Kind {
    /// keys.toml's action for it
    pub fn of(action: &str) -> Option<Kind> {
        match action {
            "new.thread" => Some(Kind::Thread),
            "new.channel" => Some(Kind::Channel),
            "new.dm" => Some(Kind::Dm),
            _ => None,
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Kind::Thread => "New thread",
            Kind::Channel => "New channel",
            Kind::Dm => "Message someone",
        }
    }
}

/// A click from the accessibility tree, done on the next frame: it moves the keys, so it waits for the window.
#[derive(Clone, Debug, PartialEq)]
pub enum Deferred {
    Go,
    Cancel,
    /// New DM: the DM with this handle
    Open(String),
    /// the keys to this field
    Field(usize),
}

/// The sheet while it's up.
pub struct Sheet {
    pub kind: Kind,
    /// New Thread: where it's posted (the open channel, else the first that isn't a DM); None: nowhere to post
    pub channel: Option<String>,
    /// its fields, in Tab's order: Title and the text; Name and Topic; who it's with
    pub fields: Vec<Entity<TextInput>>,
    /// the field with the keys
    pub at: usize,
    /// New DM: the row picked, by handle; None: the first
    pub picked: Option<String>,
    /// core's refusal of the last try, until the next
    pub error: Option<String>,
    /// the reply box had the keys: Esc gives them back to it
    pub typing: bool,
    pub deferred: Option<Deferred>,
}

thread_local! {
    /// New Thread's title and text when Esc put it away: there again at the next ⌘N (Swift's keepsDraft, for as long as
    /// the app runs); posting clears it
    static DRAFT: RefCell<(String, String)> = RefCell::default();
}

fn is_robot(m: &Member) -> bool {
    m.kind.as_known() == Some(pb::member::Kind::KIND_ROBOT)
}

/// Who New DM lists for what's typed (Swift's `people`): everyone but you whose name or handle has it (an @ or not),
/// people and agents first, then robots.
pub fn people(members: &[Member], me: &str, query: &str) -> Vec<Member> {
    let q = query.trim().to_lowercase();
    let q = q.trim_matches('@');
    let hits = members
        .iter()
        .filter(|m| m.handle != me && (q.is_empty() || m.name.to_lowercase().contains(q) || m.handle.contains(q)))
        .cloned();
    let (robots, others): (Vec<Member>, Vec<Member>) = hits.partition(is_robot);
    others.into_iter().chain(robots).collect()
}

/// keys.toml's spelling of the keys a sheet's field takes for editing, with ⌘
fn editing(key: &str) -> bool {
    matches!(key, "a" | "c" | "v" | "x" | "z")
}

impl Root {
    /// ⌘N, ⌥⌘N, ⇧⌘N: the sheet over the window, the keys in its first field.
    pub(super) fn open_sheet(&mut self, kind: Kind, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let typing = self.reply.focus_handle(cx).is_focused(window) || self.sheet.as_ref().is_some_and(|s| s.typing);
        // (another sheet from the menu over New Thread: its words are kept, as Esc keeps them)
        if self.sheet.as_ref().is_some_and(|s| s.kind == Kind::Thread) {
            let v = self.sheet_values(cx);
            DRAFT.with(|d| *d.borrow_mut() = (v[0].clone(), v[1].clone()));
        }
        let field = |cx: &mut Context<Self>, placeholder: &str, lines: usize| {
            cx.new(|cx| if lines > 1 { TextInput::multiline(cx, placeholder, lines) } else { TextInput::new(cx, placeholder) })
        };
        let fields = match kind {
            Kind::Thread => vec![field(cx, "Title", 1), field(cx, "What's it about? @mention people or agents", 8)],
            Kind::Channel => vec![field(cx, "Name, e.g. thumbnails", 1), field(cx, "Topic: what it's for (optional)", 1)],
            Kind::Dm => vec![field(cx, "Name or @handle", 1)],
        };
        let channel = match kind {
            Kind::Thread => self.sheet_channel(),
            _ => None,
        };
        if kind == Kind::Thread {
            let (title, text) = DRAFT.with(|d| d.borrow().clone());
            fields[0].update(cx, |f, cx| f.set_text(&title, cx));
            fields[1].update(cx, |f, cx| f.set_text(&text, cx));
        }
        if kind == Kind::Dm {
            // what's typed picks the first again (Swift's onChange of the query)
            cx.subscribe(&fields[0], |r: &mut Root, _, _: &Changed, cx| {
                if let Some(s) = r.sheet.as_mut() {
                    s.picked = None;
                }
                cx.notify();
            })
            .detach();
        }
        window.focus(&fields[0].focus_handle(cx));
        self.jump = None;
        self.refs = None;
        self.status.clear();
        self.sheet = Some(Sheet { kind, channel, fields, at: 0, picked: None, error: None, typing, deferred: None });
        cx.notify();
        true
    }

    /// Where New Thread posts: the open channel (a DM too), else the first channel that isn't a DM (Swift's
    /// `currentChannel`).
    fn sheet_channel(&self) -> Option<String> {
        if let Place::Channel(id) = &self.place {
            return Some(id.clone());
        }
        self.board.borrow().channels().iter().find(|c| !next_board::is_dm(c)).map(|c| c.id.clone())
    }

    /// What's in the sheet's fields now.
    pub fn sheet_values(&self, cx: &gpui::App) -> Vec<String> {
        self.sheet.as_ref().map(|s| s.fields.iter().map(|f| f.read(cx).value().to_string()).collect()).unwrap_or_default()
    }

    /// New DM's rows for what's typed.
    pub fn sheet_people(&self, cx: &gpui::App) -> Vec<Member> {
        let Some(s) = self.sheet.as_ref().filter(|s| s.kind == Kind::Dm) else { return vec![] };
        let b = self.board.borrow();
        people(&b.members(), &b.me(), s.fields[0].read(cx).value())
    }

    /// New DM's row picked: the one ↑↓ went to, else the first.
    pub fn sheet_picked(&self, cx: &gpui::App) -> Option<Member> {
        let list = self.sheet_people(cx);
        let picked = self.sheet.as_ref().and_then(|s| s.picked.clone());
        picked.and_then(|h| list.iter().find(|m| m.handle == h).cloned()).or_else(|| list.first().cloned())
    }

    /// Whether Post or Create would go now (Swift's canPost, and Create's disabled while the name is blank).
    pub fn sheet_can_go(&self, cx: &gpui::App) -> bool {
        let Some(s) = &self.sheet else { return false };
        let v = self.sheet_values(cx);
        match s.kind {
            Kind::Thread => s.channel.is_some() && !v[0].trim().is_empty(),
            Kind::Channel => !v[0].trim().is_empty(),
            Kind::Dm => self.sheet_picked(cx).is_some(),
        }
    }

    /// Puts the sheet away; the keys go back where they were (the reply box, if it had them). New Thread's words are
    /// kept for the next ⌘N.
    pub fn close_sheet(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let values = self.sheet_values(cx);
        let Some(s) = self.sheet.take() else { return };
        if s.kind == Kind::Thread {
            DRAFT.with(|d| *d.borrow_mut() = (values[0].clone(), values[1].clone()));
        }
        if s.typing {
            self.reply.update(cx, |b, cx| b.focus(cx));
        } else {
            window.focus(&self.focus);
        }
        cx.notify();
    }

    /// The keys to field `at`.
    fn sheet_field(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(s) = self.sheet.as_mut() else { return };
        let Some(f) = s.fields.get(at).cloned() else { return };
        s.at = at;
        window.focus(&f.focus_handle(cx));
        cx.notify();
    }

    /// Post, Create, or New DM's Return: sends it and waits for core's answer. Made: the sheet closes and what it made
    /// opens (a thread in its channel, a channel or a DM with its list). Refused: the sheet stays, with core's words.
    pub fn sheet_go(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.sheet_can_go(cx) {
            return;
        }
        let Some(s) = &self.sheet else { return };
        let (kind, channel) = (s.kind, s.channel.clone());
        let v = self.sheet_values(cx);
        let made = match kind {
            Kind::Thread => {
                let channel = channel.unwrap_or_default();
                let made = self.board.borrow_mut().start_thread(&channel, v[0].trim(), v[1].trim());
                made.map(|t| (channel, Some(t.id)))
            }
            Kind::Channel => {
                let topic = Some(v[1].as_str()).filter(|t| !t.is_empty());
                let made = self.board.borrow_mut().create_channel(&v[0], topic);
                made.map(|c| (c.id, None))
            }
            Kind::Dm => {
                let handle = self.sheet_picked(cx).map(|m| m.handle).unwrap_or_default();
                let made = self.board.borrow_mut().open_dm(&handle);
                made.map(|c| (c.id, None))
            }
        };
        match made {
            Ok((channel, thread)) => {
                if kind == Kind::Thread {
                    DRAFT.with(|d| *d.borrow_mut() = Default::default());
                }
                self.sheet = None;
                window.focus(&self.focus);
                self.refresh_rows();
                match thread {
                    Some(t) if self.open_thread_found(&t) => self.area = Area::Thread,
                    _ => {
                        self.open_channel_by_id(&channel);
                        self.area = Area::List;
                    }
                }
            }
            Err(why) => {
                if let Some(s) = self.sheet.as_mut() {
                    s.error = Some(why);
                }
            }
        }
        cx.notify();
    }

    /// New DM's ↑↓: the next (1) or previous (-1) person in the list, from the one picked (Swift's `move`).
    fn sheet_move(&mut self, by: i32, cx: &mut Context<Self>) {
        let list: Vec<String> = self.sheet_people(cx).into_iter().map(|m| m.handle).collect();
        let here = self.sheet_picked(cx).and_then(|m| list.iter().position(|h| *h == m.handle));
        let Some(s) = self.sheet.as_mut() else { return };
        if list.is_empty() {
            return;
        }
        let to = (here.unwrap_or(0) as i32 + by).clamp(0, list.len() as i32 - 1) as usize;
        s.picked = Some(list[to].clone());
        cx.notify();
    }

    /// A key while a sheet is up: Some(true) it's the sheet's, Some(false) it goes on to the field with the keys (what
    /// you type, the editing keys, ⌘Q), and nothing under the sheet acts on it.
    pub(super) fn sheet_key(&mut self, ks: &gpui::Keystroke, window: &mut Window, cx: &mut Context<Self>) -> Option<bool> {
        let s = self.sheet.as_ref()?;
        let (kind, at, n) = (s.kind, s.at, s.fields.len());
        let field = s.fields.get(at).cloned()?;
        // Return and Esc belong to the input method while it composes
        if field.read(cx).is_composing() {
            return Some(false);
        }
        let m = &ks.modifiers;
        let plain = m.number_of_modifiers() == 0;
        let shift = m.shift && m.number_of_modifiers() == 1;
        let cmd = m.platform && m.number_of_modifiers() == 1;
        match ks.key.as_str() {
            "escape" if plain => self.close_sheet(window, cx),
            "tab" if plain => self.sheet_field((at + 1) % n, window, cx),
            "tab" if shift => self.sheet_field((at + n - 1) % n, window, cx),
            "enter" if cmd && kind == Kind::Thread => self.sheet_go(window, cx),
            "enter" if plain => match (kind, at) {
                (Kind::Thread, 0) => self.sheet_field(1, window, cx),
                (Kind::Thread, _) => {
                    let sel = field.read(cx).selection();
                    field.update(cx, |f, cx| f.replace_range(sel, "\n", cx));
                }
                _ => self.sheet_go(window, cx),
            },
            "down" if plain && kind == Kind::Dm => self.sheet_move(1, cx),
            "up" if plain && kind == Kind::Dm => self.sheet_move(-1, cx),
            k if m.platform => return Some(!(cmd && (editing(k) || k == "q")) && !(m.shift && m.platform && m.number_of_modifiers() == 2 && k == "z")),
            _ if m.control => return Some(true),
            _ => return Some(false),
        }
        Some(true)
    }

    /// Done on the next frame: a click from the tree.
    pub(super) fn sheet_deferred(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(d) = self.sheet.as_mut().and_then(|s| s.deferred.take()) else { return };
        match d {
            Deferred::Go => self.sheet_go(window, cx),
            Deferred::Cancel => self.close_sheet(window, cx),
            Deferred::Open(handle) => {
                if let Some(s) = self.sheet.as_mut() {
                    s.picked = Some(handle);
                }
                self.sheet_go(window, cx);
            }
            Deferred::Field(at) => self.sheet_field(at, window, cx),
        }
    }

    /// The sheet over the window, while it's up.
    pub(super) fn sheet_element(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let s = self.sheet.as_ref()?;
        let p = palette(cx).clone();
        let can = self.sheet_can_go(cx);
        let label = |text: String| div().text_xs().text_color(p.dim).child(text);
        let boxed = |id: u64, f: &Entity<TextInput>, on: bool| {
            div()
                .relative()
                .px_2()
                .py(rems(0.35))
                .rounded_md()
                .border_1()
                .border_color(if on { p.accent } else { p.edge })
                .bg(p.surface)
                .child(track(&self.rects, id))
                .child(f.clone())
        };
        let button = |id: &'static str, node: u64, text: &str, on: bool| {
            div()
                .id(id)
                .relative()
                .px_3()
                .py_1()
                .rounded_md()
                .border_1()
                .border_color(p.edge)
                .when(on, |d| d.cursor_pointer().text_color(p.accent))
                .when(!on, |d| d.text_color(p.dim))
                .child(track(&self.rects, node))
                .child(text.to_string())
        };
        let mut body = div().flex().flex_col().gap_2().p_4();
        body = body.child(div().text_size(rems(1.1)).font_weight(gpui::FontWeight::SEMIBOLD).child(s.kind.title()));
        match s.kind {
            Kind::Thread => {
                let place = s.channel.as_ref().and_then(|id| self.board.borrow().channels().into_iter().find(|c| &c.id == id));
                let place = match place {
                    Some(c) if next_board::is_dm(&c) => format!("Post in the DM with {}", next_board::title(&c)),
                    Some(c) => format!("Post in #{}", next_board::title(&c)),
                    None => "No channel to post in".to_string(),
                };
                body = body
                    .child(div().relative().child(track(&self.rects, A_SHEET_WHERE)).child(label(place)))
                    .child(boxed(A_SHEET_FIELD0, &s.fields[0], s.at == 0))
                    .child(div().min_h(rems(7.)).flex().flex_col().child(boxed(A_SHEET_FIELD0 + 1, &s.fields[1], s.at == 1)))
                    .child(div().relative().child(track(&self.rects, A_SHEET_NOTE)).child(label("Files can't be attached here yet: post, then add them in the thread".into())));
            }
            Kind::Channel => {
                body = body
                    .child(label("Name".into()))
                    .child(boxed(A_SHEET_FIELD0, &s.fields[0], s.at == 0))
                    .child(label("Topic".into()))
                    .child(boxed(A_SHEET_FIELD0 + 1, &s.fields[1], s.at == 1));
            }
            Kind::Dm => {
                let list = self.sheet_people(cx);
                let picked = self.sheet_picked(cx).map(|m| m.handle);
                let mut rows = div().id("sheet-rows").flex().flex_col().gap(rems(0.1)).max_h(rems(20.)).min_h(rems(12.)).overflow_y_scroll();
                let first_robot = list.iter().position(is_robot);
                for (pos, m) in list.iter().enumerate().take(ROWS) {
                    if Some(pos) == first_robot {
                        rows = rows.child(div().relative().pt_2().child(track(&self.rects, A_SHEET_ROBOTS)).child(label("Robots".into())));
                    }
                    let on = picked.as_deref() == Some(m.handle.as_str());
                    let handle = m.handle.clone();
                    let detail = m.description.clone().filter(|d| !d.is_empty()).unwrap_or_else(|| format!("@{}", m.handle));
                    rows = rows.child(
                        div()
                            .id(("sheet-row", pos))
                            .relative()
                            .flex()
                            .flex_col()
                            .px_2()
                            .py_1()
                            .rounded_md()
                            .cursor_pointer()
                            .when(on, |d| d.bg(p.surface).border_1().border_color(p.accent))
                            .child(track(&self.rects, A_SHEET_ROW0 + pos as u64))
                            .child(div().overflow_hidden().whitespace_nowrap().child(m.name.clone()))
                            .child(div().text_xs().text_color(p.dim).overflow_hidden().whitespace_nowrap().child(detail))
                            .on_click(cx.listener(move |r, _, window, cx| {
                                if let Some(s) = r.sheet.as_mut() {
                                    s.picked = Some(handle.clone());
                                }
                                r.sheet_go(window, cx);
                            })),
                    );
                }
                if list.is_empty() {
                    rows = rows.child(div().p_3().text_color(p.dim).child("Nobody matches"));
                }
                body = body.child(boxed(A_SHEET_FIELD0, &s.fields[0], true)).child(rows);
            }
        }
        if let Some(e) = &s.error {
            body = body.child(div().relative().text_color(p.alert).child(track(&self.rects, A_SHEET_ERROR)).child(format!("⚠ {e}")));
        }
        let go = match s.kind {
            Kind::Thread => Some("Post"),
            Kind::Channel => Some("Create"),
            Kind::Dm => None,
        };
        let hint = match s.kind {
            Kind::Thread => "⇥ next field · ⌘↵ post · esc cancel",
            Kind::Channel => "⇥ next field · ↵ create · esc cancel",
            Kind::Dm => "↑↓ move · ↵ open · esc cancel",
        };
        let buttons = div()
            .flex()
            .items_center()
            .gap_2()
            .child(div().flex_1().text_xs().text_color(p.dim).child(hint))
            .child(button("sheet-cancel", A_SHEET_CANCEL, "Cancel", true).on_click(cx.listener(|r, _, window, cx| r.close_sheet(window, cx))))
            .when_some(go, |d, go| d.child(button("sheet-go", A_SHEET_GO, go, can).on_click(cx.listener(|r, _, window, cx| r.sheet_go(window, cx)))));
        let sheet = div()
            .relative()
            .w(rems(if s.kind == Kind::Thread { 36. } else { 28. }))
            .mt(rems(4.))
            .flex()
            .flex_col()
            .rounded_lg()
            .border_1()
            .border_color(p.edge)
            .bg(p.top)
            .shadow_lg()
            .child(track(&self.rects, A_SHEET))
            .child(body.child(buttons));
        // modal, as Swift's sheets are: a click beside it reaches nothing under it
        Some(div().id("sheet-backdrop").absolute().top_0().left_0().size_full().occlude().flex().justify_center().child(sheet).into_any_element())
    }

    /// The sheet's nodes, while it's up: a dialog, its fields (the one with the keys has the focus), core's refusal,
    /// its buttons, New DM's rows.
    pub(super) fn sheet_nodes(&self, nodes: &mut Vec<(NodeId, Node)>, cx: &gpui::App) -> Option<(NodeId, NodeId)> {
        let s = self.sheet.as_ref()?;
        let rects = self.rects.borrow();
        let mut kids = vec![];
        let mut add = |id: u64, mut n: Node, nodes: &mut Vec<(NodeId, Node)>| {
            if let Some(b) = rects.get(&id) {
                n.set_bounds(next_ui::arect(*b));
            }
            nodes.push((NodeId(id), n));
            kids.push(NodeId(id));
        };
        let names: &[&str] = match s.kind {
            Kind::Thread => &["Title", "Text"],
            Kind::Channel => &["Name", "Topic"],
            Kind::Dm => &["Name or @handle"],
        };
        let values = self.sheet_values(cx);
        if s.kind == Kind::Thread {
            let mut n = Node::new(Role::Label);
            n.set_label(match &s.channel {
                Some(id) => format!("Post in {}", self.board.borrow().channels().iter().find(|c| &c.id == id).map(next_board::title).unwrap_or_default()),
                None => "No channel to post in".into(),
            });
            add(A_SHEET_WHERE, n, nodes);
        }
        for (i, name) in names.iter().enumerate() {
            let mut n = Node::new(if s.kind == Kind::Thread && i == 1 { Role::MultilineTextInput } else { Role::TextInput });
            n.set_label(*name);
            n.set_value(values.get(i).cloned().unwrap_or_default());
            n.add_action(A11yAction::SetValue);
            n.add_action(A11yAction::Focus);
            add(A_SHEET_FIELD0 + i as u64, n, nodes);
        }
        if s.kind == Kind::Thread {
            let mut n = Node::new(Role::Label);
            n.set_label("Files can't be attached here yet");
            add(A_SHEET_NOTE, n, nodes);
        }
        if s.kind == Kind::Dm {
            let picked = self.sheet_picked(cx).map(|m| m.handle);
            for (pos, m) in self.sheet_people(cx).into_iter().enumerate().take(ROWS) {
                let id = A_SHEET_ROW0 + pos as u64;
                if !rects.contains_key(&id) {
                    continue;
                }
                let mut row = Node::new(Role::ListItem);
                row.set_label(format!("{}, @{}{}", m.name, m.handle, if is_robot(&m) { ", robot" } else { "" }));
                row.set_selected(picked.as_deref() == Some(m.handle.as_str()));
                row.add_action(A11yAction::Click);
                add(id, row, nodes);
            }
        }
        if let Some(e) = &s.error {
            let mut n = Node::new(Role::Label);
            n.set_label(e.clone());
            add(A_SHEET_ERROR, n, nodes);
        }
        let mut cancel = Node::new(Role::Button);
        cancel.set_label("Cancel");
        cancel.add_action(A11yAction::Click);
        add(A_SHEET_CANCEL, cancel, nodes);
        if s.kind != Kind::Dm {
            let mut go = Node::new(Role::Button);
            go.set_label(if s.kind == Kind::Thread { "Post" } else { "Create" });
            if self.sheet_can_go(cx) {
                go.add_action(A11yAction::Click);
            } else {
                go.set_disabled();
            }
            add(A_SHEET_GO, go, nodes);
        }
        let mut dialog = Node::new(Role::Dialog);
        dialog.set_label(s.kind.title());
        dialog.set_author_id("new-sheet");
        if let Some(b) = rects.get(&A_SHEET) {
            dialog.set_bounds(next_ui::arect(*b));
        }
        dialog.set_children(kids);
        nodes.push((NodeId(A_SHEET), dialog));
        Some((NodeId(A_SHEET), NodeId(A_SHEET_FIELD0 + s.at as u64)))
    }

    /// An action from the tree on the sheet's nodes: true if it was one. A field's value is set at once; what moves the
    /// keys (a click, a field's focus) waits for the window.
    pub(super) fn sheet_act(&mut self, req: &ActionRequest, cx: &mut Context<Self>) -> bool {
        let id = req.target_node.0;
        let Some(s) = self.sheet.as_mut() else { return false };
        if !(A_SHEET..A_SHEET_END).contains(&id) {
            return false;
        }
        let field = (id >= A_SHEET_FIELD0).then(|| (id - A_SHEET_FIELD0) as usize).filter(|i| *i < s.fields.len());
        match (req.action, field) {
            (A11yAction::SetValue, Some(i)) => {
                let Some(ActionData::Value(v)) = &req.data else { return false };
                let (f, v) = (s.fields[i].clone(), v.to_string());
                let len = f.read(cx).value().len();
                f.update(cx, |t, cx| t.replace_range(0..len, &v, cx));
            }
            (A11yAction::Focus, Some(i)) => s.deferred = Some(Deferred::Field(i)),
            (A11yAction::Click, _) if id == A_SHEET_CANCEL => s.deferred = Some(Deferred::Cancel),
            (A11yAction::Click, _) if id == A_SHEET_GO => s.deferred = Some(Deferred::Go),
            (A11yAction::Click, _) if id >= A_SHEET_ROW0 => {
                let list = self.sheet_people(cx);
                let Some(m) = list.get((id - A_SHEET_ROW0) as usize) else { return false };
                let handle = m.handle.clone();
                if let Some(s) = self.sheet.as_mut() {
                    s.deferred = Some(Deferred::Open(handle));
                }
            }
            _ => return false,
        }
        cx.notify();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{TestAppContext, VisualTestContext};
    use next_board::Board as _;
    use next_theme::settings::Settings;

    type Fixture = std::rc::Rc<std::cell::RefCell<next_board::FixtureBoard>>;

    /// The window over the fixture with its key monitor, as main.rs opens it, the keys in the sidebar.
    fn window(cx: &mut TestAppContext, f: impl FnOnce(&mut next_board::FixtureBoard)) -> (Entity<Root>, &mut VisualTestContext, Fixture) {
        cx.update(|cx| {
            next_theme::install(cx, "night");
            next_ui::text_input::bind_keys(cx);
        });
        let mut b = next_board::FixtureBoard::new();
        f(&mut b);
        let fixture: Fixture = std::rc::Rc::new(std::cell::RefCell::new(b));
        let board: next_board::SharedBoard = fixture.clone();
        let (root, cx) = cx.add_window_view(|window, cx| {
            next_ui::a11y::attach_untethered(window, cx, "Pointman Next");
            Root::new(board, Settings::default(), window, cx)
        });
        cx.update(|window, cx| {
            next_ui::a11y::add_screen(cx, &root);
            window.focus(&root.read(cx).focus);
            crate::monitor_keys(root.clone(), window.window_handle().window_id(), cx).detach();
        });
        draw(cx);
        (root, cx, fixture)
    }

    fn draw(cx: &mut VisualTestContext) {
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear());
        cx.run_until_parked();
    }

    fn press(cx: &mut VisualTestContext, keys: &str) {
        cx.simulate_keystrokes(keys);
        draw(cx);
    }

    fn typed(cx: &mut VisualTestContext, text: &str) {
        cx.simulate_input(text);
        draw(cx);
    }

    fn values(root: &Entity<Root>, cx: &mut VisualTestContext) -> Vec<String> {
        cx.update(|_, cx| root.read(cx).sheet_values(cx))
    }

    fn kind(root: &Entity<Root>, cx: &mut VisualTestContext) -> Option<Kind> {
        root.read_with(cx, |r, _| r.sheet.as_ref().map(|s| s.kind))
    }

    fn error(root: &Entity<Root>, cx: &mut VisualTestContext) -> Option<String> {
        root.read_with(cx, |r, _| r.sheet.as_ref().and_then(|s| s.error.clone()))
    }

    /// The tree's node `id` (its label, value), and whether it has the tree's focus.
    fn node(cx: &mut VisualTestContext, id: u64) -> Option<(String, String, bool)> {
        cx.update(|window, cx| {
            let focus = next_ui::a11y::focused(cx, window);
            next_ui::a11y::nodes(cx, window.window_handle().window_id())
                .into_iter()
                .find(|(n, _)| n.0 == id)
                .map(|(n, node)| (node.label().unwrap_or_default().to_string(), node.value().unwrap_or_default().to_string(), focus == n))
        })
    }

    fn open_thread(root: &Entity<Root>, cx: &mut VisualTestContext) -> Option<String> {
        root.read_with(cx, |r, _| r.current_thread())
    }

    #[test]
    fn new_dm_lists_everyone_but_you_people_and_agents_then_robots() {
        let b = next_board::fixture();
        let b = b.borrow();
        let handles = |q: &str| people(&b.members(), &b.me(), q).into_iter().map(|m| m.handle).collect::<Vec<_>>();
        let all = handles("");
        assert!(!all.contains(&"james".to_string()), "not you: {all:?}");
        assert_eq!(&all[all.len() - 2..], ["spacesheep", "board"], "robots last: {all:?}");
        assert_eq!(handles("@vel29"), ["vel29-reply", "vel29-posts"], "by handle, an @ or not");
        assert_eq!(handles("Briggs"), ["james-briggs"], "by name, any case");
        assert!(handles("zzz").is_empty());
    }

    #[gpui::test]
    fn new_thread_by_its_keys_posts_in_the_open_channel_and_opens_it(cx: &mut TestAppContext) {
        let (root, cx, fixture) = window(cx, |_| {});
        root.update(cx, |r, _| {
            r.open_place(Place::Channel("ch_3".into()));
            r.area = Area::List;
        });
        draw(cx);
        let before = fixture.borrow().threads("ch_3").len();
        press(cx, "cmd-n");
        assert_eq!(kind(&root, cx), Some(Kind::Thread), "⌘N");
        assert_eq!(root.read_with(cx, |r, _| r.sheet.as_ref().unwrap().channel.clone()).as_deref(), Some("ch_3"), "the open channel");
        let (label, _, focused) = node(cx, A_SHEET_FIELD0).expect("the title's node");
        assert!(label == "Title" && focused, "the keys in the title");
        assert_eq!(node(cx, A_SHEET_WHERE).map(|n| n.0).as_deref(), Some("Post in pm-pointman"));
        assert!(node(cx, A_SHEET_NOTE).is_some_and(|n| n.0.contains("Files")), "it says files can't go yet");
        // ⌘↩ does nothing without a title
        press(cx, "cmd-enter");
        assert_eq!(kind(&root, cx), Some(Kind::Thread));
        typed(cx, "Launch plan");
        // Tab to the text, Return breaks its line, ⇧Tab back, Return in the title goes to the text
        press(cx, "tab");
        assert!(node(cx, A_SHEET_FIELD0 + 1).unwrap().2, "Tab: the text");
        typed(cx, "Who's on it?");
        press(cx, "enter");
        typed(cx, "Me.");
        press(cx, "shift-tab");
        assert!(node(cx, A_SHEET_FIELD0).unwrap().2, "⇧Tab: the title");
        press(cx, "enter");
        assert!(node(cx, A_SHEET_FIELD0 + 1).unwrap().2, "Return in the title: the text");
        assert_eq!(values(&root, cx), ["Launch plan", "Who's on it?\nMe."]);
        // j is typed, not the list's
        typed(cx, "j");
        assert_eq!(values(&root, cx)[1], "Who's on it?\nMe.j");
        press(cx, "backspace");
        press(cx, "cmd-enter");
        assert_eq!(kind(&root, cx), None, "posted: the sheet closes");
        let list = fixture.borrow().threads("ch_3");
        assert_eq!(list.len(), before + 1);
        let made = list[0].clone();
        assert_eq!(made.title, "Launch plan");
        assert_eq!(next_board::post_text(&fixture.borrow().posts(&made.id)[0]), "Who's on it?\nMe.");
        assert_eq!(open_thread(&root, cx).as_deref(), Some(made.id.as_str()), "and it opens");
        root.read_with(cx, |r, _| assert_eq!((r.place.clone(), r.area), (Place::Channel("ch_3".into()), Area::Thread)));
        // the draft went with it
        press(cx, "cmd-n");
        assert_eq!(values(&root, cx), ["", ""]);
    }

    #[gpui::test]
    fn new_thread_refused_keeps_the_words_and_says_why_and_esc_keeps_them_for_next_time(cx: &mut TestAppContext) {
        let (root, cx, fixture) = window(cx, |b| b.create_refuse = Some("This device is offline.".into()));
        // not in a channel: the first that isn't a DM
        press(cx, "cmd-n");
        assert_eq!(root.read_with(cx, |r, _| r.sheet.as_ref().unwrap().channel.clone()).as_deref(), Some("ch_2"));
        typed(cx, "Plan");
        press(cx, "tab");
        typed(cx, "Words");
        press(cx, "cmd-enter");
        assert_eq!(kind(&root, cx), Some(Kind::Thread), "still up");
        assert_eq!(error(&root, cx).as_deref(), Some("This device is offline."));
        assert_eq!(node(cx, A_SHEET_ERROR).map(|n| n.0).as_deref(), Some("This device is offline."), "in the tree too");
        assert_eq!(values(&root, cx), ["Plan", "Words"], "your words kept");
        assert!(node(cx, A_SHEET_FIELD0 + 1).unwrap().2, "the keys where they were");
        // Esc puts it away, the keys back in the sidebar; ⌘N has the words again
        press(cx, "escape");
        assert_eq!(kind(&root, cx), None);
        assert!(cx.update(|window, cx| root.read(cx).focus.is_focused(window)), "the window's keys again");
        press(cx, "cmd-n");
        assert_eq!(values(&root, cx), ["Plan", "Words"], "kept for next time");
        fixture.borrow_mut().create_refuse = None;
        press(cx, "cmd-enter");
        assert_eq!(kind(&root, cx), None, "posted once core takes it");
        assert_eq!(fixture.borrow().threads("ch_2")[0].title, "Plan");
    }

    #[gpui::test]
    fn new_channel_creates_with_return_and_opens_it_and_a_taken_name_stays_with_cores_words(cx: &mut TestAppContext) {
        let (root, cx, fixture) = window(cx, |_| {});
        press(cx, "alt-cmd-n");
        assert_eq!(kind(&root, cx), Some(Kind::Channel), "⌥⌘N");
        assert!(node(cx, A_SHEET_FIELD0).unwrap().2, "the keys in Name");
        // Return does nothing while the name is blank
        press(cx, "enter");
        assert_eq!((kind(&root, cx), error(&root, cx)), (Some(Kind::Channel), None));
        typed(cx, "General");
        press(cx, "tab");
        assert!(node(cx, A_SHEET_FIELD0 + 1).unwrap().2, "Tab: Topic");
        typed(cx, "Everyone");
        let n = fixture.borrow().channels().len();
        press(cx, "enter");
        assert_eq!(error(&root, cx).as_deref(), Some("#general already exists"), "core's words");
        assert_eq!(values(&root, cx), ["General", "Everyone"], "kept");
        assert_eq!(fixture.borrow().channels().len(), n);
        // a free name
        press(cx, "shift-tab");
        press(cx, "cmd-a");
        typed(cx, "Look Dev");
        assert_eq!(values(&root, cx)[0], "Look Dev", "⌘A went to the field");
        press(cx, "enter");
        assert_eq!(kind(&root, cx), None, "made: the sheet closes");
        let made = fixture.borrow().channels().into_iter().find(|c| c.name.as_deref() == Some("look-dev")).expect("made");
        assert_eq!(made.topic.as_deref(), Some("Everyone"));
        root.read_with(cx, |r, _| {
            assert_eq!((r.place.clone(), r.area), (Place::Channel(made.id.clone()), Area::List), "and it opens");
            assert!(r.rows.iter().any(|row| row.place() == Some(&Place::Channel(made.id.clone()))), "in the sidebar");
        });
    }

    #[gpui::test]
    fn new_dm_narrows_picks_by_arrows_and_opens_the_dm(cx: &mut TestAppContext) {
        let (root, cx, fixture) = window(cx, |_| {});
        press(cx, "shift-cmd-n");
        assert_eq!(kind(&root, cx), Some(Kind::Dm), "⇧⌘N");
        let picked = |root: &Entity<Root>, cx: &mut VisualTestContext| cx.update(|_, cx| root.read(cx).sheet_picked(cx).map(|m| m.handle));
        assert_eq!(picked(&root, cx).as_deref(), Some("james-briggs"), "the first");
        press(cx, "down");
        press(cx, "down");
        assert_eq!(picked(&root, cx).as_deref(), Some("vel29-reply"));
        press(cx, "up");
        assert_eq!(picked(&root, cx).as_deref(), Some("velocity"));
        // the tree has the rows, the picked one selected
        let row = cx.update(|window, cx| {
            next_ui::a11y::nodes(cx, window.window_handle().window_id())
                .into_iter()
                .find(|(id, n)| (A_SHEET_ROW0..A_SHEET_END).contains(&id.0) && n.is_selected() == Some(true))
                .map(|(_, n)| n.label().unwrap_or_default().to_string())
        });
        assert_eq!(row.as_deref(), Some("Velocity, @velocity"));
        // typing narrows and picks the first again
        typed(cx, "@air");
        assert_eq!(picked(&root, cx).as_deref(), Some("airlane"));
        let n = fixture.borrow().channels().len();
        press(cx, "enter");
        assert_eq!(kind(&root, cx), None, "opened");
        assert_eq!(fixture.borrow().channels().len(), n, "the DM you had");
        root.read_with(cx, |r, _| assert_eq!((r.place.clone(), r.area), (Place::Channel("ch_11".into()), Area::List)));
        // someone you've no DM with: a new one
        press(cx, "shift-cmd-n");
        typed(cx, "vel23");
        press(cx, "enter");
        let dm = fixture.borrow().channels().last().cloned().unwrap();
        assert_eq!(next_board::title(&dm), "vel23");
        root.read_with(cx, |r, _| assert_eq!(r.place, Place::Channel(dm.id.clone())));
    }

    #[gpui::test]
    fn new_dm_refused_stays_with_what_you_typed_and_the_error(cx: &mut TestAppContext) {
        let (root, cx, _fixture) = window(cx, |b| b.create_refuse = Some("core: 503 down".into()));
        press(cx, "shift-cmd-n");
        typed(cx, "air");
        press(cx, "enter");
        assert_eq!(kind(&root, cx), Some(Kind::Dm));
        assert_eq!(error(&root, cx).as_deref(), Some("core: 503 down"));
        assert_eq!(values(&root, cx), ["air"]);
        // ⌘K doesn't open under it: the sheet is modal
        press(cx, "cmd-k");
        root.read_with(cx, |r, _| assert!(r.jump.is_none() && r.sheet.is_some()));
        press(cx, "escape");
        assert_eq!(kind(&root, cx), None);
    }

    #[gpui::test]
    fn the_trees_buttons_and_rows_work_the_sheet(cx: &mut TestAppContext) {
        let (root, cx, fixture) = window(cx, |_| {});
        let act = |root: &Entity<Root>, cx: &mut VisualTestContext, id: u64, action: A11yAction, data: Option<ActionData>| {
            let req = ActionRequest { action, target_tree: next_ui::accesskit::TreeId::ROOT, target_node: NodeId(id), data };
            cx.update(|_, cx| root.update(cx, |r, cx| r.sheet_act(&req, cx)))
        };
        press(cx, "alt-cmd-n");
        assert!(act(&root, cx, A_SHEET_FIELD0, A11yAction::SetValue, Some(ActionData::Value("ideas".into()))));
        assert_eq!(values(&root, cx)[0], "ideas");
        assert!(act(&root, cx, A_SHEET_GO, A11yAction::Click, None));
        draw(cx);
        assert_eq!(kind(&root, cx), None, "Create, from the tree");
        assert!(fixture.borrow().channels().iter().any(|c| c.name.as_deref() == Some("ideas")));
        press(cx, "shift-cmd-n");
        assert!(act(&root, cx, A_SHEET_ROW0 + 1, A11yAction::Click, None), "a row");
        draw(cx);
        root.read_with(cx, |r, _| assert!(r.sheet.is_none() && matches!(&r.place, Place::Channel(_))));
        press(cx, "cmd-n");
        assert!(act(&root, cx, A_SHEET_CANCEL, A11yAction::Click, None));
        draw(cx);
        assert_eq!(kind(&root, cx), None, "Cancel");
    }
}
