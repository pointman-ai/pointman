//! A blocks pane's inputs, as the Swift app's PaneBlocksView has them: buttons (PaneActions), a checklist (PaneChecklist:
//! its ticks, and its rows added, changed, moved and deleted), a form (PaneForm), and a credential, shown here read-only
//! (its name and kind: PaneCredential's form isn't in Next); and what the other blocks take (VEL-103): a table's or a
//! list's row tapped, a list row's swipe actions (its menu, on the Mac), a tab picked, and a list with `more` asking for
//! more at its end. What's done goes to the pane's extension through `Board::pane_input`, as Swift's `pane.input`.
//! What shows early (a tick, a row added or moved, a tab, a form's typing) stays until the answer or the content says
//! otherwise: a refusal takes it back and says why under its block; a form keeps its typing to fix.
//!
//! Each control is drawn with its place in `Seen`, the tile's list of controls in drawing order: Tab's order, and
//! the accessibility node each gets. The view (lib.rs) does what a control does (`PanesView::press`).

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use gpui::{AnyElement, App, Entity, FontWeight, IntoElement, MouseButton, Pixels, Point, Rgba, SharedString, Window, canvas, div, prelude::*, rems};
use next_board::ext_forms::{self, ExtensionForm};
use next_board::pb;
use next_board::{PaneAnswer, PaneInput};
use next_posts::text::with_alpha;
use next_theme::Palette;
use next_ui::accesskit::Role;
use next_ui::{Rects, TextInput, track};
use serde_json::{Map, Value, json};

use crate::content::{Kind, Line};

type Field = pb::input::form::Field;
type FieldKind = pb::input::form::field::Kind;

/// a tile's controls get accessibility nodes up to this many
pub const MAX: usize = 100;

/// A control in a blocks pane, by the ids it's made of, so it stays the same one when the content comes anew.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Control {
    /// an `actions` button
    Button { block: String, button: String },
    /// a button's `confirm` answered: go ahead, or not
    Confirm { block: String, button: String, yes: bool },
    /// a checklist row's tick
    Check { block: String, item: String },
    /// a form's field
    Field { block: String, field: String },
    /// a form's Submit
    Submit { block: String },
    /// a credential's Add (VEL-103): its extension's form, in the app's store sheet
    Credential { block: String },
    /// a `table`'s or `list`'s row (a list's rows, cards or lines): its link opened, else `tap` with its id where the
    /// block takes taps, else (it offers `swipe` actions) its menu
    Row { block: String, item: String },
    /// one of a `tabs` block's tabs: shown at once, and `select` sent
    Tab { block: String, tab: String },
    /// a list with `more`, its end drawn where it's seen: `scroll_end`, once for each length the list has. Never a stop
    /// for Tab (Swift's loader isn't a control)
    More { block: String },
    /// a checklist's field that adds a row
    Add { block: String },
    /// a checklist row's text, being changed in its box
    Edit { block: String, item: String },
    /// an item of a row's menu: a list row's swipe action (its id), or a checklist row's `tick`, `edit`, `up`, `down` or
    /// `delete`
    Menu { block: String, item: String, run: String },
}

impl Control {
    /// Its accessibility identifier (AXIdentifier), the Swift app's where it has one (PaneBlocksView's `pane-button-`,
    /// `pane-submit-`, TodayBlocks' `pane-check-`): the same whatever tile or place the pane is in, so a script finds it.
    pub fn ident(&self) -> String {
        match self {
            Control::Button { block, button } => format!("pane-button-{block}-{button}"),
            Control::Confirm { block, button, yes: true } => format!("pane-confirm-{block}-{button}"),
            Control::Confirm { block, button, yes: false } => format!("pane-cancel-{block}-{button}"),
            Control::Check { block, item } => format!("pane-check-{block}-{item}"),
            Control::Field { block, field } => format!("pane-field-{block}-{field}"),
            Control::Submit { block } => format!("pane-submit-{block}"),
            Control::Credential { block } => format!("pane-credential-{block}"),
            Control::Row { block, item } => format!("pane-row-{block}-{item}"),
            Control::Tab { block, tab } => format!("pane-tab-{block}-{tab}"),
            Control::More { block } => format!("pane-more-{block}"),
            Control::Add { block } => format!("pane-add-{block}"),
            Control::Edit { block, item } => format!("pane-edit-{block}-{item}"),
            Control::Menu { block, item, run } => format!("pane-menu-{block}-{item}-{run}"),
        }
    }

    pub fn block(&self) -> &str {
        match self {
            Control::Button { block, .. }
            | Control::Confirm { block, .. }
            | Control::Check { block, .. }
            | Control::Field { block, .. }
            | Control::Submit { block }
            | Control::Credential { block }
            | Control::Row { block, .. }
            | Control::Tab { block, .. }
            | Control::More { block }
            | Control::Add { block }
            | Control::Edit { block, .. }
            | Control::Menu { block, .. } => block,
        }
    }
}

/// A block's last input and what came of it.
#[derive(Clone, Debug, PartialEq)]
pub struct Sent {
    pub ticket: u64,
    pub input: PaneInput,
    pub answer: PaneAnswer,
}

type Item = pb::input::checklist::Item;

/// A checklist's box that adds a row, and the one a row's text is changed in, among a pane's text boxes by (block, this):
/// a block is a checklist or a form, never both, so these never meet a form's field ids.
pub const ADD_BOX: &str = "+add";
pub const EDIT_BOX: &str = "+edit";

/// a row's text, added or changed, is at most this many characters (Swift's PaneChecklist)
pub const TEXT_MAX: usize = 500;

/// What's been done in one pane's inputs.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PaneState {
    /// each block's last input
    pub sent: HashMap<String, Sent>,
    /// ticks shown before the extension's answer, by (block, item): what shows, and the row's `done` it was made on
    pub ticks: HashMap<(String, String), (bool, bool)>,
    /// a checklist's rows as added, changed, moved or deleted here, by block: (the content's rows it was done on, the rows
    /// shown), shown until the content's rows move from those or the input is refused (Swift's `pending`)
    pub rows: HashMap<String, (Vec<Item>, Vec<Item>)>,
    /// a tab picked here, by block: (the tab, the block's `selected` and tab ids it was picked on), shown while those
    /// are unchanged and until a refusal (Swift's PaneTabs `picked`)
    pub tabs: HashMap<String, (String, Option<String>, Vec<String>)>,
    /// a list with `more`: how many items it had when it last asked for more, by block
    pub more_at: HashMap<String, usize>,
    /// the checklist row whose text is being changed: (block, item)
    pub editing: Option<(String, String)>,
    /// a form's toggles and choices as changed here, by (block, field); its text is in its box (`TextInput`)
    pub values: HashMap<(String, String), String>,
    /// the button whose `confirm` is being asked: (block, button)
    pub confirming: Option<(String, String)>,
}

impl PaneState {
    pub fn waiting(&self) -> bool {
        self.sent.values().any(|s| s.answer == PaneAnswer::Waiting)
    }

    pub fn busy(&self, block: &str) -> bool {
        self.sent.get(block).is_some_and(|s| s.answer == PaneAnswer::Waiting)
    }

    /// A row's tick as shown: one made here, until the content's row moves from what it was made on; else the content's.
    pub fn done(&self, block: &str, item: &pb::input::checklist::Item) -> bool {
        match self.ticks.get(&(block.to_string(), item.id.clone())) {
            Some((shown, basis)) if *basis == item.done => *shown,
            _ => item.done,
        }
    }

    /// A checklist's rows as shown: as changed here while the content's are still what they were changed on.
    pub fn items(&self, block: &str, content: &[Item]) -> Vec<Item> {
        match self.rows.get(block) {
            Some((basis, shown)) if basis.as_slice() == content => shown.clone(),
            _ => content.to_vec(),
        }
    }

    /// A row added, changed, moved or deleted here: shown at once (on the rows as they show now), until the content
    /// moves or the input is refused.
    pub fn change_rows(&mut self, block: &str, content: &[Item], input: &PaneInput) {
        let now = applying(&self.items(block, content), input);
        self.rows.insert(block.to_string(), (content.to_vec(), now));
    }

    /// The tab a tabs block shows: the one picked here while the block is as it was picked on, else its `selected`,
    /// else its first.
    pub fn tab(&self, block: &str, selected: Option<&str>, ids: &[String]) -> Option<String> {
        let picked = self.tabs.get(block).filter(|(_, sel, was)| sel.as_deref() == selected && was.as_slice() == ids).map(|(t, ..)| t.clone());
        picked.or_else(|| selected.map(str::to_string)).or_else(|| ids.first().cloned())
    }

    /// A tab picked here: shown at once; the input that sends it.
    pub fn pick_tab(&mut self, block: &str, tab: &str, selected: Option<&str>, ids: &[String]) -> PaneInput {
        self.tabs.insert(block.to_string(), (tab.to_string(), selected.map(str::to_string), ids.to_vec()));
        PaneInput::Select { block: block.to_string(), value: tab.to_string() }
    }

    /// Whether a list with `more` asks for more now: not while its last input is out, and once for each length.
    pub fn wants_more(&self, block: &str, len: usize) -> bool {
        !self.busy(block) && self.more_at.get(block) != Some(&len)
    }

    /// A row ticked or unticked here: shown at once; the input that sends it.
    pub fn tick(&mut self, block: &str, item: &pb::input::checklist::Item) -> PaneInput {
        let now = !self.done(block, item);
        self.ticks.insert((block.to_string(), item.id.clone()), (now, item.done));
        PaneInput::Check { block: block.to_string(), item: item.id.clone(), done: now }
    }

    /// An input went (or couldn't: `Err`, said as a refusal).
    pub fn sent(&mut self, input: PaneInput, ticket: Result<u64, String>) {
        let block = input.block().to_string();
        let (ticket, answer) = match ticket {
            Ok(t) => (t, PaneAnswer::Waiting),
            Err(why) => (0, PaneAnswer::Refused(why)),
        };
        if matches!(answer, PaneAnswer::Refused(_)) {
            self.take_back(&block);
        }
        self.sent.insert(block, Sent { ticket, input, answer });
    }

    /// What came of a block's input. A refusal takes back what the block showed early (its ticks, its rows changed, its
    /// tab picked); a form taken starts again from the content (its typing goes: true, so the view empties its boxes), as
    /// Swift's PaneForm does. No answer in time (lapsed): a checklist's tick or rows go back, and a button, a form or a
    /// tab just stops waiting, saying nothing and keeping what it shows.
    pub fn answered(&mut self, block: &str, answer: PaneAnswer) -> bool {
        let Some(s) = self.sent.get_mut(block) else { return false };
        s.answer = answer.clone();
        match answer {
            PaneAnswer::Refused(_) => {
                self.take_back(block);
                false
            }
            PaneAnswer::Lapsed
                if matches!(s.input, PaneInput::Check { .. } | PaneInput::Add { .. } | PaneInput::EditText { .. } | PaneInput::Reorder { .. } | PaneInput::Delete { .. }) =>
            {
                self.ticks.retain(|(b, _), _| b != block);
                self.rows.remove(block);
                false
            }
            PaneAnswer::Taken if matches!(s.input, PaneInput::Submit { .. }) => {
                self.values.retain(|(b, _), _| b != block);
                true
            }
            _ => false,
        }
    }

    fn take_back(&mut self, block: &str) {
        self.ticks.retain(|(b, _), _| b != block);
        self.rows.remove(block);
        self.tabs.remove(block);
    }

    /// A toggle or a choice as it shows: changed here, else the field's own value.
    pub fn value(&self, block: &str, f: &Field) -> Option<String> {
        self.values.get(&(block.to_string(), f.id.clone())).cloned().or_else(|| f.value.clone().filter(|v| !v.is_empty()))
    }
}

/// A checklist's rows once `input` is done to them, as their owner will do it (Swift's `Checklist.applying`): ticked or
/// not; added (its id `new:` and the text until the owner names it), after the row it names, else after the last open
/// one; its text changed; moved just before or after another; deleted. A row that isn't there changes nothing.
pub fn applying(items: &[Item], input: &PaneInput) -> Vec<Item> {
    let mut items = items.to_vec();
    let at = |items: &[Item], id: &str| items.iter().position(|i| i.id == id);
    match input {
        PaneInput::Check { item, done, .. } => {
            if let Some(i) = at(&items, item) {
                items[i].done = *done;
            }
        }
        PaneInput::Add { text, after, .. } => {
            let new = Item { id: format!("new:{text}"), text: text.clone(), ..Default::default() };
            let i = match after.as_deref().and_then(|a| at(&items, a)) {
                Some(i) => i + 1,
                None => items.iter().rposition(|i| !i.done).map_or(0, |i| i + 1),
            };
            items.insert(i, new);
        }
        PaneInput::EditText { item, text, .. } => {
            if let Some(i) = at(&items, item) {
                items[i].text = text.clone();
            }
        }
        PaneInput::Reorder { item, before, after, .. } => {
            if let Some(i) = at(&items, item) {
                let moving = items.remove(i);
                let to = match (before.as_deref().and_then(|b| at(&items, b)), after.as_deref().and_then(|a| at(&items, a))) {
                    (Some(j), _) => j,
                    (None, Some(j)) => j + 1,
                    (None, None) => i,
                };
                items.insert(to, moving);
            }
        }
        PaneInput::Delete { item, .. } => items.retain(|i| &i.id != item),
        _ => {}
    }
    items
}

/// A row's text as it's sent, added or changed: trimmed, at most `TEXT_MAX` characters; None when nothing's left.
pub fn row_text(typed: &str) -> Option<String> {
    let t: String = typed.trim().chars().take(TEXT_MAX).collect();
    (!t.is_empty()).then_some(t)
}

/// The input that moves a checklist's row one place up (-1) or down (1): just before the one above, or just after the
/// one below (Swift's `move(_:by:)`); None at either end.
pub fn step_row(block: &str, items: &[Item], item: &str, by: i32) -> Option<PaneInput> {
    let i = items.iter().position(|x| x.id == item)?;
    let other = items.get(i.checked_add_signed(by as isize)?)?.id.clone();
    let (before, after) = if by < 0 { (Some(other), None) } else { (None, Some(other)) };
    Some(PaneInput::Reorder { block: block.to_string(), item: item.to_string(), before, after })
}

/// A checklist row's menu, as Swift's: Done (or Not done), Edit, Move up and Move down (with `reorder`; greyed at either
/// end), then Delete under a line: (words, its `run`, usable, a line over it).
pub fn check_menu(items: &[Item], item: &str, done: bool, reorder: bool) -> Vec<(String, String, bool, bool)> {
    let Some(i) = items.iter().position(|x| x.id == item) else { return vec![] };
    let mut out = vec![(if done { "Not done" } else { "Done" }.to_string(), "tick".to_string(), true, false), ("Edit".into(), "edit".into(), true, false)];
    if reorder {
        out.push(("Move up".into(), "up".into(), i > 0, false));
        out.push(("Move down".into(), "down".into(), i + 1 < items.len(), false));
    }
    out.push(("Delete".into(), "delete".into(), true, true));
    out
}

/// A form's values by field id, as Swift's PaneForm sends them: text as typed; a choice's or vault item's name, null
/// with none; true or false; a number, null if it isn't one. `text` gives a text or number field's typing.
pub fn form_values(block: &str, form: &pb::input::Form, state: &PaneState, text: impl Fn(&str) -> String) -> Map<String, Value> {
    let mut out = Map::new();
    for f in &form.fields {
        let v = match f.kind.as_known() {
            Some(FieldKind::KIND_TOGGLE) => json!(state.value(block, f).as_deref() == Some("true")),
            Some(FieldKind::KIND_SELECT) | Some(FieldKind::KIND_SECRET_REF) => state.value(block, f).map(Value::String).unwrap_or(Value::Null),
            Some(FieldKind::KIND_NUMBER) => number(&text(&f.id)).unwrap_or(Value::Null),
            _ => Value::String(text(&f.id)),
        };
        out.insert(f.id.clone(), v);
    }
    out
}

/// "3" as 3, "2.5" as 2.5; None for what isn't a number
fn number(s: &str) -> Option<Value> {
    let n: f64 = s.trim().parse().ok().filter(|n: &f64| n.is_finite())?;
    Some(if n.fract() == 0.0 && n.abs() < 1e15 { json!(n as i64) } else { json!(n) })
}

/// Whether a form can go: every number field holds a number or nothing (Swift's `fits`).
pub fn fits(form: &pb::input::Form, text: impl Fn(&str) -> String) -> bool {
    form.fields.iter().all(|f| f.kind.as_known() != Some(FieldKind::KIND_NUMBER) || { let t = text(&f.id); t.trim().is_empty() || number(&t).is_some() })
}

/// whether a field is typed into (text or number), not picked or switched
pub fn typed(f: &Field) -> bool {
    !matches!(f.kind.as_known(), Some(FieldKind::KIND_TOGGLE) | Some(FieldKind::KIND_SELECT) | Some(FieldKind::KIND_SECRET_REF))
}

/// A field's choices: its own, else (a secret-ref with none) the vault's names.
pub fn choices<'a>(f: &'a Field, vault: &'a [String]) -> &'a [String] {
    if f.choices.is_empty() && f.kind.as_known() == Some(FieldKind::KIND_SECRET_REF) { vault } else { &f.choices }
}

/// The choice `by` steps from `now` (none: the first, or the last going back).
pub fn step_choice(choices: &[String], now: Option<&str>, by: i32) -> Option<String> {
    if choices.is_empty() {
        return None;
    }
    let n = choices.len() as i32;
    let at = match now.and_then(|v| choices.iter().position(|c| c == v)) {
        Some(i) => (i as i32 + by).rem_euclid(n),
        None if by < 0 => n - 1,
        None => 0,
    };
    Some(choices[at as usize].clone())
}

/// Every input block in a pane's lines, in stacks and every tab too: (its block name, the input).
pub fn each_input<'a>(lines: &'a [Line], out: &mut Vec<(&'a str, &'a pb::Input)>) {
    for l in lines {
        match l {
            Line::Input(_, i, name) => out.push((name.as_str(), i)),
            Line::Stack { children, .. } => each_input(children, out),
            Line::Tabs { tabs, .. } => {
                for t in tabs {
                    each_input(&t.lines, out);
                }
            }
            _ => {}
        }
    }
}

/// A pane's block by its name, among its lines, in stacks and every tab too: the one a control says it's from.
pub fn find_block<'a>(lines: &'a [Line], name: &str) -> Option<&'a Line> {
    for l in lines {
        let here = match l {
            Line::Input(_, _, n) | Line::Chart(_, _, n) | Line::List(_, _, n) | Line::Tabs { name: n, .. } => n == name,
            _ => false,
        };
        if here {
            return Some(l);
        }
        let inner = match l {
            Line::Stack { children, .. } => find_block(children, name),
            Line::Tabs { tabs, .. } => tabs.iter().find_map(|t| find_block(&t.lines, name)),
            _ => None,
        };
        if inner.is_some() {
            return inner;
        }
    }
    None
}

/// A checklist line's checklist.
pub fn checklist_of(l: &Line) -> Option<&pb::input::Checklist> {
    use pb::__buffa::oneof::input::Kind as K;
    match l {
        Line::Input(_, i, _) => match &i.kind {
            Some(K::Checklist(c)) => Some(&**c),
            _ => None,
        },
        _ => None,
    }
}

/// One control as drawn: for Tab (`control` set and not `disabled`) and for a screen reader.
#[derive(Clone, Debug, PartialEq)]
pub struct Seen {
    /// None: there to read, not to use (a credential)
    pub control: Option<Control>,
    /// its accessibility identifier: `Control::ident`, else `pane-credential-<block>`, `pane-refused-<block>` (Swift's)
    /// or `pane-answer-<block>`
    pub ident: String,
    pub role: Role,
    pub label: String,
    pub value: Option<String>,
    pub toggled: Option<bool>,
    pub disabled: bool,
    /// a tab: whether it's the one shown
    pub selected: Option<bool>,
    /// it has a menu (a right-click, VoiceOver's Show Menu): a checklist's row, a list row that offers `swipe`
    pub menu: bool,
}

/// What's done to a control besides pressing it.
#[derive(Clone, Debug, PartialEq)]
pub enum Gesture {
    /// its menu, right-clicked there (in the window's points): a checklist's row (its `Check`), a list's row (its `Row`)
    Menu(Control, Point<Pixels>),
    /// a checklist's row dragged onto another, to go just before it (Swift's Reorder drop)
    Drop { block: String, item: String, on: String },
    /// a checklist row's own link, its words clicked
    Open(String),
}

/// A checklist's row being dragged: its block, its id, and its words for what follows the pointer.
#[derive(Clone, Debug)]
pub struct RowDrag {
    pub block: String,
    pub item: String,
    pub text: String,
}

/// What follows the pointer while a checklist's row is dragged.
pub struct RowGhost(pub String);

impl gpui::Render for RowGhost {
    fn render(&mut self, _: &mut Window, cx: &mut gpui::Context<Self>) -> impl IntoElement {
        let p = next_theme::palette(cx).clone();
        div().px_2().py_1().rounded_md().bg(p.surface).border_1().border_color(p.accent).text_color(p.text).child(self.0.clone())
    }
}

/// What a pane's inputs are drawn with, beside `blocks::Draw`.
pub struct InputDraw<'a> {
    pub state: &'a PaneState,
    /// the control the keys are on, if it's in this tile
    pub at: Option<&'a Control>,
    /// this pane's text and number boxes, by (block, field), each with its text as the view last read it
    pub texts: &'a HashMap<(String, String), (Entity<TextInput>, String)>,
    /// this tile's controls, filled as they're drawn
    pub seen: &'a RefCell<Vec<Seen>>,
    pub rects: &'a Rects,
    /// the first control's accessibility node; the rest follow, up to `MAX`
    pub node: u64,
    /// a control clicked
    pub act: Rc<dyn Fn(Control, &mut Window, &mut App)>,
    /// false while the pane's machine is away: drawn, but nothing can be used
    pub live: bool,
    /// the vault's item names, for a secret-ref field that names none of its own
    pub vault: &'a [String],
    /// VEL-103: what extensions need from a person (`Board::extension_forms`), for a credential's Add
    pub forms: &'a [ExtensionForm],
    /// the pane's extension and its machine, if it says: whose credential it asks for
    pub source: Option<(&'a str, Option<&'a str>)>,
    /// a menu asked for, a row dropped on another, a row's link opened
    pub gesture: Rc<dyn Fn(Gesture, &mut Window, &mut App)>,
}

impl InputDraw<'_> {
    /// Notes a control drawn; its node's bounds come from the element `track` gives.
    pub(crate) fn put(&self, s: Seen) -> Option<AnyElement> {
        let mut seen = self.seen.borrow_mut();
        let n = seen.len();
        seen.push(s);
        (n < MAX).then(|| track(self.rects, self.node + n as u64).into_any_element())
    }

    pub(crate) fn on(&self, c: &Control) -> bool {
        self.at == Some(c)
    }

    pub(crate) fn click(&self, c: Control) -> impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static {
        let act = self.act.clone();
        move |_, window, cx| act(c.clone(), window, cx)
    }
}

fn button(p: &Palette, id: SharedString, label: String, color: Rgba, on: bool, enabled: bool) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .relative()
        .px(rems(0.7))
        .py(rems(0.35))
        .rounded(rems(0.5))
        .border_1()
        .border_color(if on { p.accent } else { with_alpha(color, 0.6) })
        .when(on, |d| d.bg(with_alpha(p.accent, 0.14)))
        .when(!on, |d| d.bg(p.surface))
        .text_color(color)
        .text_size(rems(0.8125))
        .when(!enabled, |d| d.opacity(0.55))
        .when(enabled, |d| d.cursor_pointer())
        .child(label)
}

/// the line under a block, what came of its last input: its words and colour
fn answer_words(p: &Palette, kind: Kind, sent: Option<&Sent>) -> Option<(String, Rgba)> {
    let s = sent?;
    Some(match (&s.answer, kind) {
        (PaneAnswer::Waiting, Kind::Actions) => ("Working…".to_string(), p.dim),
        (PaneAnswer::Waiting, Kind::Form) => ("Sending…".to_string(), p.dim),
        (PaneAnswer::Taken, Kind::Actions) => ("✓ Done".to_string(), p.done),
        (PaneAnswer::Taken, Kind::Form) => ("✓ Sent".to_string(), p.done),
        (PaneAnswer::Refused(why), _) => (format!("⚠ {why}"), p.alert),
        _ => return None,
    })
}

/// One input block, as it can be used here (or greyed, its machine away).
pub fn draw(kind: Kind, i: &pb::Input, block: &str, p: &Palette, key: &SharedString, d: &InputDraw) -> AnyElement {
    use pb::__buffa::oneof::input::Kind as K;
    let body = match &i.kind {
        Some(K::Actions(a)) => actions(a, block, p, key, d),
        Some(K::Checklist(c)) => checklist(c, block, p, key, d),
        Some(K::Form(f)) => form(f, block, p, key, d),
        Some(K::Credential(c)) => credential(c, block, p, key, d),
        None => div().into_any_element(),
    };
    with_answer(body, kind, block, p, key, d)
}

/// A block, and what came of its last input said under it (and to a screen reader, as a status): an input block's, and
/// a table's, list's or tabs block's refusal (Swift's `pane-refused-`, under any block).
pub fn with_answer(body: AnyElement, kind: Kind, block: &str, p: &Palette, key: &SharedString, d: &InputDraw) -> AnyElement {
    let refused = matches!(d.state.sent.get(block).map(|s| &s.answer), Some(PaneAnswer::Refused(_)));
    let answer = answer_words(p, kind, d.state.sent.get(block)).map(|(text, color)| {
        let ident = format!("pane-{}-{block}", if refused { "refused" } else { "answer" });
        let node = d.put(Seen { control: None, ident, role: Role::Status, label: text.clone(), value: None, toggled: None, disabled: true, selected: None, menu: false });
        div().id(SharedString::from(format!("{key}-answer"))).relative().text_xs().text_color(color).children(node).child(text)
    });
    match answer {
        Some(a) => div().flex().flex_col().gap(rems(0.3)).child(body).child(a).into_any_element(),
        None => body,
    }
}

/// What a list's or table's row is, to make it a control: its id, its words, its link, how many `swipe` actions it
/// offers.
pub struct RowOf<'a> {
    pub id: &'a str,
    pub label: String,
    pub link: bool,
    pub swipe: usize,
}

/// A list's or table's row made a control, as Swift's PaneList, PaneCardList, PaneLines and PostTable make theirs: a row
/// that opens something (its link, or `tap` where the block takes taps) is a button, clicked or with Space or ↩; one
/// that offers `swipe` actions has them in its menu (a right-click, VoiceOver's Show Menu, or Space or ↩ on a row that
/// opens nothing). `ident` is Swift's for it (`pane-row-`, `pane-card-`, `pane-line-`). A row that does neither is left
/// as it is. A row with a link keeps its own click (the drawer's, opening it); `tap` adds the click that sends.
pub fn row(el: gpui::Stateful<gpui::Div>, block: &str, r: RowOf, tap: bool, ident: String, p: &Palette, d: &InputDraw) -> gpui::Stateful<gpui::Div> {
    let opens = r.link || tap;
    if !opens && r.swipe == 0 {
        return el;
    }
    let c = Control::Row { block: block.into(), item: r.id.into() };
    let role = if opens { Role::Button } else { Role::ListItem };
    let node = d.put(Seen { control: Some(c.clone()), ident, role, label: r.label, value: None, toggled: None, disabled: !d.live, selected: None, menu: d.live && r.swipe > 0 });
    let on = d.on(&c);
    let gesture = d.gesture.clone();
    let menu_of = c.clone();
    el.relative()
        .children(node)
        // the keys' mark, over the row's own look (a card has its ground and edge)
        .when(on, |e| e.child(div().absolute().top_0().left_0().size_full().rounded(rems(0.4)).border_2().border_color(p.accent)))
        .when(tap && !r.link && d.live, |e| e.cursor_pointer().on_click(d.click(c.clone())))
        .when(r.swipe > 0 && d.live, |e| {
            e.on_mouse_down(MouseButton::Right, move |ev: &gpui::MouseDownEvent, window, cx| gesture(Gesture::Menu(menu_of.clone(), ev.position), window, cx))
        })
}

/// A tab's head made a control (Swift's PaneTabs button, `pane-tab-<block>-<tab>`): a click, Space or ↩ picks it.
pub fn tab(el: gpui::Stateful<gpui::Div>, block: &str, id: &str, title: &str, on_shown: bool, p: &Palette, d: &InputDraw) -> gpui::Stateful<gpui::Div> {
    let c = Control::Tab { block: block.into(), tab: id.into() };
    let node = d.put(Seen { control: Some(c.clone()), ident: c.ident(), role: Role::Tab, label: title.to_string(), value: None, toggled: None, disabled: !d.live, selected: Some(on_shown), menu: false });
    el.relative()
        .children(node)
        .when(d.on(&c), |e| e.border_1().border_color(p.accent))
        .when(d.live, |e| e.cursor_pointer().on_click(d.click(c.clone())))
}

/// A list with `more`, at its end: Swift's loader, and once it's drawn where it can be seen (in its pane's scroll), the
/// view asks for more (`Control::More`: `scroll_end`, once for each length the list has), as PaneList's loader asks
/// when it appears.
pub fn more(block: &str, p: &Palette, key: &SharedString, d: &InputDraw) -> AnyElement {
    let node = d.put(Seen {
        control: None,
        ident: format!("pane-more-{block}"),
        role: Role::ProgressIndicator,
        label: "Loading more".into(),
        value: None,
        toggled: None,
        disabled: true,
        selected: None,
        menu: false,
    });
    let (act, live, c) = (d.act.clone(), d.live, Control::More { block: block.into() });
    let seen = canvas(
        |_, _, _| (),
        move |bounds, _, window, cx| {
            if live && window.content_mask().bounds.intersects(&bounds) {
                let (act, c) = (act.clone(), c.clone());
                window.defer(cx, move |window, cx| act(c, window, cx));
            }
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full();
    div()
        .id(SharedString::from(format!("{key}-more")))
        .relative()
        .flex()
        .justify_center()
        .py(rems(0.5))
        .text_xs()
        .text_color(p.dim)
        .children(node)
        .child(seen)
        .child("Loading more…")
        .into_any_element()
}

/// Buttons: a tap sends `tap` with the button's id, after its `confirm` is answered. While it's out, the buttons wait.
fn actions(a: &pb::input::Actions, block: &str, p: &Palette, key: &SharedString, d: &InputDraw) -> AnyElement {
    let busy = d.state.busy(block);
    let tapped = d.state.sent.get(block).and_then(|s| match &s.input {
        PaneInput::Tap { value, .. } => Some(value.clone()),
        _ => None,
    });
    let mut row = div().flex().flex_wrap().gap(rems(0.5));
    for b in &a.buttons {
        let c = Control::Button { block: block.into(), button: b.id.clone() };
        let enabled = d.live && !busy;
        let label = if busy && tapped.as_deref() == Some(b.id.as_str()) { format!("{}…", b.title) } else { b.title.clone() };
        let color = if b.tone.to_i32() == 0 { p.accent } else { next_posts::blocks::tone_color(p, b.tone.to_i32()) };
        let node = d.put(Seen { control: Some(c.clone()), ident: c.ident(), role: Role::Button, label: b.title.clone(), value: None, toggled: None, disabled: !enabled, selected: None, menu: false });
        row = row.child(
            button(p, SharedString::from(format!("{key}-btn-{}", b.id)), label, color, d.on(&c), enabled)
                .children(node)
                .when(enabled, |e| e.on_click(d.click(c.clone()))),
        );
    }
    let mut col = div().flex().flex_col().gap(rems(0.4)).child(row);
    if let Some((_, asked)) = d.state.confirming.as_ref().filter(|(b, _)| b == block) {
        if let Some(b) = a.buttons.iter().find(|b| &b.id == asked) {
            let mut ask = div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(rems(0.5))
                .p(rems(0.5))
                .rounded(rems(0.5))
                .bg(with_alpha(p.warm, 0.12))
                .child(div().text_sm().child(b.confirm.clone().unwrap_or_default()));
            for (yes, label, color) in [(true, b.title.clone(), if b.tone.to_i32() == 4 { p.alert } else { p.accent }), (false, "Cancel".to_string(), p.text)] {
                let c = Control::Confirm { block: block.into(), button: b.id.clone(), yes };
                let node = d.put(Seen { control: Some(c.clone()), ident: c.ident(), role: Role::Button, label: if yes { label.clone() } else { format!("Cancel {}", b.title) }, value: None, toggled: None, disabled: false, selected: None, menu: false });
                ask = ask.child(
                    button(p, SharedString::from(format!("{key}-ask-{yes}")), label, color, d.on(&c), true).children(node).on_click(d.click(c.clone())),
                );
            }
            col = col.child(ask);
        }
    }
    col.into_any_element()
}

/// Rows with a tick, as Swift's PaneChecklist: a click on the tick or Space ticks it at once and sends `check` or
/// `uncheck`; a click on the words opens the row's own link, else (as ↩ does) changes its text in a box, where ↩ sends
/// `edit` and Esc leaves it; its menu (a right-click, VoiceOver's Show Menu) ticks it, edits it, moves it up or down (with
/// `reorder`) and deletes it, as ⌥⌘↑ ⌥⌘↓ and ⌘⌫ do; with `reorder`, a row dragged onto another goes just before it; with
/// `add`, a field at the end adds one (↩). Each shows at once, on the rows as they show; a refusal takes it back.
fn checklist(c: &pb::input::Checklist, block: &str, p: &Palette, key: &SharedString, d: &InputDraw) -> AnyElement {
    let items = d.state.items(block, &c.items);
    let editing = d.state.editing.as_ref().filter(|(b, _)| b == block).map(|(_, i)| i.clone());
    let boxed = |which: &str| d.texts.get(&(block.to_string(), which.to_string()));
    let mut col = div().flex().flex_col().gap(rems(0.25));
    for it in &items {
        let ctl = Control::Check { block: block.into(), item: it.id.clone() };
        let done = d.state.done(block, it);
        let node = d.put(Seen { control: Some(ctl.clone()), ident: ctl.ident(), role: Role::CheckBox, label: it.text.clone(), value: None, toggled: Some(done), disabled: !d.live, selected: None, menu: d.live });
        let on = d.on(&ctl);
        let here = editing.as_deref() == Some(it.id.as_str());
        let tick = div()
            .id(SharedString::from(format!("{key}-tick-{}", it.id)))
            .flex_none()
            .text_color(if done { p.done } else { p.dim })
            .child(if done { "☑" } else { "☐" })
            .when(d.live, |e| e.cursor_pointer().on_click(d.click(ctl.clone())));
        let words: AnyElement = match boxed(EDIT_BOX).filter(|_| here && d.live) {
            Some((text_box, typed)) => {
                let ec = Control::Edit { block: block.into(), item: it.id.clone() };
                let enode = d.put(Seen { control: Some(ec.clone()), ident: ec.ident(), role: Role::TextInput, label: it.text.clone(), value: Some(typed.clone()), toggled: None, disabled: false, selected: None, menu: false });
                div()
                    .id(SharedString::from(format!("{key}-edit-{}", it.id)))
                    .relative()
                    .flex_1()
                    .min_w_0()
                    .px(rems(0.3))
                    .rounded(rems(0.3))
                    .border_1()
                    .border_color(p.accent)
                    .children(enode)
                    .child(text_box.clone())
                    .into_any_element()
            }
            None => {
                let (link, gesture, edit) = (it.link.clone(), d.gesture.clone(), Control::Edit { block: block.into(), item: it.id.clone() });
                let act = d.act.clone();
                div()
                    .id(SharedString::from(format!("{key}-words-{}", it.id)))
                    .flex_1()
                    .min_w_0()
                    .when(done, |e| e.text_color(p.dim).line_through())
                    .child(it.text.clone())
                    .when(d.live, |e| {
                        e.cursor_pointer().on_click(move |_, window, cx| match &link {
                            Some(l) => gesture(Gesture::Open(l.clone()), window, cx),
                            None => act(edit.clone(), window, cx),
                        })
                    })
                    .into_any_element()
            }
        };
        let (gesture, menu_of) = (d.gesture.clone(), ctl.clone());
        let drags = c.reorder && d.live && !here;
        let drag = RowDrag { block: block.into(), item: it.id.clone(), text: it.text.clone() };
        let (drop_gesture, drop_block, drop_on) = (d.gesture.clone(), block.to_string(), it.id.clone());
        let hi = with_alpha(p.accent, 0.14);
        col = col.child(
            div()
                .id(SharedString::from(format!("{key}-check-{}", it.id)))
                .relative()
                .flex()
                .items_center()
                .gap(rems(0.5))
                .px(rems(0.3))
                .rounded(rems(0.4))
                .text_sm()
                .when(on, |e| e.bg(hi))
                .when(!d.live, |e| e.opacity(0.55))
                .when(d.live, |e| {
                    e.on_mouse_down(MouseButton::Right, move |ev: &gpui::MouseDownEvent, window, cx| gesture(Gesture::Menu(menu_of.clone(), ev.position), window, cx))
                })
                .when(drags, |e| {
                    e.on_drag(drag, |r: &RowDrag, _, _, cx| cx.new(|_| RowGhost(r.text.clone())))
                        .drag_over::<RowDrag>(move |s, _, _, _| s.bg(hi))
                        .on_drop(move |r: &RowDrag, window, cx| {
                            if r.block == drop_block {
                                drop_gesture(Gesture::Drop { block: r.block.clone(), item: r.item.clone(), on: drop_on.clone() }, window, cx)
                            }
                        })
                })
                .children(node)
                .child(tick)
                .child(words),
        );
    }
    if c.add {
        let ac = Control::Add { block: block.into() };
        let words = c.placeholder.clone().filter(|w| !w.is_empty()).unwrap_or_else(|| "Add…".into());
        let typed = boxed(ADD_BOX).map(|t| t.1.clone()).unwrap_or_default();
        let node = d.put(Seen { control: Some(ac.clone()), ident: ac.ident(), role: Role::TextInput, label: words.clone(), value: Some(typed), toggled: None, disabled: !d.live, selected: None, menu: false });
        let on = d.on(&ac);
        let act = d.act.clone();
        col = col.child(
            div()
                .id(SharedString::from(format!("{key}-add")))
                .relative()
                .flex()
                .items_center()
                .gap(rems(0.5))
                .px(rems(0.3))
                .rounded(rems(0.4))
                .text_sm()
                .border_1()
                .border_color(if on { p.accent.into() } else { gpui::transparent_black() })
                .children(node)
                .child(div().flex_none().text_color(p.dim).child("＋"))
                .child(match boxed(ADD_BOX).filter(|_| d.live) {
                    Some((text_box, _)) => div().flex_1().min_w_0().child(text_box.clone()).into_any_element(),
                    None => div().flex_1().text_color(p.dim).opacity(0.7).child(words).into_any_element(),
                })
                .when(d.live, |e| e.on_mouse_down(MouseButton::Left, move |_, window, cx| act(ac.clone(), window, cx))),
        );
    }
    col.into_any_element()
}

/// A form: text and numbers typed in next-ui's box, a toggle switched, a choice stepped through; Submit (or ↩ in a
/// box) sends `submit` with every field's value. A secret-ref names a vault item, never a secret.
fn form(f: &pb::input::Form, block: &str, p: &Palette, key: &SharedString, d: &InputDraw) -> AnyElement {
    let busy = d.state.busy(block);
    let text = |id: &str| d.texts.get(&(block.to_string(), id.to_string())).map(|t| t.1.clone()).unwrap_or_default();
    let mut col = div().flex().flex_col().gap(rems(0.5)).p(rems(0.75)).rounded(rems(0.6)).bg(p.surface).border_1().border_color(p.edge);
    for x in &f.fields {
        let c = Control::Field { block: block.into(), field: x.id.clone() };
        let label = if x.label.is_empty() { x.id.clone() } else { x.label.clone() };
        let on = d.on(&c);
        let caption = div().text_xs().text_color(p.dim).child(label.clone());
        let id = SharedString::from(format!("{key}-field-{}", x.id));
        let el: AnyElement = match x.kind.as_known() {
            Some(FieldKind::KIND_TOGGLE) => {
                let yes = d.state.value(block, x).as_deref() == Some("true");
                let node = d.put(Seen { control: Some(c.clone()), ident: c.ident(), role: Role::CheckBox, label: label.clone(), value: None, toggled: Some(yes), disabled: !d.live, selected: None, menu: false });
                div()
                    .flex()
                    .items_center()
                    .gap(rems(0.5))
                    .text_sm()
                    .child(div().flex_1().child(label.clone()))
                    .child(button(p, id, if yes { "On".into() } else { "Off".into() }, if yes { p.done } else { p.dim }, on, d.live).children(node).when(d.live, |e| e.on_click(d.click(c.clone()))))
                    .into_any_element()
            }
            Some(FieldKind::KIND_SELECT) | Some(FieldKind::KIND_SECRET_REF) => {
                let secret = x.kind.as_known() == Some(FieldKind::KIND_SECRET_REF);
                let shown = d.state.value(block, x);
                let node = d.put(Seen { control: Some(c.clone()), ident: c.ident(), role: Role::ComboBox, label: label.clone(), value: shown.clone(), toggled: None, disabled: !d.live, selected: None, menu: false });
                let words = format!("{}{} ▾", if secret { "🔑 " } else { "" }, shown.clone().unwrap_or_else(|| "Choose…".into()));
                div()
                    .flex()
                    .flex_col()
                    .gap(rems(0.15))
                    .child(caption)
                    .child(div().flex().child(button(p, id, words, if shown.is_some() { p.text } else { p.dim }, on, d.live).children(node).when(d.live, |e| e.on_click(d.click(c.clone())))))
                    .into_any_element()
            }
            _ => {
                let typed = text(&x.id);
                let node = d.put(Seen { control: Some(c.clone()), ident: c.ident(), role: Role::TextInput, label: label.clone(), value: Some(typed.clone()), toggled: None, disabled: !d.live, selected: None, menu: false });
                let wrong = x.kind.as_known() == Some(FieldKind::KIND_NUMBER) && !typed.trim().is_empty() && number(&typed).is_none();
                let boxed = div()
                    .id(id)
                    .relative()
                    .px(rems(0.5))
                    .py(rems(0.2))
                    .rounded(rems(0.4))
                    .border_1()
                    .border_color(if on { p.accent } else { p.edge })
                    .text_size(rems(0.8125))
                    .children(node)
                    .when(!d.live, |e| e.opacity(0.55))
                    .children(d.live.then(|| d.texts.get(&(block.to_string(), x.id.clone())).map(|t| t.0.clone())).flatten())
                    .when(!d.live, |e| e.child(x.value.clone().unwrap_or_default()))
                    .when(d.live, |e| {
                        let act = d.act.clone();
                        let c = c.clone();
                        e.on_mouse_down(gpui::MouseButton::Left, move |_, window, cx| act(c.clone(), window, cx))
                    });
                div()
                    .flex()
                    .flex_col()
                    .gap(rems(0.15))
                    .child(caption)
                    .child(boxed)
                    .when(wrong, |e| e.child(div().text_xs().text_color(p.alert).child("A number")))
                    .into_any_element()
            }
        };
        col = col.child(el);
    }
    let c = Control::Submit { block: block.into() };
    let ok = fits(f, text);
    let enabled = d.live && !busy && ok;
    let title = if f.submit.is_empty() { "Submit".to_string() } else { f.submit.clone() };
    let node = d.put(Seen { control: Some(c.clone()), ident: c.ident(), role: Role::Button, label: title.clone(), value: None, toggled: None, disabled: !enabled, selected: None, menu: false });
    let label = if busy { "Sending…".to_string() } else { title };
    col.child(
        div().flex().justify_end().child(
            button(p, SharedString::from(format!("{key}-submit")), label, p.accent, d.on(&c), enabled)
                .font_weight(FontWeight::SEMIBOLD)
                .children(node)
                .when(enabled, |e| e.on_click(d.click(c.clone()))),
        ),
    )
    .into_any_element()
}

/// The form a credential block asks for: its extension's, on its pane's machine if a node there asks for it.
pub fn credential_form<'a>(c: &pb::input::Credential, forms: &'a [ExtensionForm], source: Option<(&str, Option<&str>)>) -> Option<&'a ExtensionForm> {
    let (ext, machine) = source?;
    ext_forms::find(forms, ext, &c.form, machine)
}

/// "For linear on mac-m4": whose form it is, and where (Swift's PaneCredentialBlock.whose); no machine, no "on".
pub fn credential_whose(source: Option<(&str, Option<&str>)>) -> Option<String> {
    let (ext, machine) = source.filter(|(e, _)| !e.is_empty())?;
    Some(match machine {
        Some(m) => format!("For {ext} on {m}"),
        None => format!("For {ext}"),
    })
}

/// A credential, as Swift's PaneCredentialBlock: Add a <form>, which opens the app's store sheet on its extension's
/// form (a label when its item has one, the value checked against its pattern, sealed on this device), and once it's
/// stored sends `tap {value: "added"}`. Where no node has said what the extension needs, why not. Then whose it is.
/// No value is ever shown here.
fn credential(c: &pb::input::Credential, block: &str, p: &Palette, key: &SharedString, d: &InputDraw) -> AnyElement {
    let found = credential_form(c, d.forms, d.source);
    let mut col = div().flex().flex_col().gap(rems(0.3));
    match found {
        Some(f) => {
            let title = if c.title.is_empty() { format!("Add a {}", f.form.title) } else { c.title.clone() };
            let ctl = Control::Credential { block: block.into() };
            let enabled = d.live && !d.state.busy(block);
            let node = d.put(Seen { control: Some(ctl.clone()), ident: ctl.ident(), role: Role::Button, label: title.clone(), value: None, toggled: None, disabled: !enabled, selected: None, menu: false });
            col = col.child(
                div().flex().child(
                    button(p, SharedString::from(format!("{key}-credential")), format!("🔑 {title}"), p.accent, d.on(&ctl), enabled)
                        .children(node)
                        .when(enabled, |e| e.on_click(d.click(ctl.clone()))),
                ),
            );
        }
        None => {
            let (ext, machine) = d.source.unwrap_or(("", None));
            let title = if c.title.is_empty() { "Can't add one here yet".to_string() } else { c.title.clone() };
            let note = format!(
                "{} hasn't said what {} needs yet.",
                machine.unwrap_or("Its machine"),
                if ext.is_empty() { "the extension" } else { ext }
            );
            let node = d.put(Seen { control: None, ident: format!("pane-credential-{block}"), role: Role::Label, label: format!("{title}. {note}"), value: None, toggled: None, disabled: true, selected: None, menu: false });
            col = col.child(
                div()
                    .id(SharedString::from(format!("{key}-credential")))
                    .relative()
                    .flex()
                    .flex_col()
                    .children(node)
                    .child(div().text_sm().child(title))
                    .child(div().text_xs().text_color(p.dim).child(note)),
            );
        }
    }
    col.children(credential_whose(d.source).map(|w| div().text_xs().text_color(p.dim).child(w))).into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(id: &str, done: bool) -> pb::input::checklist::Item {
        serde_json::from_value(json!({"id": id, "text": id, "done": done})).unwrap()
    }

    #[test]
    fn a_tick_shows_at_once_and_a_refusal_takes_it_back() {
        let mut s = PaneState::default();
        let it = item("s", false);
        let input = s.tick("todo", &it);
        assert_eq!(input, PaneInput::Check { block: "todo".into(), item: "s".into(), done: true });
        assert!(s.done("todo", &it), "ticked before any answer");
        s.sent(input, Ok(7));
        assert!(s.waiting());
        s.answered("todo", PaneAnswer::Refused("No.".into()));
        assert!(!s.done("todo", &it), "taken back");
        assert!(!s.waiting());
        // taken, then the content's row moves: the content's own shows from then
        let input = s.tick("todo", &it);
        s.sent(input, Ok(8));
        s.answered("todo", PaneAnswer::Taken);
        assert!(s.done("todo", &it), "kept while the content still says what it said");
        assert!(s.done("todo", &item("s", true)), "the content agrees");
        // can't go at all: taken back at once
        let input = s.tick("todo", &it);
        s.sent(input, Err("No stream.".into()));
        assert!(!s.done("todo", &it));
        assert_eq!(s.sent["todo"].answer, PaneAnswer::Refused("No stream.".into()));
    }

    fn release_form() -> pb::input::Form {
        serde_json::from_value(json!({"submit": "Save", "fields": [
            {"id": "channel", "kind": "KIND_SELECT", "label": "Channel", "choices": ["beta", "stable"], "value": "beta"},
            {"id": "notify", "kind": "KIND_TOGGLE", "label": "Tell testers", "value": "true"},
            {"id": "note", "kind": "KIND_TEXT", "label": "Note"},
            {"id": "count", "kind": "KIND_NUMBER", "label": "Testers"},
            {"id": "key", "kind": "KIND_SECRET_REF", "label": "Key"}]})).unwrap()
    }

    #[test]
    fn a_forms_values_are_what_swifts_paneform_sends() {
        let f = release_form();
        let mut s = PaneState::default();
        let typed = |id: &str| match id { "note" => "ship it".to_string(), "count" => " 12 ".to_string(), _ => String::new() };
        let v = form_values("form", &f, &s, typed);
        assert_eq!(Value::Object(v), json!({"channel": "beta", "notify": true, "note": "ship it", "count": 12, "key": null}));
        s.values.insert(("form".into(), "notify".into()), "false".into());
        s.values.insert(("form".into(), "key".into()), "github.work".into());
        let v = form_values("form", &f, &s, |id: &str| if id == "count" { "2.5".into() } else { String::new() });
        assert_eq!(Value::Object(v), json!({"channel": "beta", "notify": false, "note": "", "count": 2.5, "key": "github.work"}));
        assert!(fits(&f, |_: &str| String::new()), "an empty number is fine");
        assert!(!fits(&f, |id: &str| if id == "count" { "twelve".into() } else { String::new() }), "a number field that isn't one");
        // taken: the toggles and choices start again from the content
        s.sent(PaneInput::Submit { block: "form".into(), values: Map::new() }, Ok(1));
        assert!(s.answered("form", PaneAnswer::Taken), "the boxes empty too");
        assert!(s.values.is_empty());
    }

    #[test]
    fn a_choice_steps_round_and_a_secret_ref_with_none_offers_the_vault() {
        let c = vec!["beta".to_string(), "stable".to_string()];
        assert_eq!(step_choice(&c, Some("beta"), 1).as_deref(), Some("stable"));
        assert_eq!(step_choice(&c, Some("stable"), 1).as_deref(), Some("beta"));
        assert_eq!(step_choice(&c, None, 1).as_deref(), Some("beta"));
        assert_eq!(step_choice(&c, None, -1).as_deref(), Some("stable"));
        assert_eq!(step_choice(&[], None, 1), None);
        let f = release_form();
        let vault = vec!["github.work".to_string()];
        assert_eq!(choices(&f.fields[4], &vault), vault.as_slice());
        assert_eq!(choices(&f.fields[0], &vault), c.as_slice());
        assert!(typed(&f.fields[2]) && typed(&f.fields[3]) && !typed(&f.fields[1]));
    }
}
