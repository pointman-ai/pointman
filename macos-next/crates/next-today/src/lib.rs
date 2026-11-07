//! Today (VEL-48; docs/dev/today.md): the first thing the app shows. Core's sections in your order (app.today.sections),
//! drawn by the blocks every pane uses (next-panes): the rings, what's waiting on you, your todos and what got done
//! today. The todos are Today's own checklist, as the Swift app's PaneChecklist: add, tick, edit, move and delete, by
//! keys and by mouse. Each change shows at once and goes to core in order (`Board::today_input`), one at a time, as the
//! Swift app's TodayStore sends them; core's answer takes its place, and a refusal puts the list back and says why
//! under it. Your todos' history (⇧⌘Y) is a sheet over Today: the days beside the day picked, ↑↓ or ←→ through them,
//! Esc back (TodoHistory.swift).
//!
//! Swift: ios/MessageBoard/Support/Today.swift, ios/MessageBoard/Today/*.swift. Node ids 200_000 to 209_999.
//!
//! Keys on a todo, as the Swift app's: Space ticks it, ↩ edits it, ⌘⌫ deletes it, ↑↓ (k j) move through the rows and
//! on to Add a todo, ⌥⌘↑ ⌥⌘↓ move it, ← (h) back to the sidebar. Not here yet: an extension's section (a pane its node
//! draws: VEL-44), drag to reorder, the row's right-click menu, and keeping the page on disk for an offline launch.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

use gpui::{
    AnyElement, App, Context, Entity, EventEmitter, FocusHandle, Focusable, FontWeight, IntoElement, KeyDownEvent, Render,
    SharedString, Window, div, prelude::*, rems,
};
use next_actions::Action;
use next_board::pb::{self, input::checklist::Item};
use next_board::today::{self, ListTodosResponse, Today, TodayInput, TodoDay};
use next_board::{SharedBoard, TodayAnswer};
use next_panes::blocks::{self as pane_blocks, Draw};
use next_panes::content::{self, Line};
use next_panes::inputs::{InputDraw, PaneState};
use next_posts::PostCtx;
use next_posts::ctx::PostEvent;
use next_posts::text::with_alpha;
use next_theme::{Palette, palette};
use next_ui::a11y::{self, Fragment, Screen};
use next_ui::accesskit::{self, Action as A11yAction, Node, NodeId, Role};
use next_ui::text_input::{Escaped, Submitted, TextInput};
use next_ui::{Rects, arect, forget, track};

/// this screen's node ids: 200_000 to 209_999
pub const A_ROOT: u64 = 200_000;
const A_HEADER: u64 = 200_001;
pub const A_REFUSED: u64 = 200_002;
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
}

/// The screen, on the board's Today.
pub fn view(board: SharedBoard, cx: &mut App) -> Entity<TodayView> {
    cx.new(|cx| TodayView::new(board, cx))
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
            if let PostEvent::Open(link) = e {
                let _ = me.update(cx, |_, cx| cx.emit(TodayEvent::Open(link)));
            }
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

/// "Saturday 7 November", with the year when it isn't `this_year`'s
pub fn long_day(day: &str, this_year: Option<i32>) -> String {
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

// ---- drawing

fn headline(p: &Palette, title: &str, count: Option<usize>) -> AnyElement {
    div()
        .flex()
        .items_baseline()
        .gap(rems(0.5))
        .child(div().text_size(rems(1.05)).font_weight(FontWeight::SEMIBOLD).text_color(p.text).child(title.to_string()))
        .children(count.map(|n| div().text_sm().text_color(p.dim).child(n.to_string())))
        .into_any_element()
}

impl TodayView {
    fn checklist_el(&self, c: &pb::input::Checklist, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx).clone();
        let mut col = div().flex().flex_col().gap(rems(0.1));
        let keys_here = self.focus.is_focused(window);
        for (n, item) in c.items.iter().enumerate().take(ROWS) {
            let on = keys_here && self.at == Some(At::Row(item.id.clone()));
            let id = item.id.clone();
            let (tick_id, text_id) = (id.clone(), id.clone());
            let link = item.link.clone();
            let editing = self.editing.as_deref() == Some(item.id.as_str());
            let mark = if item.done { "●" } else { "○" };
            col = col.child(
                div()
                    .id(SharedString::from(format!("todo-{id}")))
                    .relative()
                    .flex()
                    .items_center()
                    .gap(rems(0.6))
                    .px(rems(0.5))
                    .py(rems(0.3))
                    .rounded(rems(0.4))
                    .when(on, |d| d.bg(with_alpha(p.accent, 0.12)).border_1().border_color(with_alpha(p.accent, 0.6)))
                    .when(!on, |d| d.border_1().border_color(gpui::transparent_black()))
                    .child(track(&self.rects, A_ROW0 + n as u64))
                    .child(
                        div()
                            .id(SharedString::from(format!("todo-tick-{id}")))
                            .flex_none()
                            .w(rems(1.4))
                            .text_size(rems(1.15))
                            .text_color(if item.done { p.done } else { p.dim })
                            .cursor_pointer()
                            .child(mark)
                            .on_click(cx.listener(move |v, _, _, cx| v.tick(&tick_id, cx))),
                    )
                    .child(if editing {
                        div().flex_1().child(self.edit.clone()).into_any_element()
                    } else {
                        div()
                            .id(SharedString::from(format!("todo-text-{id}")))
                            .flex_1()
                            .text_sm()
                            .text_color(if item.done { p.dim } else { p.text })
                            .when(item.done, |d| d.line_through())
                            .cursor_pointer()
                            .child(item.text.clone())
                            .on_click(cx.listener(move |v, _, window, cx| match &link {
                                Some(l) => cx.emit(TodayEvent::Open(l.clone())),
                                None => v.start_edit(&text_id, window, cx),
                            }))
                            .into_any_element()
                    })
                    .when_some(item.link.clone(), |d, _| d.child(div().flex_none().text_xs().text_color(p.dim).child("↗"))),
            );
        }
        if c.add {
            let on = self.at == Some(At::Add) && (keys_here || self.add.focus_handle(cx).is_focused(window));
            col = col.child(
                div()
                    .id("todo-add")
                    .relative()
                    .flex()
                    .items_center()
                    .gap(rems(0.6))
                    .px(rems(0.5))
                    .py(rems(0.3))
                    .rounded(rems(0.4))
                    .when(on, |d| d.border_1().border_color(with_alpha(p.accent, 0.6)))
                    .when(!on, |d| d.border_1().border_color(gpui::transparent_black()))
                    .child(track(&self.rects, A_ADD))
                    .child(div().flex_none().w(rems(1.4)).text_size(rems(1.15)).text_color(p.dim).child("+"))
                    .child(div().flex_1().child(self.add.clone()))
                    .on_click(cx.listener(|v, _, window, cx| v.ask_add(window, cx))),
            );
        }
        col.into_any_element()
    }

    fn history_el(&self, h: &History, today: &str, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx).clone();
        let mut days = div().flex().flex_col().gap(rems(0.15)).w(rems(13.0)).flex_none().p(rems(0.75)).border_r_1().border_color(p.edge);
        days = days.child(div().text_sm().font_weight(FontWeight::SEMIBOLD).pb(rems(0.5)).child("Todo history"));
        for (i, d) in h.days.iter().enumerate().take(400) {
            let on = h.picked == Some(i);
            let name = today::todo_day(d);
            days = days.child(
                div()
                    .id(("history-day", i))
                    .relative()
                    .flex()
                    .flex_col()
                    .px(rems(0.5))
                    .py(rems(0.3))
                    .rounded(rems(0.4))
                    .cursor_pointer()
                    .when(on, |e| e.bg(with_alpha(p.accent, 0.22)).border_1().border_color(with_alpha(p.accent, 0.6)))
                    .child(track(&self.rects, A_DAY0 + i as u64))
                    .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child(day_label(&name, today)))
                    .child(div().text_xs().text_color(p.dim).child(day_counts(d)))
                    .on_click(cx.listener(move |v, _, _, cx| v.pick_day(i, cx))),
            );
        }
        if h.days.is_empty() {
            days = days.child(div().text_xs().text_color(p.dim).child("No todos yet. Those you add in Today show here, by day."));
        }
        let mut page = div().relative().flex_1().flex().flex_col().gap(rems(1.0)).p(rems(1.0)).child(track(&self.rects, A_DAY_PAGE));
        if let Some((day, todos)) = self.picked_day() {
            page = page.child(div().text_xs().font_weight(FontWeight::SEMIBOLD).text_color(p.dim).child(long_day(&day, None).to_uppercase()));
            match todos {
                None => page = page.child(div().text_sm().text_color(p.dim).child("Reading…")),
                Some(t) if t.done.is_empty() && t.open.is_empty() => page = page.child(div().text_sm().text_color(p.dim).child("No todos that day.")),
                Some(t) => {
                    let mut n = 0u64;
                    for (title, list, done) in [("Done", &t.done, true), ("Left open", &t.open, false)] {
                        if list.is_empty() {
                            continue;
                        }
                        let mut group = div().flex().flex_col().gap(rems(0.3)).child(headline(&p, title, Some(list.len())));
                        let mut card = div().flex().flex_col().p(rems(0.5)).rounded(rems(0.6)).bg(p.surface).border_1().border_color(p.edge);
                        for todo in list.iter() {
                            card = card.child(
                                div()
                                    .relative()
                                    .flex()
                                    .items_center()
                                    .gap(rems(0.6))
                                    .py(rems(0.25))
                                    .child(track(&self.rects, A_HROW0 + n))
                                    .child(div().w(rems(1.4)).text_color(if done { p.done } else { p.dim }).child(if done { "●" } else { "○" }))
                                    .child(div().flex_1().text_sm().text_color(if done { p.dim } else { p.text }).child(todo.text.clone())),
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
            .bg(with_alpha(p.bottom, 0.5))
            .child(
                div()
                    .id("todo-history")
                    .relative()
                    .flex()
                    .flex_col()
                    .w(rems(42.0))
                    .max_w_full()
                    .h(rems(32.0))
                    .max_h_full()
                    .rounded(rems(0.8))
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
                            .gap(rems(1.0))
                            .px(rems(1.0))
                            .py(rems(0.5))
                            .border_t_1()
                            .border_color(p.edge)
                            .child(div().text_xs().text_color(p.dim).child("↑↓ or ←→ days"))
                            .child(div().text_xs().text_color(p.dim).child("esc back"))
                            .child(div().flex_1())
                            .child(
                                div()
                                    .id("todo-history-done")
                                    .relative()
                                    .px(rems(0.8))
                                    .py(rems(0.25))
                                    .rounded(rems(0.4))
                                    .border_1()
                                    .border_color(p.edge)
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
        let p = palette(cx).clone();
        let page = self.shown();
        let day = page.as_ref().map(today::page_day).unwrap_or_default();
        let mut col = div().flex().flex_col().gap(rems(1.4)).w_full().max_w(rems(40.0)).px(rems(1.25)).py(rems(1.0));
        col = col.child(
            div()
                .relative()
                .flex()
                .flex_col()
                .child(track(&self.rects, A_HEADER))
                .child(div().text_xs().font_weight(FontWeight::SEMIBOLD).text_color(p.dim).child(long_day(&day, None).to_uppercase()))
                .child(div().text_size(rems(1.8)).font_weight(FontWeight::BOLD).child("Today")),
        );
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
        };
        let _ = &empty_state;
        for (si, s) in page.iter().flat_map(|p| p.sections.iter()).enumerate().take(20) {
            let mut sec = div().relative().flex().flex_col().gap(rems(0.5)).child(track(&self.rects, A_SECTION0 + si as u64));
            if let Some(t) = s.title.as_deref() {
                let count = (s.id == "done").then(|| list_len(s)).flatten();
                sec = sec.child(headline(&p, t, count));
            }
            if s.id == TODOS
                && let Some(c) = today::checklist(s, TODOS)
            {
                sec = sec.child(self.checklist_el(c, window, cx));
            } else {
                let lines = content::blocks_view(&s.blocks);
                let key = format!("today-{}", s.id);
                let d = Draw { p: &p, ctx: &self.posts, key: &key, rects: &self.rects, node: A_BLOCK0 + 30 * si as u64, inputs: &inputs };
                sec = sec.child(pane_blocks::lines(&lines, &d));
            }
            if let Some(r) = self.refusal.as_ref().filter(|r| r.section == s.id) {
                sec = sec.child(div().relative().text_xs().text_color(p.alert).child(track(&self.rects, A_REFUSED)).child(r.reason.clone()));
            }
            col = col.child(sec);
        }
        if page.is_none() {
            col = col.child(div().text_sm().text_color(p.dim).child("Reading Today…"));
        }
        let history = self.history.as_ref().map(|h| self.history_el(h, &day, cx));
        div()
            .id("today")
            .relative()
            .size_full()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            .child(track(&self.rects, A_ROOT))
            .child(div().id("today-scroll").size_full().overflow_y_scroll().flex().flex_col().items_center().child(col))
            .children(history)
    }
}

/// how many items a section's list has (Done today's count)
fn list_len(s: &pb::TodaySection) -> Option<usize> {
    use pb::__buffa::oneof::block::Family;
    s.blocks.iter().find_map(|b| match &b.family {
        Some(Family::List(l)) => Some(l.items.len()),
        _ => None,
    })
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
        let page = self.shown();
        let day = page.as_ref().map(today::page_day).unwrap_or_default();
        let mut kids = vec![];
        let mut h = Node::new(Role::Heading);
        h.set_label(format!("Today, {}", long_day(&day, None)));
        kids.extend(put(&mut nodes, A_HEADER, h));
        for (si, s) in page.iter().flat_map(|p| p.sections.iter()).enumerate().take(20) {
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
            g.set_label(s.title.clone().unwrap_or_else(|| "Rings".into()));
            g.set_children(sk);
            kids.extend(put(&mut nodes, A_SECTION0 + si as u64, g));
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
        let mut root = Node::new(Role::Group);
        root.set_label("Today");
        root.set_children(kids);
        if let Some(b) = rects.get(&A_ROOT) {
            root.set_bounds(arect(*b));
        }
        nodes.push((NodeId(A_ROOT), root));
        Fragment { root: NodeId(A_ROOT), nodes, focus: None }
    }

    fn act(&mut self, req: &accesskit::ActionRequest, cx: &mut Context<Self>) -> bool {
        let id = req.target_node.0;
        if !(A_ROOT..A_END).contains(&id) {
            return false;
        }
        match (id, req.action) {
            (A_ADD, _) => {
                self.at = Some(At::Add);
                cx.notify();
                true
            }
            (A_EDIT, _) => true,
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

#[cfg(test)]
mod tests;
