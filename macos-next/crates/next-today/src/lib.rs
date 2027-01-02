//! Today (VEL-48; docs/dev/today.md): the first thing the app shows. Core's sections in your order (app.today.sections),
//! drawn by the blocks every pane uses (next-panes): the summary (its counts, a ring for Nodes), what's waiting on you,
//! your todos and what got done today. The todos are Today's own checklist, as the Swift app's PaneChecklist: add, tick, edit, move and delete, by
//! keys and by mouse. Each change shows at once and goes to core in order (`Board::today_input`), one at a time, as the
//! Swift app's TodayStore sends them; core's answer takes its place, and a refusal puts the list back and says why
//! under it. Your todos' history (⇧⌘Y) is a sheet over Today: the days beside the day picked, ↑↓ or ←→ through them,
//! Esc back (TodoHistory.swift).
//!
//! Swift: ios/MessageBoard/Support/Today.swift, ios/MessageBoard/Today/*.swift. Node ids 200_000 to 209_999.
//!
//! Keys on a todo, as the Swift app's: Space ticks it, ↩ edits it, ⌘⌫ deletes it, ↑↓ (k j) move through the rows and
//! on to Add a todo, ⌥⌘↑ ⌥⌘↓ move it, ← (h) back to the sidebar. A todo's right-click menu does the same (menu.rs,
//! VEL-104), and dragging one onto another's row puts it there (menu.rs). Not here yet: an extension's section (a pane
//! its node draws: VEL-44), and keeping the page on disk for an offline launch.

use next_actions::hints::Hints;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

use gpui::{
    AnyElement, App, Context, Entity, EventEmitter, FocusHandle, Focusable, FontWeight, IntoElement, KeyDownEvent, Render,
    SharedString, Window, div, prelude::*,
};
use next_actions::Action;
use next_board::pb::{self, input::checklist::Item};
use next_board::today::{self, ListTodosResponse, Today, TodayInput, TodoDay};
use next_board::{ListLoad, SharedBoard, TodayAnswer};
use next_panes::blocks::{self as pane_blocks, Draw};
use next_panes::content::{self, Line};
use next_panes::inputs::{InputDraw, PaneState};
use next_posts::PostCtx;
use next_posts::ctx::PostEvent;
use next_theme::tokens::{self, Radius, Space, TypeStyle, Typed, pt};
use next_theme::{Palette, icon, palette};
use next_ui::a11y::{self, Fragment, Screen};
use next_ui::accesskit::{self, Action as A11yAction, Node, NodeId, Role};
use next_ui::text_input::{Escaped, Submitted, TextInput};
use next_ui::{LoadFailure, Rects, arect, forget, stale_banner, track};

/// this screen's node ids: 200_000 to 209_999
pub const A_ROOT: u64 = 200_000;
const A_HEADER: u64 = 200_001;
pub const A_REFUSED: u64 = 200_002;
/// "Nothing's waiting on you."
pub const A_QUIET: u64 = 200_003;
/// the stale banner (Offline, or Couldn't refresh) and its Retry
pub const A_STALE: u64 = 200_004;
pub const A_RETRY: u64 = 200_005;
/// a section's group: + its place (up to 20)
const A_SECTION0: u64 = 200_010;
/// a section's blocks (next-panes' lines): + 30 its place + the block's
const A_BLOCK0: u64 = 200_100;
pub const A_ADD: u64 = 201_000;
pub const A_EDIT: u64 = 201_001;
/// a todo's row: + its place (up to 200)
pub const A_ROW0: u64 = 201_100;
pub const A_HISTORY: u64 = 202_000;
pub const A_HISTORY_DONE: u64 = 202_001;
const A_DAY_PAGE: u64 = 202_002;
/// a day in the history's list: + its place (up to 400)
pub const A_DAY0: u64 = 202_100;
/// a todo on the picked day's page: + its place (up to 400)
const A_HROW0: u64 = 203_000;
const A_END: u64 = 210_000;

/// under the page when every one of core's sections (bar the rings) has nothing in it (Today.swift:372)
pub const QUIET: &str = "Nothing's waiting on you.";

/// the Todos panel's words (MB-1252): with none yet, while they're read, and with Todos not one of Today's sections
pub const NO_TODOS: &str = "Nothing to do. Add a todo and it shows in Today too.";
pub const READING: &str = "Reading your todos…";
pub const HIDDEN: &str = "Todos are turned off in Today. Turn them on in Settings › General › Today's sections.";

/// the todos' section and block (core's names)
pub const TODOS: &str = "todos";
const ROWS: usize = 200;

/// How often an input waiting on core is asked about again.
const POLL: Duration = Duration::from_millis(100);

/// Today's own actions are keys.toml's (today.add_todo, today.history): it adds none.
pub fn actions() -> Vec<Action> {
    vec![]
}

/// What Today asks of the window it's in.
#[derive(Clone, Debug, PartialEq)]
pub enum TodayEvent {
    /// a link tapped (a card, a ring, a todo's own link): the app opens it
    Open(String),
    /// ← (h) on a todo: the keys go back to the sidebar
    Left,
}

/// Where Today's keys are: a todo's row, or the add field.
#[derive(Clone, Debug, PartialEq)]
pub enum At {
    Row(String),
    Add,
}

/// An input core hasn't answered yet, and where it was done.
#[derive(Clone, Debug)]
struct Pending {
    ticket: u64,
    section: String,
    block: String,
    input: TodayInput,
}

/// Core's no to the last input it refused, and where.
#[derive(Clone, Debug, PartialEq)]
pub struct Refusal {
    pub section: String,
    pub block: String,
    pub reason: String,
}

/// The todos' history sheet: the days, the one picked and each day's todos as read.
pub struct History {
    pub days: Vec<TodoDay>,
    pub picked: Option<usize>,
    todos: HashMap<String, ListTodosResponse>,
}

pub struct TodayView {
    board: SharedBoard,
    /// core's page as last read (or answered)
    base: Option<Today>,
    /// inputs core hasn't answered, oldest first
    pending: Vec<Pending>,
    pub refusal: Option<Refusal>,
    pub at: Option<At>,
    /// the todo whose text is being changed
    pub editing: Option<String>,
    add: Entity<TextInput>,
    edit: Entity<TextInput>,
    pub history: Option<History>,
    polling: bool,
    focus: FocusHandle,
    rects: Rects,
    posts: Rc<PostCtx>,
    pane_state: PaneState,
    texts: HashMap<(String, String), (Entity<TextInput>, String)>,
    /// a text box's Esc or Return gave the keys back: the next render gives Today its focus
    keys_back: bool,
    /// dd-tasks (VEL-104): a todo's menu, open where it was right-clicked: its id (menu.rs)
    pub menu: Option<(String, gpui::Point<gpui::Pixels>)>,
    /// its Edit pressed from the tree: the next render starts it (it needs the window)
    edit_wanted: Option<String>,
    /// MB-1252: the Todos panel's: the todos' section alone, with no date or title over it (the panel has its own)
    only_todos: bool,
}

/// The screen, on the board's Today.
pub fn view(board: SharedBoard, cx: &mut App) -> Entity<TodayView> {
    cx.new(|cx| TodayView::new(board, cx))
}

/// MB-1252: your todos alone, the Todos panel's: Today's own checklist, with its keys, menu and history.
pub fn todos_view(board: SharedBoard, cx: &mut App) -> Entity<TodayView> {
    cx.new(|cx| TodayView { only_todos: true, ..TodayView::new(board, cx) })
}

impl EventEmitter<TodayEvent> for TodayView {}

impl TodayView {
    pub fn new(board: SharedBoard, cx: &mut Context<Self>) -> TodayView {
        let add = cx.new(|cx| TextInput::new(cx, "Add a todo"));
        let edit = cx.new(|cx| TextInput::new(cx, ""));
        cx.subscribe(&add, |v: &mut TodayView, _, e: &Submitted, cx| v.add_todo(&e.0, cx)).detach();
        cx.subscribe(&add, |v: &mut TodayView, _, _: &Escaped, cx| {
            v.at = Some(At::Add);
            v.keys_back = true;
            cx.notify();
        })
        .detach();
        cx.subscribe(&edit, |v: &mut TodayView, _, e: &Submitted, cx| v.commit_edit(&e.0, cx)).detach();
        cx.subscribe(&edit, |v: &mut TodayView, _, _: &Escaped, cx| {
            v.editing = None;
            v.keys_back = true;
            cx.notify();
        })
        .detach();
        let mut posts = PostCtx::new(board.clone(), "");
        let me = cx.weak_entity();
        posts.on_event = Rc::new(move |e, cx| {
            let link = match e {
                PostEvent::Open(link) => link,
                // dd-files (VEL-102): a file tile, as its link (the app opens it in its panel, at that version)
                PostEvent::OpenFile { file, version } => file_link(&file, version.as_deref()),
                _ => return,
            };
            let _ = me.update(cx, |_, cx| cx.emit(TodayEvent::Open(link)));
        });
        let me = cx.weak_entity();
        posts.refresh = Rc::new(move |_, cx| {
            let _ = me.update(cx, |_, cx| cx.notify());
        });
        let base = board.borrow().today();
        TodayView {
            board,
            base,
            pending: vec![],
            refusal: None,
            at: None,
            editing: None,
            add,
            edit,
            history: None,
            polling: false,
            focus: cx.focus_handle(),
            rects: Rects::default(),
            posts: Rc::new(posts),
            pane_state: PaneState::default(),
            texts: HashMap::new(),
            keys_back: false,
            menu: None,
            edit_wanted: None,
            only_todos: false,
        }
    }
}

impl TodayView {
    /// Reads Today again from the board, unless inputs are still waiting on core (their answers bring their sections).
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        if self.pending.is_empty() {
            self.base = self.board.borrow().today();
            cx.notify();
        }
    }

    /// Retry on the stale banner (StaleBanner's): the board asks core again, and the page reads what it has.
    pub fn retry(&mut self, cx: &mut Context<Self>) {
        self.board.borrow_mut().refresh();
        self.reload(cx);
        cx.notify();
    }

    /// The page as shown: core's, with each input core hasn't answered done to it.
    pub fn shown(&self) -> Option<Today> {
        let mut page = self.base.clone()?;
        for p in &self.pending {
            let Some(s) = page.sections.iter().find(|s| s.id == p.section).cloned() else { continue };
            let s = match today::checklist(&s, &p.block) {
                Some(c) => today::with_checklist(&s, &p.block, today::applying(c, &p.input)),
                None => without_swiped(&s, &p.block, &p.input),
            };
            page = today::with_section(&page, s);
        }
        Some(page)
    }

    /// What the page draws: core's page as shown (else the rings at nought, while it loads), its sections each drawn only
    /// when it has something to show, and whether core has answered (TodayContent's `sections` and `loaded`).
    pub fn drawn_page(&self) -> (Today, bool) {
        let (mut page, loaded) = match self.shown() {
            Some(p) => (p, true),
            None => (loading_page(), false),
        };
        page.sections.retain(|s| if self.only_todos { s.id == TODOS } else { drawn(s) });
        (page, loaded)
    }

    /// What the page says when it has nothing to show, once core has answered: Today's, or the Todos panel's.
    fn empty_words(&self, page: &Today, loaded: bool) -> Option<&'static str> {
        if !loaded {
            return self.only_todos.then_some(READING).filter(|_| self.board.borrow().today_load() == ListLoad::Loading);
        }
        match self.only_todos {
            true if page.sections.is_empty() => Some(HIDDEN),
            true => is_empty(&page.sections[0].blocks).then_some(NO_TODOS),
            false => quiet(page).then_some(QUIET),
        }
    }

    /// Your todos as shown, open first.
    pub fn todos(&self) -> Vec<Item> {
        self.shown()
            .and_then(|p| p.sections.iter().find(|s| s.id == TODOS).and_then(|s| today::checklist(s, TODOS).cloned()))
            .map(|c| c.items)
            .unwrap_or_default()
    }

    /// whether inputs are waiting on core
    pub fn waiting(&self) -> bool {
        !self.pending.is_empty()
    }

    /// Sends an input to core, shown at once.
    pub fn send(&mut self, section: &str, block: &str, input: TodayInput, cx: &mut Context<Self>) {
        self.refusal = None;
        let sent = self.board.borrow_mut().today_input(section, block, input.clone());
        match sent {
            Ok(ticket) => self.pending.push(Pending { ticket, section: section.into(), block: block.into(), input }),
            Err(reason) => self.refusal = Some(Refusal { section: section.into(), block: block.into(), reason }),
        }
        self.settle(cx);
        cx.notify();
    }

    /// Takes core's answers, oldest first: a section takes its input's place, a refusal drops it and says why. One still
    /// waiting stops the rest (they're answered in order) and is asked about again soon.
    fn settle(&mut self, cx: &mut Context<Self>) -> bool {
        while let Some(p) = self.pending.first().cloned() {
            let answer = self.board.borrow().today_answer(p.ticket);
            match answer {
                Some(TodayAnswer::Waiting) => break,
                Some(TodayAnswer::Taken(s)) => {
                    self.pending.remove(0);
                    if let Some(base) = &self.base {
                        self.base = Some(today::with_section(base, s));
                    }
                }
                Some(TodayAnswer::Refused(reason)) => {
                    self.pending.remove(0);
                    self.refusal = Some(Refusal { section: p.section, block: p.block, reason });
                }
                None => {
                    self.pending.remove(0);
                }
            }
        }
        // a row the keys were on that's gone (deleted, or core put it back): the nearest one
        if let Some(At::Row(id)) = &self.at
            && !self.todos().iter().any(|i| &i.id == id)
        {
            self.at = self.todos().first().map(|i| At::Row(i.id.clone())).or(Some(At::Add));
        }
        let more = !self.pending.is_empty();
        if more && !self.polling {
            self.polling = true;
            cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(POLL).await;
                    let more = this
                        .update(cx, |v, cx| {
                            let more = v.settle(cx);
                            v.polling = more;
                            cx.notify();
                            more
                        })
                        .unwrap_or(false);
                    if !more {
                        break;
                    }
                }
            })
            .detach();
        }
        more
    }

    // ---- the todos

    fn todo(&self, id: &str) -> Option<Item> {
        self.todos().into_iter().find(|i| i.id == id)
    }

    pub fn tick(&mut self, id: &str, cx: &mut Context<Self>) {
        if let Some(i) = self.todo(id) {
            self.send(TODOS, TODOS, today::check(id, !i.done), cx);
        }
    }

    /// What's typed in Add a todo, and Return: a new todo, and the field ready for the next.
    pub fn add_todo(&mut self, text: &str, cx: &mut Context<Self>) {
        let text: String = text.trim().chars().take(500).collect();
        if text.is_empty() {
            return;
        }
        self.add.update(cx, |t, cx| t.set_text("", cx));
        self.send(TODOS, TODOS, today::add(&text, None), cx);
        self.at = Some(At::Add);
    }

    pub fn start_edit(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(i) = self.todo(id) else { return };
        self.editing = Some(id.to_string());
        self.at = Some(At::Row(id.to_string()));
        self.edit.update(cx, |t, cx| t.set_text(&i.text, cx));
        window.focus(&self.edit.focus_handle(cx));
        cx.notify();
    }

    fn commit_edit(&mut self, text: &str, cx: &mut Context<Self>) {
        let Some(id) = self.editing.take() else { return };
        self.keys_back = true;
        let text: String = text.trim().chars().take(500).collect();
        if let Some(i) = self.todo(&id)
            && !text.is_empty()
            && text != i.text
        {
            self.send(TODOS, TODOS, today::edit(&id, &text), cx);
        }
        cx.notify();
    }

    /// Deletes a todo; the keys go to the one after it (else before, else Add a todo).
    pub fn delete(&mut self, id: &str, cx: &mut Context<Self>) {
        let items = self.todos();
        let Some(ix) = items.iter().position(|i| i.id == id) else { return };
        let next = items.get(ix + 1).or(ix.checked_sub(1).and_then(|j| items.get(j))).map(|i| At::Row(i.id.clone()));
        self.send(TODOS, TODOS, today::delete(id), cx);
        self.at = next.or(Some(At::Add));
    }

    /// One place up (-1) or down (1): just before the one above, or just after the one below.
    pub fn move_by(&mut self, id: &str, by: i32, cx: &mut Context<Self>) {
        let items = self.todos();
        let Some(ix) = items.iter().position(|i| i.id == id) else { return };
        let Some(other) = ix.checked_add_signed(by as isize).and_then(|j| items.get(j)) else { return };
        let input = today::reorder(id, &other.id, by < 0);
        self.send(TODOS, TODOS, input, cx);
        self.at = Some(At::Row(id.to_string()));
    }

    /// The keys to Add a todo (New Todo, ⌃⌘N).
    pub fn ask_add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.history = None;
        self.editing = None;
        self.at = Some(At::Add);
        window.focus(&self.add.focus_handle(cx));
        cx.notify();
    }

    /// The keys to Today itself (on its row, if one's picked).
    pub fn take_keys(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.at.is_none() {
            self.at = self.todos().first().map(|i| At::Row(i.id.clone()));
        }
        window.focus(&self.focus);
        cx.notify();
    }

    /// whether Today has the keys (itself or one of its text boxes)
    pub fn has_keys(&self, window: &Window, cx: &App) -> bool {
        self.focus.is_focused(window) || self.add.focus_handle(cx).is_focused(window) || self.edit.focus_handle(cx).is_focused(window)
    }

    /// whether one of Today's text boxes has the keys
    pub fn typing(&self, window: &Window, cx: &App) -> bool {
        self.add.focus_handle(cx).is_focused(window) || self.edit.focus_handle(cx).is_focused(window)
    }

    /// keys.toml's actions Today does: New Todo and Todo History. False: not Today's.
    pub fn run(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        match id {
            "today.add_todo" => self.ask_add(window, cx),
            "today.history" => {
                self.open_history(cx);
                window.focus(&self.focus);
            }
            _ => return false,
        }
        true
    }

    // ---- history

    pub fn open_history(&mut self, cx: &mut Context<Self>) {
        let days = self.board.borrow().todo_days().unwrap_or_default();
        self.history = Some(History { days, picked: None, todos: HashMap::new() });
        self.pick_day(0, cx);
        cx.notify();
    }

    pub fn close_history(&mut self, cx: &mut Context<Self>) {
        self.history = None;
        cx.notify();
    }

    fn pick_day(&mut self, ix: usize, cx: &mut Context<Self>) {
        let Some(h) = &mut self.history else { return };
        let Some(day) = h.days.get(ix).map(today::todo_day) else { return };
        h.picked = Some(ix);
        if !h.todos.contains_key(&day)
            && let Some(t) = self.board.borrow().todos(&day)
        {
            h.todos.insert(day, t);
        }
        cx.notify();
    }

    /// The next day older (+1) or newer (-1) than the one picked.
    pub fn step_day(&mut self, by: i32, cx: &mut Context<Self>) {
        let Some(h) = &self.history else { return };
        let to = match h.picked {
            None => Some(0),
            Some(i) => i.checked_add_signed(by as isize).filter(|j| *j < h.days.len()),
        };
        if let Some(to) = to {
            self.pick_day(to, cx);
        }
    }

    /// The picked day: its name and its todos, once read.
    pub fn picked_day(&self) -> Option<(String, Option<&ListTodosResponse>)> {
        let h = self.history.as_ref()?;
        let day = today::todo_day(h.days.get(h.picked?)?);
        let todos = h.todos.get(&day);
        Some((day, todos))
    }

    // ---- keys

    fn on_key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.typing(window, cx) {
            return; // what's typed goes in the box
        }
        // dd-tasks: Esc closes a todo's menu first (menu.rs)
        if self.menu.is_some() && e.keystroke.key == "escape" {
            self.menu = None;
            cx.notify();
            return;
        }
        let k = &e.keystroke;
        let m = k.modifiers;
        let plain = m.number_of_modifiers() == 0;
        let key = k.key.as_str();
        if self.history.is_some() {
            match (key, plain) {
                ("escape", true) => self.close_history(cx),
                ("down" | "left" | "j", true) => self.step_day(1, cx),
                ("up" | "right" | "k", true) => self.step_day(-1, cx),
                _ => return,
            }
            cx.stop_propagation();
            return;
        }
        let items = self.todos();
        let ix = match &self.at {
            Some(At::Row(id)) => items.iter().position(|i| &i.id == id),
            _ => None,
        };
        let row = ix.and_then(|i| items.get(i)).map(|i| i.id.clone());
        let done = match (key, row) {
            ("space", Some(id)) if plain => {
                self.tick(&id, cx);
                true
            }
            ("enter", Some(id)) if plain => {
                self.start_edit(&id, window, cx);
                true
            }
            ("backspace" | "delete", Some(id)) if m.platform && !m.alt && !m.shift && !m.control => {
                self.delete(&id, cx);
                true
            }
            ("up" | "down", Some(id)) if m.platform && m.alt && !m.shift && !m.control => {
                self.move_by(&id, if key == "up" { -1 } else { 1 }, cx);
                true
            }
            ("up" | "k", _) if plain => {
                match (ix, &self.at) {
                    (Some(i), _) if i > 0 => self.at = Some(At::Row(items[i - 1].id.clone())),
                    (None, Some(At::Add)) if !items.is_empty() => self.at = Some(At::Row(items[items.len() - 1].id.clone())),
                    _ => return,
                }
                true
            }
            ("down" | "j", _) if plain => {
                match ix {
                    Some(i) if i + 1 < items.len() => self.at = Some(At::Row(items[i + 1].id.clone())),
                    Some(_) => self.at = Some(At::Add),
                    None if self.at.is_none() && !items.is_empty() => self.at = Some(At::Row(items[0].id.clone())),
                    None => return,
                }
                true
            }
            ("enter", None) if plain && self.at == Some(At::Add) => {
                window.focus(&self.add.focus_handle(cx));
                true
            }
            ("left" | "h", _) if plain => {
                cx.emit(TodayEvent::Left);
                true
            }
            _ => false,
        };
        if done {
            cx.stop_propagation();
            cx.notify();
        }
    }
}

impl TodayView {
    /// The keys that work here now, for the window's hints bar (MB-1254).
    pub fn key_hints<'k>(&self, keys: &'k next_actions::Keys, window: &Window, cx: &App) -> Hints<'k> {
        let h = Hints::new(if self.only_todos { "Todos" } else { "Today" }, keys);
        if self.menu.is_some() {
            return h.key(&["escape"], "Close");
        }
        if self.add.focus_handle(cx).is_focused(window) {
            return h.key(&["enter"], "Add").key(&["escape"], "Stop typing");
        }
        if self.edit.focus_handle(cx).is_focused(window) {
            return h.key(&["enter"], "Save").key(&["escape"], "Cancel");
        }
        if self.history.is_some() {
            return h.key(&["down", "up"], "Day").key(&["escape"], "Close history");
        }
        let row = match &self.at {
            Some(At::Row(id)) => self.todos().into_iter().find(|i| &i.id == id),
            _ => None,
        };
        h.key(&["down", "up"], "Move")
            .when(row.is_some(), |h| {
                h.key(&["space"], if row.is_some_and(|i| i.done) { "Not done" } else { "Done" })
                    .key(&["enter"], "Edit")
                    .key(&["opt+cmd+down", "opt+cmd+up"], "Reorder")
                    .key_said(&["cmd+delete"], "Delete")
            })
            .when(self.at == Some(At::Add), |h| h.key(&["enter"], "Type a todo"))
            .act(&["today.add_todo"], "New todo")
            .act(&["today.history"], "History")
    }
}

/// Whether a key is Today's own while it has the keys, so the window lets it through: what's typed in its fields
/// (with ⌘, only the editing keys), its history's arrows and Esc, and on a todo Space, ↩, ↑↓, ←, j k h, ⌘⌫ and ⌥⌘↑↓.
pub fn owns(ks: &gpui::Keystroke, v: &TodayView, window: &Window, cx: &App) -> bool {
    let m = ks.modifiers;
    let key = ks.key.as_str();
    if v.typing(window, cx) {
        return !m.platform || matches!(key, "a" | "c" | "v" | "x" | "z" | "left" | "right" | "up" | "down" | "backspace" | "delete");
    }
    let plain = m.number_of_modifiers() == 0;
    if v.history.is_some() {
        return plain && matches!(key, "escape" | "up" | "down" | "left" | "right" | "j" | "k");
    }
    (plain && matches!(key, "space" | "enter" | "up" | "down" | "left" | "j" | "k" | "h"))
        || (m.platform && !m.alt && !m.shift && !m.control && matches!(key, "backspace" | "delete") && matches!(v.at, Some(At::Row(_))))
        || (m.platform && m.alt && !m.shift && !m.control && matches!(key, "up" | "down") && matches!(v.at, Some(At::Row(_))))
}

/// A file's link at a version (none: its newest), as the app's links read it (`pointman://asset/file_9001?v=ver_9101`).
fn file_link(file: &str, version: Option<&str>) -> String {
    match version {
        Some(v) => format!("pointman://asset/{file}?v={v}"),
        None => format!("pointman://asset/{file}"),
    }
}

/// A list block's item gone that a swipe took (Waiting on you's Done), as core will do it.
fn without_swiped(s: &pb::TodaySection, block: &str, input: &TodayInput) -> pb::TodaySection {
    use pb::__buffa::oneof::block::Family;
    use pb::__buffa::oneof::today_input::Kind as In;
    let Some(In::Swipe(sw)) = &input.kind else { return s.clone() };
    let mut out = s.clone();
    for b in out.blocks.iter_mut().filter(|b| b.name.as_deref() == Some(block)) {
        if let Some(Family::List(l)) = &mut b.family {
            l.items.retain(|i| i.id != sw.item);
        }
    }
    out
}

// ---- days and their names, without a calendar crate

const MONTHS: [&str; 12] = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
const WEEKDAYS: [&str; 7] = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];

fn parse_day(day: &str) -> Option<(i32, u32, u32)> {
    let mut it = day.splitn(3, '-');
    let (y, m, d) = (it.next()?.parse().ok()?, it.next()?.parse().ok()?, it.next()?.parse().ok()?);
    ((1..=12).contains(&m) && (1..=31).contains(&d)).then_some((y, m, d))
}

/// days since 1970-01-01 (Howard Hinnant's days_from_civil)
fn days_from_civil(y: i32, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y } as i64;
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = (m as i64 + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// A day written out as the Mac writes it, as Swift's Today does (Today.swift:357, `.dateTime.weekday(.wide).day()
/// .month(.wide)` in the Mac's own locale): "Saturday, November 7" in the US, "Saturday 7 November" in Britain, with the
/// year when it isn't `this_year`'s. Under test, and off the Mac, always `english_day`'s, so a test reads the same anywhere.
pub fn long_day(day: &str, this_year: Option<i32>) -> String {
    #[cfg(all(target_os = "macos", not(test)))]
    if let Some(words) = mac_day(day, this_year, None) {
        return words;
    }
    english_day(day, this_year)
}

/// `day` in the Mac's words: Foundation's date format for the template "EEEEMMMMd" (with "y" when the year differs from
/// `this_year`) in `locale` (an identifier such as "en_US"), or the Mac's own locale when none. Each day's words are kept
/// once worked out, since Today asks for them on every frame. None when `day` isn't a day.
#[cfg(target_os = "macos")]
pub fn mac_day(day: &str, this_year: Option<i32>, locale: Option<&str>) -> Option<String> {
    use objc2_foundation::{NSDate, NSDateFormatter, NSLocale, NSString, NSTimeZone};
    use std::cell::RefCell;
    use std::collections::HashMap;
    /// a day's words kept by the day, the year shown (when it isn't this one) and the locale asked for
    type Key = (String, Option<i32>, Option<String>);
    thread_local! {
        static KEPT: RefCell<HashMap<Key, String>> = RefCell::new(HashMap::new());
    }
    let (y, m, d) = parse_day(day)?;
    let key = (day.to_string(), this_year.filter(|t| *t != y), locale.map(str::to_string));
    if let Some(words) = KEPT.with(|k| k.borrow().get(&key).cloned()) {
        return Some(words);
    }
    let f = NSDateFormatter::new();
    let loc = match locale {
        Some(id) => NSLocale::localeWithLocaleIdentifier(&NSString::from_str(id)),
        None => NSLocale::currentLocale(),
    };
    f.setLocale(Some(&loc));
    // the day's noon in UTC, read in UTC, so no time zone moves it to the day before or after
    f.setTimeZone(Some(&NSTimeZone::timeZoneForSecondsFromGMT(0)));
    f.setLocalizedDateFormatFromTemplate(&NSString::from_str(if key.1.is_some() { "yEEEEMMMMd" } else { "EEEEMMMMd" }));
    let at = NSDate::dateWithTimeIntervalSince1970((days_from_civil(y, m, d) * 86_400 + 43_200) as f64);
    let words = f.stringFromDate(&at).to_string();
    KEPT.with(|k| k.borrow_mut().insert(key, words.clone()));
    Some(words)
}

/// "Saturday 7 November", with the year when it isn't `this_year`'s: Today's day in English, day before month
pub fn english_day(day: &str, this_year: Option<i32>) -> String {
    let Some((y, m, d)) = parse_day(day) else { return day.to_string() };
    let weekday = WEEKDAYS[(days_from_civil(y, m, d) + 4).rem_euclid(7) as usize];
    let base = format!("{weekday} {d} {}", MONTHS[m as usize - 1]);
    if this_year.is_some_and(|t| t != y) { format!("{base} {y}") } else { base }
}

/// A day's name in the history, from `today`: "Today", "Yesterday", "Thursday 5 November" (TodoHistory.label).
pub fn day_label(day: &str, today: &str) -> String {
    let (Some(a), Some(b)) = (parse_day(day), parse_day(today)) else { return day.to_string() };
    match days_from_civil(b.0, b.1, b.2) - days_from_civil(a.0, a.1, a.2) {
        0 => "Today".into(),
        1 => "Yesterday".into(),
        _ => long_day(day, Some(b.0)),
    }
}

/// "3 done · 2 open", "3 done", "2 open"
pub fn day_counts(d: &TodoDay) -> String {
    [(d.done > 0).then(|| format!("{} done", d.done)), (d.open > 0).then(|| format!("{} open", d.open))]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" · ")
}

// ---- the summary: plain counts, a ring only for Nodes

/// The count with a whole to be part of (2 of 3 online), so the one that keeps its ring: the machines', as its link
/// says (each of the summary's counts links where it's about).
pub fn is_nodes(c: &pb::Chart) -> bool {
    c.link.as_deref().is_some_and(|l| l.starts_with("messageboard://machines"))
}

/// The summary's counts in core's order: the charts in its section's blocks (a row of them, `rings`).
pub fn summary_charts(s: &pb::TodaySection) -> Vec<pb::Chart> {
    fn walk(lines: &[Line], out: &mut Vec<pb::Chart>) {
        for l in lines {
            match l {
                Line::Chart(_, c, _) => out.push(c.clone()),
                Line::Stack { children, .. } => walk(children, out),
                _ => {}
            }
        }
    }
    let mut out = vec![];
    walk(&content::blocks_view(&s.blocks), &mut out);
    out
}

/// A count's number as the ring writes it, and the colour it's in: its tone when there's something to count (as a
/// ring lights its dots), else the secondary colour, as a ring at nought is all unlit.
fn count_number(c: &pb::Chart, p: &Palette) -> (String, gpui::Rgba) {
    let (v, _) = pane_blocks::stat_value(c);
    let f = c.encoding.as_option().and_then(|e| e.y.as_option()).and_then(|y| y.format.as_option());
    let shown = v.map(|v| next_posts::fmt::number(v, f)).unwrap_or_else(|| "–".into());
    let t = c.tone.to_i32();
    let tone = if t == 0 { p.accent } else { next_posts::blocks::tone_color(p, t) };
    (shown, if v.unwrap_or(0.0) > 0.0 { tone } else { p.dim })
}

/// Today's summary (VEL-75's c): Needs you, Asked and Agents as their numbers alone, in their tone, each as tall as
/// Nodes' ring so the numbers sit level with its middle; Nodes keeps its ring (next-panes' `ring`). Each count's name
/// and its line under it, centred. The counts share the row equally; where their names don't all fit on one line (a
/// narrow panel, a large zoom) the row wraps, two by two or one under another, and a name is never cut. Every size
/// here is its own (no share of the row with an aspect ratio), so the row comes out the same in every frame.
fn summary(charts: &[pb::Chart], p: &Palette, key: &str) -> AnyElement {
    let mut row = div().flex().flex_wrap().items_start().gap(pt(Space::S));
    for (i, c) in charts.iter().enumerate() {
        // each count an equal share of its line (a basis of nought points), but never narrower than its words (no
        // min_w_0: its least width is its content's), so the row wraps rather than cutting a name
        let item = div().flex_grow().flex_shrink().flex_basis(gpui::px(0.));
        if is_nodes(c) {
            row = row.child(item.child(pane_blocks::ring(c, p, SharedString::from(format!("{key}-ring-{i}")))));
            continue;
        }
        let (shown, color) = count_number(c, p);
        let number = div()
            .h(pt(pane_blocks::RING_SIDE))
            .flex()
            .items_center()
            .justify_center()
            .typed(TypeStyle::Title2, p)
            .font_weight(FontWeight::NORMAL)
            .text_color(color)
            .child(shown);
        row = row.child(
            item.flex().flex_col().items_center().gap(pt(Space::XS)).child(number).child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(gpui::px(2.))
                    .child(div().whitespace_nowrap().typed(TypeStyle::Subheadline, p).font_weight(FontWeight::SEMIBOLD).text_color(p.text).child(c.title.clone()))
                    .children(pane_blocks::ring_detail(c).map(|d| div().text_center().typed(TypeStyle::Caption, p).text_color(p.dim).child(d))),
            ),
        );
    }
    row.into_any_element()
}

// ---- drawing

/// A section's title in the label style (NEEDS YOU, DONE TODAY), with its count at the right for a list that shows its
/// first few, as TodaySectionView draws it (Today.swift:429).
fn headline(p: &Palette, title: &str, count: Option<usize>) -> AnyElement {
    div()
        .flex()
        .items_baseline()
        .child(div().typed(TypeStyle::Label, p).text_color(p.text).child(tokens::label(title)))
        .child(div().flex_1())
        .children(count.map(|n| div().mono(TypeStyle::Subheadline).text_color(p.dim).child(n.to_string())))
        .into_any_element()
}

/// Nothing to show (TodayContent.isEmpty, Today.swift:398): no blocks, `empty` ones only, or lists and checklists with
/// no rows. A block of no kind the app reads isn't there.
pub fn is_empty(blocks: &[pb::Block]) -> bool {
    use pb::__buffa::oneof::block::Family;
    use pb::__buffa::oneof::input::Kind as In;
    blocks.iter().all(|b| match &b.family {
        None | Some(Family::Empty(_)) => true,
        Some(Family::List(l)) => l.items.is_empty(),
        Some(Family::Input(i)) => matches!(&i.kind, Some(In::Checklist(c)) if c.items.is_empty()),
        _ => false,
    })
}

/// Drawn (TodayContent.drawn, Today.swift:393): an extension's always; core's when it has something, or a field to add
/// one (the todos, before you've any).
pub fn drawn(s: &pb::TodaySection) -> bool {
    use pb::__buffa::oneof::block::Family;
    use pb::__buffa::oneof::input::Kind as In;
    s.pane.as_option().is_some()
        || !is_empty(&s.blocks)
        || s.blocks.iter().any(|b| matches!(&b.family, Some(Family::Input(i)) if matches!(i.kind, Some(In::Checklist(_)))))
}

/// "Nothing's waiting on you." under the page: every one of core's sections bar the rings has nothing in it (Today.swift:349).
pub fn quiet(page: &Today) -> bool {
    page.sections.iter().filter(|s| s.pane.as_option().is_none() && s.id != "rings").all(|s| is_empty(&s.blocks))
}

/// A section's count beside its title: one list block that shows its first few (`limit`), as Done today's is.
fn limited_len(s: &pb::TodaySection) -> Option<usize> {
    use pb::__buffa::oneof::block::Family;
    match s.blocks.as_slice() {
        [b] => match &b.family {
            Some(Family::List(l)) if l.limit.is_some() => Some(l.items.len()),
            _ => None,
        },
        _ => None,
    }
}

/// Whether a section is one list in lines (Done today): its rows sit Space.s apart, other sections' Space.m.
fn in_lines(s: &pb::TodaySection) -> bool {
    use pb::__buffa::oneof::block::Family;
    s.blocks.len() == 1
        && matches!(&s.blocks[0].family, Some(Family::List(l)) if l.style.as_known() == Some(pb::list::Style::STYLE_LINES))
}

/// The day over the page: core's, else (while it loads) this Mac's own, as the Swift app always shows `Date.now`
/// (Today.swift:357).
fn shown_day(page: &Today) -> String {
    let day = today::page_day(page);
    if !day.is_empty() {
        return day;
    }
    let d = jiff::Zoned::now().date();
    today::ymd(d.year() as i32, d.month() as i32, d.day() as i32)
}

/// Today before core has answered: the rings at nought, as it always looks while loading (TodayPage.waiting, Today.swift:316).
pub fn loading_page() -> Today {
    let ring = |name: &str, tone: &str, title: &str, detail: &str, link: &str| {
        serde_json::json!({"name": name, "chart": {"type": "TYPE_STAT", "title": title,
            "data": {"columns": ["value", "detail"], "rows": [[0, detail]]},
            "encoding": {"y": {"field": "value", "type": "FIELD_TYPE_QUANTITATIVE"}, "label": {"field": "detail", "type": "FIELD_TYPE_NOMINAL"}},
            "options": {"ring": true, "fill": 0.0}, "tone": tone, "link": link}})
    };
    let page = serde_json::json!({"sections": [{"id": "rings", "blocks": [{"name": "rings", "layout": {"stack": {"horizontal": true, "children": [
        ring("ring.needs_you", "TONE_BAD", "Needs you", "nothing", "messageboard://inbox"),
        ring("ring.asked", "TONE_WARN", "Asked", "nothing", "messageboard://asked"),
        ring("ring.working", "TONE_INFO", "Agents", "none right now", "messageboard://working"),
        ring("ring.nodes", "TONE_GOOD", "Nodes", "none yet", "messageboard://machines"),
    ]}}}]}]});
    serde_json::from_value(page).unwrap_or_default()
}

/// What a checklist row's mark is: an open todo, a done one, or Add a todo.
#[derive(Clone, Copy, PartialEq)]
enum Mark {
    Open,
    Done,
    Add,
    /// left open, in the history: the empty ring in the tertiary colour (TodoHistory.swift:318)
    Left,
}

impl Mark {
    fn of(done: bool) -> Mark {
        if done { Mark::Done } else { Mark::Open }
    }
}

/// A todo's mark as PaneChecklist draws it, its symbol at 22 pt in a 28 pt square (TodayBlocks.swift:294, 357): `circle`
/// in the secondary colour, `checkmark.circle.fill` in done's green, `plus.circle` for Add a todo; left open in the
/// history, `circle` in the tertiary colour (TodoHistory.swift:318).
fn tick_mark(p: &Palette, mark: Mark) -> gpui::Div {
    let (name, color) = match mark {
        Mark::Done => ("checkmark.circle.fill", p.done),
        Mark::Open => ("circle", p.dim),
        Mark::Add => ("plus.circle", p.dim),
        Mark::Left => ("circle", p.faint),
    };
    div().flex_none().size(pt(28.)).flex().items_center().justify_center().child(icon(name).size(22.).color(color))
}

impl TodayView {
    /// The todos as PaneChecklist draws them (TodayBlocks.swift:283): rows Space.s apart, each its tick in a 28 pt square
    /// Space.m from its words (subheadline, struck through in the secondary colour once done, at most two lines), then
    /// Add a todo behind a plus. The row with the keys has the focus ring.
    fn checklist_el(&self, c: &pb::input::Checklist, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx).clone();
        let mut col = div().flex().flex_col().gap(pt(Space::S));
        let keys_here = self.focus.is_focused(window);
        let row = |on: bool| {
            div()
                .relative()
                .flex()
                .items_center()
                .gap(pt(Space::M))
                .py(pt(Space::XS))
                .px(pt(Space::XS))
                .mx(pt(-Space::XS))
                .rounded(pt(Radius::CONTROL))
                .border_1()
                .border_color(if on { p.accent.into() } else { gpui::transparent_black() })
        };
        for (n, item) in c.items.iter().enumerate().take(ROWS) {
            let on = keys_here && self.at == Some(At::Row(item.id.clone()));
            let id = item.id.clone();
            let (tick_id, text_id, menu_id) = (id.clone(), id.clone(), id.clone());
            let link = item.link.clone();
            let editing = self.editing.as_deref() == Some(item.id.as_str());
            // dd-tasks (VEL-104): dragged onto another todo, it takes that one's place (menu.rs)
            let drag = menu::TodoDrag { id: id.clone(), text: item.text.clone() };
            let drop_on = id.clone();
            let hi = tokens::alpha(p.accent, tokens::Fill::CHIP);
            col = col.child(
                row(on)
                    .id(SharedString::from(format!("todo-{id}")))
                    .when(!editing, |d| d.on_drag(drag, |d, _, _, cx| cx.new(|_| menu::TodoGhost(d.text.clone()))))
                    .drag_over::<menu::TodoDrag>(move |s, _, _, _| s.bg(hi))
                    .on_drop(cx.listener(move |v, d: &menu::TodoDrag, _, cx| v.drop_todo(&d.id, &drop_on, cx)))
                    .child(track(&self.rects, A_ROW0 + n as u64))
                    // dd-tasks: its menu where it's right-clicked (menu.rs)
                    .on_mouse_down(gpui::MouseButton::Right, cx.listener(move |v, e: &gpui::MouseDownEvent, _, cx| v.open_menu(&menu_id, e.position, cx)))
                    .child(
                        tick_mark(&p, Mark::of(item.done))
                            .id(SharedString::from(format!("todo-tick-{id}")))
                            .cursor_pointer()
                            .on_click(cx.listener(move |v, _, _, cx| v.tick(&tick_id, cx))),
                    )
                    .child(if editing {
                        div().flex_1().typed(TypeStyle::Subheadline, &p).child(self.edit.clone()).into_any_element()
                    } else {
                        div()
                            .id(SharedString::from(format!("todo-text-{id}")))
                            .flex_1()
                            .typed(TypeStyle::Subheadline, &p)
                            .text_color(if item.done { p.dim } else { p.text })
                            .when(item.done, |d| d.line_through())
                            .line_clamp(2)
                            .cursor_pointer()
                            .child(item.text.clone())
                            .on_click(cx.listener(move |v, _, window, cx| match &link {
                                Some(l) => cx.emit(TodayEvent::Open(l.clone())),
                                None => v.start_edit(&text_id, window, cx),
                            }))
                            .into_any_element()
                    })
                    .when_some(item.link.clone(), |d, _| d.child(div().flex_none().typed(TypeStyle::Caption, &p).text_color(p.dim).child("↗"))),
            );
        }
        if c.add {
            let on = self.at == Some(At::Add) && (keys_here || self.add.focus_handle(cx).is_focused(window));
            col = col.child(
                row(on)
                    .id("todo-add")
                    .child(track(&self.rects, A_ADD))
                    .child(tick_mark(&p, Mark::Add))
                    .child(div().flex_1().typed(TypeStyle::Subheadline, &p).child(self.add.clone()))
                    .on_click(cx.listener(|v, _, window, cx| v.ask_add(window, cx))),
            );
        }
        col.into_any_element()
    }

    /// The todos' history as the Mac's sheet (TodoHistory.swift:171): 720 by 540, the days down a 220 pt column, the picked
    /// day's page beside it in Today's look, the keys and Done along the foot.
    fn history_el(&self, h: &History, today: &str, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx).clone();
        let mut days = div().flex().flex_col().gap(pt(2.)).w(pt(220.)).flex_none().p(pt(Space::M)).border_r_1().border_color(p.edge);
        days = days.child(div().typed(TypeStyle::Headline, &p).px(pt(Space::S)).pb(pt(Space::S)).child("Todo history"));
        for (i, d) in h.days.iter().enumerate().take(400) {
            let on = h.picked == Some(i);
            let name = today::todo_day(d);
            days = days.child(
                div()
                    .id(("history-day", i))
                    .relative()
                    .flex()
                    .flex_col()
                    .gap(pt(2.))
                    .px(pt(Space::S))
                    .py(pt(Space::XS))
                    .rounded(pt(Radius::CHIP))
                    .border_1()
                    .cursor_pointer()
                    .when(on, |e| e.bg(tokens::alpha(p.accent, 0.22)).border_color(tokens::alpha(p.accent, 0.6)))
                    .when(!on, |e| e.border_color(gpui::transparent_black()))
                    .child(track(&self.rects, A_DAY0 + i as u64))
                    .child(div().typed(TypeStyle::Body, &p).font_weight(FontWeight::SEMIBOLD).truncate().child(day_label(&name, today)))
                    .child(div().typed(TypeStyle::Caption, &p).text_color(p.dim).child(day_counts(d)))
                    .on_click(cx.listener(move |v, _, _, cx| v.pick_day(i, cx))),
            );
        }
        let mut page = div()
            .relative()
            .flex_1()
            .flex()
            .flex_col()
            .gap(pt(Space::XL))
            .px(pt(Space::L))
            .py(pt(Space::M))
            .child(track(&self.rects, A_DAY_PAGE));
        if h.days.is_empty() {
            page = page.p(pt(Space::XL)).child(div().typed(TypeStyle::Body, &p).text_color(p.dim).child("No todos yet. Those you add in Today show here, by day."));
        }
        if let Some((day, todos)) = self.picked_day() {
            // "SATURDAY 7 NOVEMBER 2026": the history's date has its year
            let year = day.split('-').next().unwrap_or_default();
            let date = format!("{} {year}", long_day(&day, None)).to_uppercase();
            page = page.child(div().typed(TypeStyle::Caption, &p).font_weight(FontWeight::SEMIBOLD).text_color(p.dim).child(date));
            match todos {
                None => page = page.child(div().typed(TypeStyle::Subheadline, &p).text_color(p.dim).child("Reading…")),
                Some(t) if t.done.is_empty() && t.open.is_empty() => {
                    page = page.child(div().typed(TypeStyle::Subheadline, &p).text_color(p.dim).child("No todos that day."))
                }
                Some(t) => {
                    let mut n = 0u64;
                    for (title, list, done) in [("Done", &t.done, true), ("Left open", &t.open, false)] {
                        if list.is_empty() {
                            continue;
                        }
                        // its headline with the count at the right, then its rows on a card, a divider between each
                        let mut group = div().flex().flex_col().gap(pt(Space::S)).child(
                            div()
                                .flex()
                                .items_baseline()
                                .child(div().typed(TypeStyle::Headline, &p).child(title))
                                .child(div().flex_1())
                                .child(div().mono(TypeStyle::Subheadline).font_weight(FontWeight::NORMAL).text_color(p.dim).child(list.len().to_string())),
                        );
                        let mut card = div().flex().flex_col().px(pt(Space::M)).py(pt(Space::XS)).rounded(pt(Radius::CARD)).bg(p.surface);
                        for (i, todo) in list.iter().enumerate() {
                            if i > 0 {
                                card = card.child(div().ml(pt(28. + Space::M)).h(gpui::px(1.)).bg(p.edge));
                            }
                            card = card.child(
                                div()
                                    .relative()
                                    .flex()
                                    .items_center()
                                    .gap(pt(Space::M))
                                    .py(pt(Space::XS))
                                    .child(track(&self.rects, A_HROW0 + n))
                                    .child(tick_mark(&p, if done { Mark::Done } else { Mark::Left }))
                                    .child(div().flex_1().typed(TypeStyle::Subheadline, &p).text_color(if done { p.dim } else { p.text }).child(todo.text.clone())),
                            );
                            n += 1;
                        }
                        group = group.child(card);
                        page = page.child(group);
                    }
                }
            }
        }
        div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(tokens::alpha(p.bottom, 0.5))
            .child(
                div()
                    .id("todo-history")
                    .relative()
                    .flex()
                    .flex_col()
                    .w(pt(720.))
                    .max_w_full()
                    .h(pt(540.))
                    .max_h_full()
                    .rounded(pt(Radius::CARD))
                    .bg(p.top)
                    .border_1()
                    .border_color(p.edge)
                    .shadow_lg()
                    .child(track(&self.rects, A_HISTORY))
                    .child(div().flex().flex_1().min_h_0().overflow_hidden().child(days).child(page))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(pt(Space::M))
                            .px(pt(Space::L))
                            .py(pt(Space::S))
                            .border_t_1()
                            .border_color(p.edge)
                            .child(
                                div()
                                    .flex()
                                    .gap(pt(14.))
                                    .typed(TypeStyle::Caption, &p)
                                    .text_color(p.dim)
                                    .child("↑↓ or ←→ days")
                                    .child("esc back"),
                            )
                            .child(div().flex_1())
                            .child(
                                div()
                                    .id("todo-history-done")
                                    .relative()
                                    .px(pt(Space::M))
                                    .py(pt(Space::XS))
                                    .rounded(pt(Radius::CONTROL))
                                    .border_1()
                                    .border_color(p.edge)
                                    .typed(TypeStyle::Body, &p)
                                    .cursor_pointer()
                                    .child(track(&self.rects, A_HISTORY_DONE))
                                    .child("Done")
                                    .on_click(cx.listener(|v, _, _, cx| v.close_history(cx))),
                            ),
                    ),
            )
            .into_any_element()
    }
}

impl Focusable for TodayView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for TodayView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        forget(&self.rects, A_ROOT..A_END);
        a11y::request(window, cx);
        if std::mem::take(&mut self.keys_back) {
            window.focus(&self.focus);
        }
        // dd-tasks: a todo's Edit from its menu, now that there's a window (menu.rs)
        if let Some(id) = self.edit_wanted.take() {
            self.start_edit(&id, window, cx);
        }
        let p = palette(cx).clone();
        let (page, loaded) = self.drawn_page();
        let day = shown_day(&page);
        // Today's column, as TodayContent lays it out (Today.swift:356): the date in the label style, then the sections
        // Space.xl apart, Space.l in from the sides, at most 640 wide. Its title is the window's, not the page's.
        let mut col = div().flex().flex_col().gap(pt(Space::XL)).w_full().max_w(pt(640.)).px(pt(Space::L)).py(pt(Space::M));
        if !self.only_todos {
            col = col.child(
                div()
                    .relative()
                    .typed(TypeStyle::Label, &p)
                    .text_color(p.dim)
                    .child(track(&self.rects, A_HEADER))
                    .child(tokens::label(&long_day(&day, None))),
            );
        }
        let empty_state = PaneState::default();
        let seen = RefCell::new(vec![]);
        let act: Rc<dyn Fn(next_panes::inputs::Control, &mut Window, &mut App)> = Rc::new(|_, _, _| {});
        let inputs = InputDraw {
            state: &self.pane_state,
            at: None,
            texts: &self.texts,
            seen: &seen,
            rects: &self.rects,
            node: A_END - 100,
            act,
            live: true,
            vault: &[],
            forms: &[],
            source: None,
            // a pane's row menus, drags and links aren't Today's: its own todos and cards have theirs
            gesture: Rc::new(|_, _, _| {}),
        };
        let _ = &empty_state;
        for (si, s) in page.sections.iter().enumerate().take(20) {
            // Waiting on you's cards sit Space.m apart, Done today's lines Space.s, each below its headline the same
            let gap = if in_lines(s) { Space::S } else { Space::M };
            let mut sec = div().relative().flex().flex_col().gap(pt(gap)).child(track(&self.rects, A_SECTION0 + si as u64));
            if let Some(t) = s.title.as_deref().filter(|_| !self.only_todos) {
                sec = sec.child(headline(&p, t, limited_len(s)));
            }
            if s.id == TODOS
                && let Some(c) = today::checklist(s, TODOS)
            {
                sec = sec.child(self.checklist_el(c, window, cx));
            } else if s.id == "rings" {
                // the summary, its block's node where next-panes would track it (its words are the row's, as before)
                let key = format!("today-{}", s.id);
                let row = summary(&summary_charts(s), &p, &key);
                sec = sec.child(div().relative().child(track(&self.rects, A_BLOCK0 + 30 * si as u64)).child(row));
            } else {
                let lines = content::blocks_view(&s.blocks);
                let key = format!("today-{}", s.id);
                // VEL-103: Today holds no trace views: a pane's trace in it is drawn as its summary
                let views = std::collections::HashMap::new();
                let d = Draw { p: &p, ctx: &self.posts, key: &key, rects: &self.rects, node: A_BLOCK0 + 30 * si as u64, inputs: &inputs, views: &views };
                sec = sec.child(pane_blocks::lines(&lines, &d));
            }
            if let Some(r) = self.refusal.as_ref().filter(|r| r.section == s.id) {
                sec = sec.child(div().relative().text_xs().text_color(p.alert).child(track(&self.rects, A_REFUSED)).child(r.reason.clone()));
            }
            col = col.child(sec);
        }
        if let Some(words) = self.empty_words(&page, loaded) {
            col = col.child(div().relative().typed(TypeStyle::Subheadline, &p).text_color(p.dim).child(track(&self.rects, A_QUIET)).child(words));
        }
        let history = self.history.as_ref().map(|h| self.history_el(h, &day, cx));
        // offline, its zeros would read as a quiet day: the banner in the page, over it, Space.l in and Space.s down
        // (Today.swift:185), as wide as the page rather than the column
        let stale = match self.board.borrow().today_load() {
            // next-ui's StaleBanner, the thread list's too, clipped to a card as Today.swift:189 clips it; Swift's banner is
            // one element with Retry as its action, so Retry's node has the banner's box
            ListLoad::Failed { why, offline } => Some(
                div().w_full().px(pt(Space::L)).pt(pt(Space::S)).child(
                    div().relative().child(track(&self.rects, A_STALE)).child(track(&self.rects, A_RETRY)).child(
                        stale_banner("today-retry", &why, offline, &p, cx.listener(|v, _, _, cx| v.retry(cx)))
                            .rounded(pt(Radius::CARD)),
                    ),
                ),
            ),
            ListLoad::Loading | ListLoad::Loaded => None,
        };
        let scroll = div().id("today-scroll").size_full().overflow_y_scroll().flex().flex_col().items_center();
        div()
            .id("today")
            .relative()
            .size_full()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            .child(track(&self.rects, A_ROOT))
            .child(scroll.children(stale).child(col))
            .children(history)
            .children(self.menu_el(cx))
    }
}

fn block_role(role: &str) -> Role {
    match role {
        "heading" => Role::Heading,
        "text" => Role::Paragraph,
        "list" | "timeline" => Role::List,
        "empty" => Role::Label,
        _ => Role::Group,
    }
}

impl Screen for TodayView {
    fn rects(&self) -> Rects {
        self.rects.clone()
    }

    fn focus(&self, window: &Window, cx: &App) -> Option<NodeId> {
        if self.add.focus_handle(cx).is_focused(window) {
            return Some(NodeId(A_ADD));
        }
        if self.edit.focus_handle(cx).is_focused(window) {
            return Some(NodeId(A_EDIT));
        }
        if !self.focus.is_focused(window) {
            return None;
        }
        if self.history.is_some() {
            return Some(NodeId(A_HISTORY));
        }
        Some(NodeId(match &self.at {
            Some(At::Row(id)) => self.todos().iter().position(|i| &i.id == id).map(|n| A_ROW0 + n as u64).unwrap_or(A_ROOT),
            Some(At::Add) => A_ADD,
            None => A_ROOT,
        }))
    }

    fn focus_handles(&self, cx: &App) -> Vec<(NodeId, FocusHandle)> {
        vec![(NodeId(A_ADD), self.add.focus_handle(cx)), (NodeId(A_EDIT), self.edit.focus_handle(cx))]
    }

    fn fragment(&self, cx: &App) -> Fragment {
        let rects = self.rects.borrow();
        let mut nodes: Vec<(NodeId, Node)> = vec![];
        let put = |nodes: &mut Vec<(NodeId, Node)>, id: u64, mut n: Node| -> Option<NodeId> {
            let b = rects.get(&id)?;
            n.set_bounds(arect(*b));
            nodes.push((NodeId(id), n));
            Some(NodeId(id))
        };
        let (page, loaded) = self.drawn_page();
        let day = shown_day(&page);
        let mut kids = vec![];
        let mut h = Node::new(Role::Heading);
        h.set_label(if day.is_empty() { "Today".to_string() } else { format!("Today, {}", long_day(&day, None)) });
        kids.extend(put(&mut nodes, A_HEADER, h));
        if let ListLoad::Failed { why, offline } = self.board.borrow().today_load() {
            let mut retry = Node::new(Role::Button);
            retry.set_label("Retry");
            retry.add_action(A11yAction::Click);
            let retry = put(&mut nodes, A_RETRY, retry);
            let mut banner = Node::new(Role::Status);
            banner.set_label(LoadFailure::of(&why, offline).stale_words());
            banner.set_author_id("stale-banner");
            banner.set_children(retry.into_iter().collect::<Vec<_>>());
            kids.extend(put(&mut nodes, A_STALE, banner));
        }
        for (si, s) in page.sections.iter().enumerate().take(20) {
            let mut sk = vec![];
            if s.id == TODOS
                && let Some(c) = today::checklist(s, TODOS)
            {
                for (n, item) in c.items.iter().enumerate().take(ROWS) {
                    let mut node = Node::new(Role::CheckBox);
                    node.set_label(item.text.clone());
                    node.set_toggled(if item.done { accesskit::Toggled::True } else { accesskit::Toggled::False });
                    node.set_author_id(format!("pane-check-{TODOS}-{}", item.id));
                    node.add_action(A11yAction::Click);
                    node.add_action(A11yAction::ShowContextMenu);
                    sk.extend(put(&mut nodes, A_ROW0 + n as u64, node));
                }
                if self.editing.is_some() {
                    let mut node = Node::new(Role::TextInput);
                    node.set_label("Todo");
                    node.set_value(self.edit.read(cx).value().to_string());
                    node.add_action(A11yAction::Focus);
                    if let Some(row) = self.editing.as_ref().and_then(|e| c.items.iter().position(|i| &i.id == e))
                        && let Some(b) = rects.get(&(A_ROW0 + row as u64))
                    {
                        node.set_bounds(arect(*b));
                        nodes.push((NodeId(A_EDIT), node));
                        sk.push(NodeId(A_EDIT));
                    }
                }
                if c.add {
                    let mut node = Node::new(Role::TextInput);
                    node.set_label(c.placeholder.clone().unwrap_or_else(|| "Add".into()));
                    node.set_value(self.add.read(cx).value().to_string());
                    node.set_author_id(format!("pane-add-{TODOS}"));
                    node.add_action(A11yAction::Focus);
                    sk.extend(put(&mut nodes, A_ADD, node));
                }
            } else {
                for (i, l) in content::blocks_view(&s.blocks).iter().take(30).enumerate() {
                    let (role, label) = content::words(l);
                    let mut node = Node::new(block_role(role));
                    node.set_label(label);
                    if let Line::Stack { children, .. } = l {
                        // the rings: each one's words
                        node.set_description(children.iter().map(|c| content::words(c).1).collect::<Vec<_>>().join("; "));
                    }
                    sk.extend(put(&mut nodes, A_BLOCK0 + 30 * si as u64 + i as u64, node));
                }
            }
            if let Some(r) = self.refusal.as_ref().filter(|r| r.section == s.id) {
                let mut node = Node::new(Role::Label);
                node.set_label(r.reason.clone());
                node.set_author_id(format!("pane-refused-{}", r.block));
                sk.extend(put(&mut nodes, A_REFUSED, node));
            }
            let mut g = Node::new(Role::Group);
            // core's summary (`rings`) has no title of its own: mostly counts now, so "Summary", as Settings names it
            g.set_label(s.title.clone().unwrap_or_else(|| "Summary".into()));
            g.set_children(sk);
            kids.extend(put(&mut nodes, A_SECTION0 + si as u64, g));
        }
        if let Some(words) = self.empty_words(&page, loaded) {
            let mut q = Node::new(Role::Label);
            q.set_label(words);
            kids.extend(put(&mut nodes, A_QUIET, q));
        }
        if let Some(hist) = &self.history {
            let mut hk = vec![];
            for (i, d) in hist.days.iter().enumerate().take(400) {
                let mut node = Node::new(Role::ListItem);
                node.set_label(format!("{}: {}", day_label(&today::todo_day(d), &day), day_counts(d)));
                node.set_selected(hist.picked == Some(i));
                node.add_action(A11yAction::Click);
                hk.extend(put(&mut nodes, A_DAY0 + i as u64, node));
            }
            if let Some((picked, Some(t))) = self.picked_day() {
                let mut rows = vec![];
                for (n, (todo, done)) in t.done.iter().map(|x| (x, true)).chain(t.open.iter().map(|x| (x, false))).enumerate().take(400) {
                    let mut node = Node::new(Role::Label);
                    node.set_label(format!("{}: {}", if done { "Done" } else { "Open" }, todo.text));
                    rows.extend(put(&mut nodes, A_HROW0 + n as u64, node));
                }
                let mut pg = Node::new(Role::Group);
                pg.set_label(long_day(&picked, None));
                pg.set_children(rows);
                hk.extend(put(&mut nodes, A_DAY_PAGE, pg));
            }
            let mut done = Node::new(Role::Button);
            done.set_label("Done");
            done.add_action(A11yAction::Click);
            hk.extend(put(&mut nodes, A_HISTORY_DONE, done));
            let mut dialog = Node::new(Role::Dialog);
            dialog.set_label("Todo history");
            dialog.set_author_id("todo-history");
            dialog.set_children(hk);
            kids.extend(put(&mut nodes, A_HISTORY, dialog));
        }
        // dd-tasks: a todo's menu, its first item with the focus (menu.rs)
        let focus = self.menu_nodes(&mut nodes, &mut kids);
        let mut root = Node::new(Role::Group);
        root.set_label(if self.only_todos { "Todos" } else { "Today" });
        root.set_children(kids);
        if let Some(b) = rects.get(&A_ROOT) {
            root.set_bounds(arect(*b));
        }
        nodes.push((NodeId(A_ROOT), root));
        Fragment { root: NodeId(A_ROOT), nodes, focus }
    }

    fn act(&mut self, req: &accesskit::ActionRequest, cx: &mut Context<Self>) -> bool {
        let id = req.target_node.0;
        if !(A_ROOT..A_END).contains(&id) {
            return false;
        }
        // dd-tasks: a todo's menu (menu.rs): its items, and Show Menu on a row
        if menu::owns(id) {
            return req.action == A11yAction::Click && self.menu_press(id, cx);
        }
        if req.action == A11yAction::ShowContextMenu && (A_ROW0..A_HISTORY).contains(&id) {
            return self.show_menu((id - A_ROW0) as usize, cx);
        }
        match (id, req.action) {
            (A_ADD, _) => {
                self.at = Some(At::Add);
                cx.notify();
                true
            }
            (A_EDIT, _) => true,
            (A_RETRY, A11yAction::Click) => {
                self.retry(cx);
                true
            }
            (A_HISTORY_DONE, A11yAction::Click) => {
                self.close_history(cx);
                true
            }
            (n, A11yAction::Click) if (A_ROW0..A_ROW0 + ROWS as u64).contains(&n) => {
                let Some(item) = self.todos().get((n - A_ROW0) as usize).cloned() else { return false };
                self.at = Some(At::Row(item.id.clone()));
                self.tick(&item.id, cx);
                true
            }
            (n, A11yAction::Click) if (A_DAY0..A_DAY0 + 400).contains(&n) => {
                self.pick_day((n - A_DAY0) as usize, cx);
                true
            }
            _ => false,
        }
    }
}

// dd-tasks: a todo's row menu (VEL-104)
mod menu;

#[cfg(test)]
mod tests;
