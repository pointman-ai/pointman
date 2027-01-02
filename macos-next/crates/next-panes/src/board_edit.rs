//! A board pane's gestures (VEL-103), as the Swift app's PaneBoard.swift and PaneCard.swift have them. A card dragged
//! to another column goes to that state (`move {item, to}`); dropped on a card, just before it (`rank {item, before}`);
//! ⇧↑ and ⇧↓ put it before the card above or after the one below (`rank {item, after}`). Opened (`open {item}`), it
//! shows in full beside the board: its title, its fields from pickers (`edit {item, fields}`; its state is a `move`),
//! its parent, its description, its sub-issues, its comments and a box to add one (`comment {item, body}`). A column's
//! "+" (or N) names a new card there (`create {fields}`). Each shows at once and settles where the node's answer puts
//! it; a refusal takes back everything still out and says why, as Swift's toast does.
//!
//! A board's inputs name a card, not a block (`PaneInput::block` is ""), so a board takes one at a time: what's done
//! while one is out waits its turn here (`BoardState::queue`), shown meanwhile.
//!
//! Keys, Swift's KanbanView's and PaneCardView's (Linear's own on a card): the arrows pick a card, ↩ opens it, N names
//! a new card in its column, ⇧ and the arrows move it; on an open card S state, A owner, P priority, L labels, D date,
//! E estimate, Y sprint, T title, B description, M comment, Esc puts it away. Tab goes round every control, and each
//! is a node of its own for VoiceOver (`Seen`), as a blocks pane's controls are (inputs.rs).

use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap, VecDeque};

use gpui::{
    AnyElement, App, ClickEvent, Context, Entity, Focusable, IntoElement, KeyDownEvent, MouseButton, MouseDownEvent, Render, Rgba,
    SharedString, Window, div, prelude::*, px, relative, rems,
};
use next_board::{Pane, PaneAnswer, PaneInput};
use next_theme::tokens::{Fill, Radius, Space, TypeStyle, Typed, alpha, pt};
use next_theme::{Palette, icon, palette};
use next_ui::accesskit::{self, Action as A11yAction, Node, NodeId, Role};
use next_ui::text_input::{Changed, Escaped, MenuKey};
use next_ui::{Submitted, TextInput, arect, track};
use serde_json::{Map, Value, json};

use crate::content::{self, BoardView, Body, Card, Column};
use crate::inputs::MAX;
use crate::tiles::{self, Content, TileId};
use crate::{A_CARD0, PanesView, place};

/// Which of a card's fields a picker is open for (Swift's PaneCardPick).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Pick {
    State,
    Owner,
    Priority,
    Labels,
    Date,
    Estimate,
    Sprint,
}

impl Pick {
    pub const ALL: [Pick; 7] = [Pick::State, Pick::Owner, Pick::Priority, Pick::Labels, Pick::Date, Pick::Estimate, Pick::Sprint];

    /// as Swift's identifiers name it: `card-field-state`
    pub fn name(self) -> &'static str {
        match self {
            Pick::State => "state",
            Pick::Owner => "owner",
            Pick::Priority => "priority",
            Pick::Labels => "labels",
            Pick::Date => "date",
            Pick::Estimate => "estimate",
            Pick::Sprint => "sprint",
        }
    }

    /// its row's name on the card
    pub fn row(self) -> &'static str {
        match self {
            Pick::State => "State",
            Pick::Owner => "Owner",
            Pick::Priority => "Priority",
            Pick::Labels => "Labels",
            Pick::Date => "Due",
            Pick::Estimate => "Estimate",
            Pick::Sprint => "Sprint",
        }
    }

    /// its picker's title
    pub fn title(self) -> &'static str {
        match self {
            Pick::Date => "Due date",
            p => p.row(),
        }
    }

    /// Linear's key for it, shown on its row
    pub fn key(self) -> &'static str {
        match self {
            Pick::State => "S",
            Pick::Owner => "A",
            Pick::Priority => "P",
            Pick::Labels => "L",
            Pick::Date => "D",
            Pick::Estimate => "E",
            Pick::Sprint => "Y",
        }
    }

    /// what its picker's box asks for
    pub fn prompt(self) -> &'static str {
        match self {
            Pick::Date => "Type a date, like 2026-10-15",
            Pick::Estimate => "Type a number",
            _ => "Find one",
        }
    }

    fn of_key(k: &str) -> Option<Pick> {
        Pick::ALL.into_iter().find(|p| p.key().eq_ignore_ascii_case(k))
    }
}

/// A control on a board pane, by the ids it's made of, so it stays the same one when the content comes anew.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Spot {
    /// a card on the board: ↩ opens it, ⇧ and the arrows move it
    Card(String),
    /// a column's "+": a new card in that state
    New(String),
    /// the new card's title box
    NewTitle,
    /// the open card itself, which has its keys (S, A, P…)
    Open,
    /// its ✕
    Close,
    /// "Open in Linear"
    Link,
    /// its title box
    Title,
    /// a field's row: opens its picker
    Field(Pick),
    /// a picker's row, by what it sets
    Choice(String),
    /// the picker's box: finds a row, or takes a date or a number typed
    Find,
    /// the parent's box
    Parent,
    /// Edit (B), the description's box while it's edited, and its Save and Cancel
    EditBody,
    Body,
    SaveBody,
    CancelBody,
    /// a sub-issue, by its ref
    Child(String),
    /// the comment box and its Send
    Comment,
    Send,
}

impl Spot {
    /// Its accessibility identifier, Swift's where it has one (`card-title`, `card-field-state`, `card-comment`,
    /// `board-new-title`): the same whatever tile the pane is in, so a script finds it. A column's "+" is named by its
    /// column when drawn (`board-new-<category>`).
    pub fn ident(&self) -> String {
        match self {
            Spot::Card(id) => format!("board-card-{id}"),
            Spot::New(state) => format!("board-new-{state}"),
            Spot::NewTitle => "board-new-title".into(),
            Spot::Open => "card-open".into(),
            Spot::Close => "card-close".into(),
            Spot::Link => "card-link".into(),
            Spot::Title => "card-title".into(),
            Spot::Field(p) => format!("card-field-{}", p.name()),
            Spot::Choice(id) => format!("card-pick-{id}"),
            Spot::Find => "card-find".into(),
            Spot::Parent => "card-parent".into(),
            Spot::EditBody => "card-body-edit".into(),
            Spot::Body => "card-body".into(),
            Spot::SaveBody => "card-body-save".into(),
            Spot::CancelBody => "card-body-cancel".into(),
            Spot::Child(r) => format!("card-child-{r}"),
            Spot::Comment => "card-comment".into(),
            Spot::Send => "card-send".into(),
        }
    }

    /// on the open card, not the board
    pub fn in_card(&self) -> bool {
        !matches!(self, Spot::Card(_) | Spot::New(_) | Spot::NewTitle)
    }
}

/// One control (or words to read) as drawn: for Tab (`spot` set and not `disabled`) and for a screen reader.
#[derive(Clone, Debug, PartialEq)]
pub struct Seen {
    pub spot: Option<Spot>,
    pub ident: String,
    pub role: Role,
    pub label: String,
    pub value: Option<String>,
    pub toggled: Option<bool>,
    pub selected: bool,
    pub disabled: bool,
}

impl Seen {
    fn control(spot: Spot, role: Role, label: impl Into<String>) -> Seen {
        Seen { ident: spot.ident(), spot: Some(spot), role, label: label.into(), value: None, toggled: None, selected: false, disabled: false }
    }

    fn read(ident: impl Into<String>, role: Role, label: impl Into<String>) -> Seen {
        Seen { spot: None, ident: ident.into(), role, label: label.into(), value: None, toggled: None, selected: false, disabled: true }
    }
}

/// The card open in full: its boxes, its picker.
pub struct Opened {
    pub id: String,
    /// its `open` was answered: no description by then means the tool doesn't send one (Swift's `waited`)
    pub answered: bool,
    pub title: Entity<TextInput>,
    pub parent: Entity<TextInput>,
    pub body: Entity<TextInput>,
    pub comment: Entity<TextInput>,
    pub find: Entity<TextInput>,
    /// its description is being edited
    pub editing: bool,
    /// the field a picker is open for, the row the keys are on, and the labels ticked so far
    pub picking: Option<Pick>,
    pub row: usize,
    pub chosen: BTreeSet<String>,
    /// the title and parent as their boxes were last set from: a change from the node shows in them unless they're
    /// being typed in (Swift's `onChange(of: string("title"))`)
    basis: RefCell<(Option<String>, Option<String>)>,
}

/// what a box's basis is set to so it starts again from the node's value at the next draw
const UNSYNCED: &str = "\u{0}";

/// One board pane's gestures: the keys' card, the card open, a new card being named, what's out and waiting.
#[derive(Default)]
pub struct BoardState {
    /// the keys' card (Swift's `selected`)
    pub selected: Option<String>,
    pub opened: Option<Opened>,
    /// a new card being named, in this state (its column), and its box
    pub new_in: Option<String>,
    pub new_title: Option<Entity<TextInput>>,
    /// the input out, waiting on its answer, then those waiting their turn
    pub out: Option<PaneInput>,
    pub queue: VecDeque<PaneInput>,
    /// comments the board took that its content doesn't show yet: (card, body)
    pub said: Vec<(String, String)>,
    /// the node's reason for the last input it refused (Swift's toast), until the next gesture
    pub refused: Option<String>,
}

impl BoardState {
    /// the input out, then those waiting their turn
    pub fn pending(&self) -> impl Iterator<Item = &PaneInput> {
        self.out.iter().chain(self.queue.iter())
    }

    /// A card's field as it shows: the last edit of it out or waiting, else the node's (null: none).
    pub fn field(&self, raw: &Value, id: &str, name: &str) -> Option<Value> {
        let sent = self
            .pending()
            .filter_map(|i| match i {
                PaneInput::Edit { item, fields } if item == id => fields.get(name).cloned(),
                _ => None,
            })
            .last();
        let v = match sent {
            Some(v) => v,
            None => item_of(raw, id)?.get(name)?.clone(),
        };
        (!v.is_null()).then_some(v)
    }

    /// a field that's words, as it shows
    pub fn text(&self, raw: &Value, id: &str, name: &str) -> Option<String> {
        self.field(raw, id, name).and_then(|v| v.as_str().map(str::to_string)).filter(|s| !s.is_empty())
    }

    /// Comments sent on a card that the node's content doesn't show yet, oldest first: (body, still out).
    pub fn saying(&self, raw: &Value, id: &str) -> Vec<(String, bool)> {
        let shown: Vec<String> = comments_of(raw, id).unwrap_or_default().into_iter().map(|c| c.body).collect();
        let said = self.said.iter().filter(|(i, b)| i == id && !shown.contains(b)).map(|(_, b)| (b.clone(), false));
        let out = self.pending().filter_map(|i| match i {
            PaneInput::Comment { item, body } if item == id => Some((body.clone(), true)),
            _ => None,
        });
        said.chain(out).collect()
    }
}

/// Every board pane's gestures, kept on the pane view.
#[derive(Default)]
pub struct Boards {
    /// by the pane's key
    pub by: HashMap<String, BoardState>,
    /// the control the keys are on: its tile and which
    pub at: Option<(TileId, Spot)>,
    /// each board tile's controls as last drawn, in order: Tab's order and their accessibility nodes
    pub seen: RefCell<HashMap<TileId, Vec<Seen>>>,
    /// the keys go back to the pane at the next draw (a box's own event has no window to move them with)
    pub keys_back: bool,
}

/// A card being dragged: its id, and its ref and title for the picture by the pointer.
#[derive(Clone, Debug)]
pub struct DragCard {
    pub id: String,
    pub label: String,
}

/// what's drawn by the pointer while a card's dragged (next-projects' DragGhost)
struct BoardGhost(String);

impl Render for BoardGhost {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx).clone();
        div().px_2().py_1().rounded_md().bg(p.surface).border_1().border_color(p.accent).text_color(p.text).child(self.0.clone())
    }
}

/// What came back from one of a board's boxes.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Ev {
    Submit,
    Escape,
    Menu(MenuKey),
}

// ---- the board's content, read as the node sent it

/// A board pane's content as the node sent it: `{project, states, items, groups}`.
pub fn board_json(p: &Pane) -> Value {
    p.snapshot.as_option().and_then(|s| s.board.as_option()).and_then(|b| serde_json::to_value(b).ok()).unwrap_or(Value::Null)
}

fn item_of<'a>(raw: &'a Value, id: &str) -> Option<&'a Value> {
    raw.get("items")?.as_array()?.iter().find(|i| i.get("id").and_then(Value::as_str) == Some(id))
}

/// a card's id by its ref (a sub-issue's)
fn id_by_ref(raw: &Value, r: &str) -> Option<String> {
    raw.get("items")?.as_array()?.iter().find(|i| i.get("ref").and_then(Value::as_str) == Some(r)).and_then(|i| str_of(i, "id"))
}

fn str_of(v: &Value, key: &str) -> Option<String> {
    v.get(key).and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_string)
}

fn list_of<'a>(raw: &'a Value, path: &str) -> impl Iterator<Item = &'a Value> {
    raw.pointer(path).and_then(Value::as_array).into_iter().flatten()
}

/// the board's states, in the tool's order: (name, category)
fn states_of(raw: &Value) -> Vec<(String, String)> {
    list_of(raw, "/states").filter_map(|s| Some((str_of(s, "name")?, str_of(s, "category").unwrap_or_default()))).collect()
}

/// someone in the tool (`groups.people`): (handle, name)
fn people_of(raw: &Value) -> Vec<(String, String)> {
    list_of(raw, "/groups/people")
        .filter_map(|x| {
            let h = str_of(x, "handle")?;
            Some((h.clone(), str_of(x, "name").unwrap_or(h)))
        })
        .collect()
}

fn person_name(raw: &Value, handle: &str) -> Option<String> {
    people_of(raw).into_iter().find(|(h, _)| h == handle).map(|(_, n)| n)
}

/// the tool's labels (`groups.labels`), by name
fn labels_of(raw: &Value) -> Vec<String> {
    list_of(raw, "/groups/labels").filter_map(|x| str_of(x, "name")).collect()
}

/// sprints (`groups.sprints`): (id, name); an id may be a number
fn sprints_of(raw: &Value) -> Vec<(String, String)> {
    list_of(raw, "/groups/sprints")
        .filter_map(|x| {
            let id = str_of(x, "id").or_else(|| x.get("id").and_then(Value::as_i64).map(|n| n.to_string()))?;
            Some((id.clone(), str_of(x, "name").unwrap_or(id)))
        })
        .collect()
}

/// each card's place in the node's order
fn order_of(raw: &Value) -> HashMap<String, usize> {
    list_of(raw, "/items").enumerate().filter_map(|(i, x)| Some((str_of(x, "id")?, i))).collect()
}

/// the names in a labels field
fn names(v: Option<Value>) -> Vec<String> {
    v.and_then(|v| v.as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect())).unwrap_or_default()
}

/// A comment on a card (an `open`'s answer).
#[derive(Clone, Debug, PartialEq)]
pub struct Comment {
    pub author: Option<String>,
    pub body: String,
    pub at: Option<String>,
}

/// a card's comments, as an `open` brings them; None until it's opened
fn comments_of(raw: &Value, id: &str) -> Option<Vec<Comment>> {
    let list = item_of(raw, id)?.get("comments").filter(|c| !c.is_null())?;
    Some(
        list.as_array()
            .into_iter()
            .flatten()
            .filter_map(|c| Some(Comment { author: str_of(c, "author"), body: c.get("body")?.as_str()?.to_string(), at: str_of(c, "at") }))
            .collect(),
    )
}

/// The tool a board lives in, by name (Swift's `toolName`): "Linear", "GitHub"; "its tool" when the node doesn't say.
pub fn tool_name(tool: Option<&str>) -> String {
    let t = tool.unwrap_or("").to_lowercase();
    match t.as_str() {
        "" => "its tool".into(),
        "github" => "GitHub".into(),
        "gitlab" => "GitLab".into(),
        _ => {
            let mut c = t.chars();
            c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
        }
    }
}

/// a priority's value and its words (Swift's PaneCardPicker.priorities)
const PRIORITIES: [(Option<&str>, &str); 5] = [(Some("urgent"), "Urgent"), (Some("high"), "High"), (Some("normal"), "Normal"), (Some("low"), "Low"), (None, "No priority")];

/// A priority as its row shows it: its words, else the value with capitals.
pub fn priority_title(v: Option<&str>) -> String {
    if let Some((_, t)) = PRIORITIES.iter().find(|(x, _)| *x == v) {
        return t.to_string();
    }
    v.map(|s| {
        s.split(' ')
            .map(|w| {
                let mut c = w.chars();
                c.next().map(|f| f.to_uppercase().collect::<String>() + &c.as_str().to_lowercase()).unwrap_or_default()
            })
            .collect::<Vec<_>>()
            .join(" ")
    })
    .unwrap_or_else(|| "No priority".into())
}

/// An estimate as its row shows it: a whole number without its ".0", else as it is (Swift's PaneCardView.estimate).
pub fn estimate_text(e: f64) -> String {
    if e.fract() == 0.0 && e.abs() < 1e15 { format!("{}", e as i64) } else { e.to_string() }
}

/// a category as core's columns name it (Swift's ProjectColumn.title)
fn column_title(category: &str) -> Option<String> {
    content::column_title(category).map(str::to_string)
}

/// the first `n` characters
fn prefix(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

/// `2026-10-15`
fn is_day(t: &str) -> bool {
    let b = t.as_bytes();
    b.len() == 10 && b[4] == b'-' && b[7] == b'-' && b.iter().enumerate().all(|(i, c)| i == 4 || i == 7 || c.is_ascii_digit())
}

/// the day `n` days from today, here, as `2026-10-15`
fn day_after(n: i64) -> String {
    next_posts::fmt::date_of(next_posts::fmt::now() + n * 86_400).map(|d| d.to_string()).unwrap_or_default()
}

/// A card as a screen reader says it: "VEL-29 Rewrite the Mac app on GPUI, In progress, velocity", with its own state
/// where its column's title doesn't say it ("…, In QA, james").
fn card_words(card: &Card, column: &str) -> String {
    let owner = card.owner.clone().map(|o| format!(", {o}")).unwrap_or_default();
    format!("{} {}, {column}{owner}", card.reference, card.title).trim_start().to_string()
}

/// A picker's row: what it sets, its words, and (labels) whether it's ticked.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub id: String,
    pub title: String,
    pub detail: Option<String>,
    pub ticked: Option<bool>,
}

/// A picker's rows, Swift's PaneCardPicker's: a date or a number typed first, then those `find` matches (labels' Done
/// always).
pub fn pick_rows(pick: Pick, raw: &Value, find: &str, chosen: &BTreeSet<String>) -> Vec<Row> {
    fn row(id: &str, title: &str) -> Row {
        Row { id: id.into(), title: title.into(), detail: None, ticked: None }
    }
    let mut all: Vec<Row> = match pick {
        Pick::State => states_of(raw).into_iter().map(|(n, c)| Row { id: n.clone(), title: n, detail: column_title(&c), ticked: None }).collect(),
        Pick::Owner => people_of(raw).into_iter().map(|(h, n)| Row { id: h.clone(), title: n, detail: Some(h), ticked: None }).chain([row("-", "No one")]).collect(),
        Pick::Priority => PRIORITIES.iter().map(|&(v, t)| row(v.unwrap_or("-"), t)).collect(),
        Pick::Labels => labels_of(raw)
            .into_iter()
            .map(|n| Row { id: n.clone(), ticked: Some(chosen.contains(&n)), title: n, detail: None })
            .chain([row("+done", "Done")])
            .collect(),
        Pick::Date => [(0, "Today"), (1, "Tomorrow"), (7, "In a week"), (14, "In two weeks")]
            .into_iter()
            .map(|(n, t)| {
                let d = day_after(n);
                Row { id: d.clone(), title: t.into(), detail: Some(d), ticked: None }
            })
            .chain([row("-", "No date")])
            .collect(),
        Pick::Estimate => [1, 2, 3, 5, 8].iter().map(|n| row(&n.to_string(), &n.to_string())).chain([row("-", "None")]).collect(),
        Pick::Sprint => sprints_of(raw).into_iter().map(|(id, n)| Row { id, title: n, detail: None, ticked: None }).chain([row("-", "None")]).collect(),
    };
    let t = find.trim();
    if !t.is_empty() {
        let low = t.to_lowercase();
        all.retain(|r| r.id.starts_with('+') || r.title.to_lowercase().contains(&low) || r.detail.as_deref().is_some_and(|d| d.to_lowercase().contains(&low)));
    }
    let typed = match pick {
        Pick::Date if is_day(t) => vec![row(t, &format!("Due {t}"))],
        Pick::Estimate if t.parse::<f64>().is_ok_and(f64::is_finite) => vec![row(t, &format!("Estimate {t}"))],
        _ => vec![],
    };
    typed.into_iter().chain(all).collect()
}

/// The board's columns as they show: each card where the moves out and waiting put it (in the node's order among its
/// new column's), ranked where they put it, and a card asked for at the top of its column until it comes (Swift's
/// `lanes` and `addingCards`).
pub fn lay(b: &BoardView, st: &BoardState, order: &HashMap<String, usize>) -> Vec<Column> {
    let mut cols = b.columns.clone();
    let at = |id: &str| order.get(id).copied().unwrap_or(usize::MAX);
    let mut adding = 0;
    for input in st.pending() {
        match input {
            PaneInput::Move { item, to } => {
                // the column of the state's category: a board's columns are categories, not the tool's states
                let Some(category) = b.category_of(to) else { continue };
                let Some(ci) = cols.iter().position(|c| c.category == category) else { continue };
                let Some(mut card) = take(&mut cols, item) else { continue };
                card.state = to.clone();
                card.category = category.to_string();
                let n = at(item.as_str());
                let list = &mut cols[ci].cards;
                let pos = list.iter().position(|c| at(c.id.as_str()) > n).unwrap_or(list.len());
                list.insert(pos, card);
            }
            PaneInput::Rank { item, before, after } => {
                let Some(ci) = cols.iter().position(|c| c.cards.iter().any(|x| &x.id == item)) else { continue };
                let list = &mut cols[ci].cards;
                match before.as_ref().or(after.as_ref()) {
                    Some(o) if list.iter().any(|x| &x.id == o) => {}
                    _ => continue,
                }
                let Some(from) = list.iter().position(|x| &x.id == item) else { continue };
                let card = list.remove(from);
                let to = match (before, after) {
                    (Some(b), _) => list.iter().position(|x| &x.id == b).unwrap_or(list.len()),
                    (None, Some(a)) => list.iter().position(|x| &x.id == a).map_or(list.len(), |p| p + 1),
                    (None, None) => from,
                };
                list.insert(to.min(list.len()), card);
            }
            PaneInput::Create { fields } => {
                adding += 1;
                let title = fields.get("title").and_then(Value::as_str).unwrap_or_default().to_string();
                let state = fields.get("state").and_then(Value::as_str);
                let category = state.and_then(|s| b.category_of(s));
                let ci = cols.iter().position(|c| Some(c.category.as_str()) == category).unwrap_or(0);
                if let Some(c) = cols.get_mut(ci) {
                    let card = Card {
                        id: format!("adding:{adding}"),
                        reference: String::new(),
                        title,
                        owner: None,
                        priority: None,
                        category: c.category.clone(),
                        state: state.unwrap_or_default().to_string(),
                    };
                    // after the cards on their way before it, above the board's own
                    let pos = c.cards.iter().take_while(|x| x.id.starts_with("adding:")).count();
                    c.cards.insert(pos, card);
                }
            }
            _ => {}
        }
    }
    cols
}

fn take(cols: &mut [Column], id: &str) -> Option<Card> {
    for c in cols.iter_mut() {
        if let Some(i) = c.cards.iter().position(|x| x.id == id) {
            return Some(c.cards.remove(i));
        }
    }
    None
}

/// where a card is: its column's place, and its own in that column
fn position(cols: &[Column], id: &str) -> Option<(usize, usize)> {
    cols.iter().enumerate().find_map(|(c, col)| col.cards.iter().position(|x| x.id == id).map(|r| (c, r)))
}

/// What a click on a board's control does: what ↩ on it does. `cx.listener`'s body, written out: the closure
/// `listener` gives carries `cx`'s borrow in its type, which `use<>` refuses (E0700); this one holds only the view.
fn click(tile: TileId, spot: Spot, cx: &Context<PanesView>) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static + use<> {
    let view = cx.entity().downgrade();
    move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
        view.update(cx, |v, cx| v.board_press(tile, spot.clone(), Some(window), cx)).ok();
    }
}

/// One of a board's boxes. Return and Esc (and a picker's ↑ ↓) come back to the view as `Ev`s, with the box they're
/// from; a picker's box is one with a list open (`menu`), so its ↑ ↓ ↩ Esc are the list's.
fn text_box(key: &str, placeholder: &str, lines: usize, spot: Spot, menu: bool, cx: &mut Context<PanesView>) -> Entity<TextInput> {
    let e = cx.new(|cx| {
        let mut t = TextInput::multiline(cx, placeholder, lines);
        if menu {
            t.set_menu_open(true);
        }
        t
    });
    let (k, s) = (key.to_string(), spot.clone());
    cx.subscribe(&e, move |v, _, _: &Submitted, cx| v.board_typed(&k, &s, Ev::Submit, cx)).detach();
    let (k, s) = (key.to_string(), spot.clone());
    cx.subscribe(&e, move |v, _, _: &Escaped, cx| v.board_typed(&k, &s, Ev::Escape, cx)).detach();
    let (k, s) = (key.to_string(), spot);
    cx.subscribe(&e, move |v, _, m: &MenuKey, cx| v.board_typed(&k, &s, Ev::Menu(*m), cx)).detach();
    cx.subscribe(&e, |_, _, _: &Changed, cx| cx.notify()).detach();
    e
}

fn rule(p: &Palette) -> gpui::Div {
    div().flex_none().h(px(1.)).w_full().bg(p.edge)
}

// ---- what's done: each gesture as its input, shown at once
impl PanesView {
    /// the board pane in a tile, if it's one: its key and the pane
    pub(crate) fn board_pane(&self, tile: TileId) -> Option<(String, Pane)> {
        match self.tiles.tile(tile).map(|t| &t.content) {
            Some(Content::Extension(p)) if matches!(content::body(p), Body::Board(_)) => Some((tiles::pane_key(p), p.clone())),
            _ => None,
        }
    }

    fn board_tile_of(&self, key: &str) -> Option<TileId> {
        self.tiles.leaves().iter().find(|t| matches!(&t.content, Content::Extension(p) if tiles::pane_key(p) == key)).map(|t| t.id)
    }

    /// An input for a board's extension: sent now if none is out, else queued behind it (a board takes one at a time).
    /// A board whose machine is away or that's closed takes nothing.
    fn board_give(&mut self, tile: TileId, input: PaneInput, cx: &mut Context<Self>) {
        let Some((key, pane)) = self.board_pane(tile) else { return };
        if content::is_still(&pane) {
            return;
        }
        let st = self.boards.by.entry(key.clone()).or_default();
        st.refused = None;
        if st.out.is_some() {
            st.queue.push_back(input);
        } else {
            self.board_send(&key, &pane, input, cx);
        }
        cx.notify();
    }

    fn board_send(&mut self, key: &str, pane: &Pane, input: PaneInput, cx: &mut Context<Self>) {
        self.boards.by.entry(key.to_string()).or_default().out = Some(input.clone());
        self.send(key, pane, input, cx);
        // one that couldn't go at all is answered already, as a refusal
        self.board_answers(cx);
    }

    /// What came of each board's input out (lib.rs's `poll` asks after the answers): taken, the content has it (a
    /// comment shows as said until the content does); refused, everything waiting goes back and the reason shows;
    /// lapsed, it goes back. Then the next waiting its turn goes.
    pub(crate) fn board_answers(&mut self, cx: &mut Context<Self>) {
        let keys: Vec<String> = self.boards.by.iter().filter(|(_, s)| s.out.is_some()).map(|(k, _)| k.clone()).collect();
        for key in keys {
            let Some(out) = self.boards.by.get(&key).and_then(|s| s.out.clone()) else { continue };
            let answer = match self.inputs.get(&key).and_then(|s| s.sent.get("")) {
                Some(s) if s.input == out => s.answer.clone(),
                // its record went: nothing will answer it
                _ => PaneAnswer::Lapsed,
            };
            if answer == PaneAnswer::Waiting {
                continue;
            }
            let Some(st) = self.boards.by.get_mut(&key) else { continue };
            st.out = None;
            match &answer {
                PaneAnswer::Refused(why) => {
                    st.queue.clear();
                    st.refused = Some(why.clone());
                }
                PaneAnswer::Taken => {
                    if let PaneInput::Comment { item, body } = &out {
                        st.said.push((item.clone(), body.clone()));
                    }
                }
                _ => {}
            }
            if let (PaneInput::Open { item }, Some(o)) = (&out, st.opened.as_mut()) {
                if &o.id == item {
                    o.answered = true;
                }
            }
            let Some(next) = st.queue.pop_front() else { continue };
            let pane = self.tiles.leaves().iter().find_map(|t| match &t.content {
                Content::Extension(p) if tiles::pane_key(p) == key => Some(p.clone()),
                _ => None,
            });
            match pane {
                Some(p) if !content::is_still(&p) => self.board_send(&key, &p, next, cx),
                _ => {
                    if let Some(st) = self.boards.by.get_mut(&key) {
                        st.queue.clear();
                    }
                }
            }
        }
    }

    /// A card dropped on a column (`before` None) or on a card in it (Swift's `drop`): another column, a `move` to `to`,
    /// the first of the tool's states in that column's category; on a card, a `rank` just before it as well. Dropped
    /// where it already is, or on a state the board doesn't list: nothing. Whether it was taken.
    pub(crate) fn board_drop(&mut self, tile: TileId, id: &str, to: &str, before: Option<&str>, cx: &mut Context<Self>) -> bool {
        let Some((key, pane)) = self.board_pane(tile) else { return false };
        let Body::Board(b) = content::body(&pane) else { return false };
        let raw = board_json(&pane);
        if content::is_still(&pane) || before == Some(id) || item_of(&raw, id).is_none() || !states_of(&raw).iter().any(|(n, _)| n == to) {
            return false;
        }
        let st = self.boards.by.entry(key).or_default();
        let shown = lay(&b, st, &order_of(&raw));
        // a drop in the column it's in moves nothing, even if its own state there is another (Swift's drop)
        let from = shown.iter().find(|c| c.cards.iter().any(|x| x.id == id)).map(|c| c.category.clone());
        let mut inputs = vec![];
        if from.as_deref() != b.category_of(to) {
            inputs.push(PaneInput::Move { item: id.into(), to: to.into() });
        }
        if let Some(other) = before.filter(|o| !o.starts_with("adding:")) {
            inputs.push(PaneInput::Rank { item: id.into(), before: Some(other.into()), after: None });
        }
        if inputs.is_empty() {
            return false;
        }
        for i in inputs {
            self.board_give(tile, i, cx);
        }
        true
    }

    /// ⇧ and an arrow on a card: ← → move it to the column that way (one a state of the tool's maps onto), ↑ puts it
    /// just before the card above, ↓ just after the one below.
    fn board_shift(&mut self, tile: TileId, dx: i32, dy: i32, cx: &mut Context<Self>) {
        let Some(id) = (match &self.boards.at {
            Some((t, Spot::Card(id))) if *t == tile && !id.starts_with("adding:") => Some(id.clone()),
            _ => None,
        }) else {
            return;
        };
        let Some((key, pane)) = self.board_pane(tile) else { return };
        let Body::Board(b) = content::body(&pane) else { return };
        let raw = board_json(&pane);
        let none = BoardState::default();
        let cols = lay(&b, self.boards.by.get(&key).unwrap_or(&none), &order_of(&raw));
        let Some((c, r)) = position(&cols, &id) else { return };
        if dx != 0 {
            let mut i = c as i32 + dx;
            while i >= 0 && (i as usize) < cols.len() {
                if let Some(to) = cols[i as usize].to.clone() {
                    self.board_drop(tile, &id, &to, None, cx);
                    return;
                }
                i += dx;
            }
            return;
        }
        let cards = &cols[c].cards;
        let input = if dy < 0 {
            r.checked_sub(1).map(|a| &cards[a].id).filter(|o| !o.starts_with("adding:")).map(|o| PaneInput::Rank { item: id.clone(), before: Some(o.clone()), after: None })
        } else {
            cards.get(r + 1).map(|x| &x.id).filter(|o| !o.starts_with("adding:")).map(|o| PaneInput::Rank { item: id.clone(), before: None, after: Some(o.clone()) })
        };
        if let Some(i) = input {
            self.board_give(tile, i, cx);
        }
    }

    /// The arrows (Swift's KanbanView `step`): up and down a column, across to the next column with cards, about the
    /// same row; with no card picked, the first.
    fn board_arrow(&mut self, tile: TileId, dx: i32, dy: i32) {
        let Some((key, pane)) = self.board_pane(tile) else { return };
        let Body::Board(b) = content::body(&pane) else { return };
        let raw = board_json(&pane);
        let cur = match &self.boards.at {
            Some((t, Spot::Card(id))) if *t == tile => Some(id.clone()),
            _ => self.boards.by.get(&key).and_then(|s| s.selected.clone()),
        };
        let st = self.boards.by.entry(key).or_default();
        let cols = lay(&b, st, &order_of(&raw));
        let next = match cur.as_deref().and_then(|id| position(&cols, id)) {
            None => cols.iter().find_map(|c| c.cards.first()).map(|c| c.id.clone()),
            Some((c, r)) if dy != 0 => {
                let cards = &cols[c].cards;
                let r = (r as i32 + dy).clamp(0, cards.len() as i32 - 1) as usize;
                Some(cards[r].id.clone())
            }
            Some((c, r)) => {
                let mut i = c as i32 + dx;
                let mut found = None;
                while i >= 0 && (i as usize) < cols.len() {
                    let cards = &cols[i as usize].cards;
                    if !cards.is_empty() {
                        found = Some(cards[r.min(cards.len() - 1)].id.clone());
                        break;
                    }
                    i += dx;
                }
                found.or(cur)
            }
        };
        if let Some(id) = next {
            st.selected = Some(id.clone());
            self.boards.at = Some((tile, Spot::Card(id)));
        }
    }

    /// N: the state a new card in the keys' card's column goes to, else the first column's that has one.
    fn board_column_of_keys(&self, tile: TileId) -> Option<String> {
        let (key, pane) = self.board_pane(tile)?;
        let Body::Board(b) = content::body(&pane) else { return None };
        let raw = board_json(&pane);
        let none = BoardState::default();
        let st = self.boards.by.get(&key).unwrap_or(&none);
        let cols = lay(&b, st, &order_of(&raw));
        let sel = match &self.boards.at {
            Some((t, Spot::Card(id))) if *t == tile => Some(id.clone()),
            _ => st.selected.clone(),
        };
        sel.and_then(|id| cols.iter().find(|c| c.cards.iter().any(|x| x.id == id)).and_then(|c| c.to.clone()))
            .or_else(|| cols.iter().find_map(|c| c.to.clone()))
    }

    /// A card opened (Swift's `open`): shown in full beside the board at once, with `open {item}` asking the tool for
    /// its description and comments. Its machine away, it shows what the board has and asks nothing.
    fn board_open(&mut self, tile: TileId, id: &str, cx: &mut Context<Self>) {
        let Some((key, pane)) = self.board_pane(tile) else { return };
        let raw = board_json(&pane);
        if item_of(&raw, id).is_none() {
            return; // a card on its way isn't on the board yet
        }
        let live = !content::is_still(&pane);
        let open = self.boards.by.get(&key).and_then(|s| s.opened.as_ref()).is_some_and(|o| o.id == id);
        if !open {
            let tool = tool_name(raw.pointer("/project/leading_tool").and_then(Value::as_str));
            let o = Opened {
                id: id.to_string(),
                answered: !live,
                title: text_box(&key, "Title", 3, Spot::Title, false, cx),
                parent: text_box(&key, "A ref, like ALA-1767", 1, Spot::Parent, false, cx),
                body: text_box(&key, "Description", 12, Spot::Body, false, cx),
                comment: text_box(&key, &format!("Comment in {tool} (M)"), 6, Spot::Comment, false, cx),
                find: text_box(&key, "Find one", 1, Spot::Find, true, cx),
                editing: false,
                picking: None,
                row: 0,
                chosen: BTreeSet::new(),
                basis: RefCell::new((None, None)),
            };
            self.boards.by.entry(key.clone()).or_default().opened = Some(o);
        }
        self.boards.by.entry(key).or_default().selected = Some(id.to_string());
        self.boards.at = Some((tile, Spot::Open));
        if live {
            self.board_give(tile, PaneInput::Open { item: id.to_string() }, cx);
        }
    }

    /// The card put away, the keys back on it on the board.
    fn board_close(&mut self, tile: TileId) {
        let Some((key, _)) = self.board_pane(tile) else { return };
        let Some(st) = self.boards.by.get_mut(&key) else { return };
        let Some(o) = st.opened.take() else { return };
        st.selected = Some(o.id.clone());
        self.boards.at = Some((tile, Spot::Card(o.id)));
    }

    /// One of a card's fields changed in the tool (Swift's `edit`): shown at once, sent unless it already shows so.
    fn board_edit_field(&mut self, tile: TileId, id: &str, name: &str, value: Value, cx: &mut Context<Self>) {
        let Some((key, pane)) = self.board_pane(tile) else { return };
        let raw = board_json(&pane);
        if content::is_still(&pane) || item_of(&raw, id).is_none() {
            return;
        }
        let shown = self.boards.by.entry(key).or_default().field(&raw, id, name);
        let now = (!value.is_null()).then(|| value.clone());
        if shown == now {
            return;
        }
        let mut fields = Map::new();
        fields.insert(name.to_string(), value);
        self.board_give(tile, PaneInput::Edit { item: id.to_string(), fields }, cx);
    }

    /// A field's row pressed (or its key): its picker opens, the keys in its box; pressed again, it closes. The box
    /// to give the keys to.
    fn board_pick(&mut self, tile: TileId, pick: Pick, cx: &mut Context<Self>) -> Option<Entity<TextInput>> {
        let (key, pane) = self.board_pane(tile)?;
        if content::is_still(&pane) {
            return None;
        }
        let raw = board_json(&pane);
        let st = self.boards.by.get_mut(&key)?;
        let shown: BTreeSet<String> = st.opened.as_ref().map(|o| names(st.field(&raw, &o.id, "labels"))).unwrap_or_default().into_iter().collect();
        let o = st.opened.as_mut()?;
        if o.picking == Some(pick) {
            o.picking = None;
            self.boards.at = Some((tile, Spot::Field(pick)));
            return None;
        }
        o.picking = Some(pick);
        o.row = 0;
        o.chosen = if pick == Pick::Labels { shown } else { BTreeSet::new() };
        let find = o.find.clone();
        find.update(cx, |t, cx| {
            t.set_text("", cx);
            t.set_placeholder(pick.prompt(), cx);
        });
        self.boards.at = Some((tile, Spot::Find));
        Some(find)
    }

    /// A picker put away: the keys back on its row. Labels ticked and not sent with Done go now ("Done (or Esc) sends
    /// them", Swift's picker says).
    fn board_unpick(&mut self, tile: TileId, cx: &mut Context<Self>) {
        let Some((key, pane)) = self.board_pane(tile) else { return };
        let raw = board_json(&pane);
        let Some(st) = self.boards.by.get_mut(&key) else { return };
        let shown: BTreeSet<String> = st.opened.as_ref().map(|o| names(st.field(&raw, &o.id, "labels"))).unwrap_or_default().into_iter().collect();
        let Some(o) = st.opened.as_mut() else { return };
        let Some(pick) = o.picking.take() else { return };
        let (id, chosen) = (o.id.clone(), o.chosen.clone());
        self.boards.at = Some((tile, Spot::Field(pick)));
        if pick == Pick::Labels && chosen != shown {
            self.board_edit_field(tile, &id, "labels", json!(chosen.into_iter().collect::<Vec<_>>()), cx);
        }
    }

    /// A picker's rows as they show now.
    fn board_rows(&self, tile: TileId, cx: &App) -> Vec<Row> {
        let Some((key, pane)) = self.board_pane(tile) else { return vec![] };
        let Some(o) = self.boards.by.get(&key).and_then(|s| s.opened.as_ref()) else { return vec![] };
        let Some(pick) = o.picking else { return vec![] };
        pick_rows(pick, &board_json(&pane), o.find.read(cx).value(), &o.chosen)
    }

    /// A picker's row taken (Swift's `choose`): a state is a `move`, the rest an `edit`; a label ticks or unticks and
    /// the picker stays, Done sends them all. Whether the picker's done.
    fn board_choose(&mut self, tile: TileId, row: &str, cx: &mut Context<Self>) -> bool {
        let Some((key, pane)) = self.board_pane(tile) else { return false };
        let raw = board_json(&pane);
        let Some(o) = self.boards.by.get_mut(&key).and_then(|s| s.opened.as_mut()) else { return false };
        let Some(pick) = o.picking else { return false };
        let id = o.id.clone();
        if pick == Pick::Labels && row != "+done" {
            if !o.chosen.remove(row) {
                o.chosen.insert(row.to_string());
            }
            return false;
        }
        let chosen: Vec<String> = o.chosen.iter().cloned().collect();
        o.picking = None;
        self.boards.at = Some((tile, Spot::Field(pick)));
        let none = row == "-";
        let text = |v: &str| if none { Value::Null } else { json!(v) };
        match pick {
            Pick::State => {
                if let Some((name, _)) = states_of(&raw).into_iter().find(|(n, _)| n == row) {
                    self.board_drop(tile, &id, &name, None, cx);
                }
            }
            Pick::Owner => self.board_edit_field(tile, &id, "owner", text(row), cx),
            Pick::Priority => self.board_edit_field(tile, &id, "priority", json!(if none { "none" } else { row }), cx),
            Pick::Labels => self.board_edit_field(tile, &id, "labels", json!(chosen), cx),
            Pick::Date => self.board_edit_field(tile, &id, "target", text(row), cx),
            Pick::Estimate => {
                let n = row.parse::<f64>().ok().filter(|n| n.is_finite()).map_or(Value::Null, |n| json!(n));
                self.board_edit_field(tile, &id, "estimate", n, cx)
            }
            Pick::Sprint => self.board_edit_field(tile, &id, "sprint", text(row), cx),
        }
        true
    }

    /// ↑ ↓ ↩ Esc in a picker's box: the row the keys are on moves, is taken, or the picker goes. Where the keys go.
    fn board_menu(&mut self, tile: TileId, m: MenuKey, cx: &mut Context<Self>) -> Option<Spot> {
        let (key, _) = self.board_pane(tile)?;
        let pick = self.boards.by.get(&key)?.opened.as_ref()?.picking?;
        let rows = self.board_rows(tile, cx);
        match m {
            MenuKey::Up | MenuKey::Down => {
                let o = self.boards.by.get_mut(&key)?.opened.as_mut()?;
                if !rows.is_empty() {
                    let now = o.row.min(rows.len() - 1);
                    o.row = if m == MenuKey::Up { now.saturating_sub(1) } else { (now + 1).min(rows.len() - 1) };
                }
                None
            }
            MenuKey::Accept => {
                let lit = self.boards.by.get(&key)?.opened.as_ref()?.row.min(rows.len().saturating_sub(1));
                let row = rows.get(lit)?.id.clone();
                self.board_choose(tile, &row, cx).then_some(Spot::Field(pick))
            }
            MenuKey::Cancel => {
                self.board_unpick(tile, cx);
                Some(Spot::Field(pick))
            }
        }
    }

    /// The title's Return or Esc (Swift's `saveTitle`): sent if it's words and not what shows; empty, it shows the
    /// card's again.
    fn board_save_title(&mut self, tile: TileId, cx: &mut Context<Self>) {
        let Some((key, _)) = self.board_pane(tile) else { return };
        let Some(o) = self.boards.by.get(&key).and_then(|s| s.opened.as_ref()) else { return };
        let (id, t) = (o.id.clone(), o.title.read(cx).value().trim().to_string());
        if t.is_empty() {
            o.basis.borrow_mut().0 = Some(UNSYNCED.into());
            return;
        }
        self.board_edit_field(tile, &id, "title", Value::String(t), cx);
    }

    /// The parent's Return: a ref in capitals, none when it's emptied.
    fn board_save_parent(&mut self, tile: TileId, cx: &mut Context<Self>) {
        let Some((key, _)) = self.board_pane(tile) else { return };
        let Some(o) = self.boards.by.get(&key).and_then(|s| s.opened.as_ref()) else { return };
        let (id, t) = (o.id.clone(), o.parent.read(cx).value().trim().to_uppercase());
        self.board_edit_field(tile, &id, "parent", if t.is_empty() { Value::Null } else { Value::String(t) }, cx);
    }

    /// The parent's Esc: it shows the card's again.
    fn board_unsync_parent(&mut self, key: &str) {
        if let Some(o) = self.boards.by.get(key).and_then(|s| s.opened.as_ref()) {
            o.basis.borrow_mut().1 = Some(UNSYNCED.into());
        }
    }

    /// Edit (B): the description in its box, the keys in it.
    fn board_start_body(&mut self, tile: TileId, cx: &mut Context<Self>) -> Option<Entity<TextInput>> {
        let (key, pane) = self.board_pane(tile)?;
        if content::is_still(&pane) {
            return None;
        }
        let raw = board_json(&pane);
        let st = self.boards.by.get_mut(&key)?;
        let (body, e) = {
            let o = st.opened.as_ref()?;
            (st.text(&raw, &o.id, "body").unwrap_or_default(), o.body.clone())
        };
        st.opened.as_mut()?.editing = true;
        e.update(cx, |b, cx| b.set_text(&body, cx));
        self.boards.at = Some((tile, Spot::Body));
        Some(e)
    }

    /// The description's Save (or ⌘Return in its box).
    fn board_save_body(&mut self, tile: TileId, cx: &mut Context<Self>) {
        let Some((key, _)) = self.board_pane(tile) else { return };
        let Some(o) = self.boards.by.get_mut(&key).and_then(|s| s.opened.as_mut()) else { return };
        if !o.editing {
            return;
        }
        o.editing = false;
        let (id, text) = (o.id.clone(), o.body.read(cx).value().to_string());
        self.boards.at = Some((tile, Spot::EditBody));
        self.board_edit_field(tile, &id, "body", Value::String(text), cx);
    }

    /// Return in the description's box: a new line where the caret is (over what's selected), the keys staying there.
    fn board_body_newline(&mut self, tile: TileId, cx: &mut Context<Self>) {
        let Some(e) = self.board_box_of(tile, &Spot::Body) else { return };
        e.update(cx, |t, cx| {
            let at = t.selection();
            t.replace_range(at, "\n", cx);
        });
    }

    /// ⌘↩ while the description's box has the keys (Swift's Save, `.return` with `.command`): it's saved, and the keys
    /// go back to its Edit. False: that box doesn't have the keys.
    pub(crate) fn board_body_save(&mut self, window: &Window, cx: &mut Context<Self>) -> bool {
        let tile = self.tiles.focused;
        let Some(e) = self.board_box_of(tile, &Spot::Body) else { return false };
        if !e.read(cx).focus_handle(cx).is_focused(window) {
            return false;
        }
        self.board_save_body(tile, cx);
        self.boards.keys_back = true;
        true
    }

    /// The description's Cancel (or Esc in its box): as it was.
    fn board_cancel_body(&mut self, tile: TileId) {
        let Some((key, _)) = self.board_pane(tile) else { return };
        if let Some(o) = self.boards.by.get_mut(&key).and_then(|s| s.opened.as_mut()) {
            o.editing = false;
        }
        self.boards.at = Some((tile, Spot::EditBody));
    }

    /// Send (or Return in the comment box): words go as a comment, shown at once, and the box empties.
    fn board_send_comment(&mut self, tile: TileId, cx: &mut Context<Self>) {
        let Some((key, _)) = self.board_pane(tile) else { return };
        let Some(o) = self.boards.by.get(&key).and_then(|s| s.opened.as_ref()) else { return };
        let (id, e) = (o.id.clone(), o.comment.clone());
        let text = e.read(cx).value().trim().to_string();
        if text.is_empty() {
            return;
        }
        self.board_give(tile, PaneInput::Comment { item: id, body: text }, cx);
        e.update(cx, |b, cx| b.set_text("", cx));
    }

    /// A column's "+" (or N): a box to name a new card in it, the keys in it.
    fn board_new(&mut self, tile: TileId, state: &str, cx: &mut Context<Self>) -> Option<Entity<TextInput>> {
        let (key, pane) = self.board_pane(tile)?;
        if content::is_still(&pane) {
            return None;
        }
        let e = match self.boards.by.get(&key).and_then(|s| s.new_title.clone()) {
            Some(e) => e,
            None => text_box(&key, "Title", 4, Spot::NewTitle, false, cx),
        };
        e.update(cx, |b, cx| b.set_text("", cx));
        let st = self.boards.by.entry(key).or_default();
        st.new_in = Some(state.to_string());
        st.new_title = Some(e.clone());
        self.boards.at = Some((tile, Spot::NewTitle));
        Some(e)
    }

    /// Return in the new card's box (Swift's `create`): a title makes it in the tool, in the column's state, shown at
    /// the top of the column until it comes; nothing typed, the box goes. Where the keys go: the column's "+".
    fn board_make(&mut self, tile: TileId, cx: &mut Context<Self>) -> Option<Spot> {
        let (key, _) = self.board_pane(tile)?;
        let st = self.boards.by.get_mut(&key)?;
        let state = st.new_in.take()?;
        let title = st.new_title.as_ref().map(|e| e.read(cx).value().trim().to_string()).unwrap_or_default();
        if !title.is_empty() {
            let mut fields = Map::new();
            fields.insert("title".into(), Value::String(title));
            fields.insert("state".into(), Value::String(state.clone()));
            self.board_give(tile, PaneInput::Create { fields }, cx);
        }
        Some(Spot::New(state))
    }

    /// Esc in the new card's box: it goes.
    fn board_unnew(&mut self, tile: TileId) -> Option<Spot> {
        let (key, _) = self.board_pane(tile)?;
        let state = self.boards.by.get_mut(&key)?.new_in.take()?;
        self.boards.at = Some((tile, Spot::New(state.clone())));
        Some(Spot::New(state))
    }

    /// Return, Esc or a picker's keys in one of a board's boxes. A box's own event has no window: the keys go back to
    /// the pane at the next draw (`board_focus`).
    fn board_typed(&mut self, key: &str, spot: &Spot, ev: Ev, cx: &mut Context<Self>) {
        let Some(tile) = self.board_tile_of(key) else { return };
        let back = match (spot, ev) {
            (Spot::Title, Ev::Submit | Ev::Escape) => {
                self.board_save_title(tile, cx);
                Some(Spot::Open)
            }
            (Spot::Parent, Ev::Submit) => {
                self.board_save_parent(tile, cx);
                Some(Spot::Open)
            }
            (Spot::Parent, Ev::Escape) => {
                self.board_unsync_parent(key);
                Some(Spot::Open)
            }
            // Return is a new line in the description, as Swift's TextEditor's; ⌘↩ saves it (`board_body_save`)
            (Spot::Body, Ev::Submit) => {
                self.board_body_newline(tile, cx);
                None
            }
            (Spot::Body, Ev::Escape) => {
                self.board_cancel_body(tile);
                Some(Spot::EditBody)
            }
            (Spot::Comment, Ev::Submit) => {
                self.board_send_comment(tile, cx);
                None
            }
            (Spot::Comment, Ev::Escape) => Some(Spot::Open),
            (Spot::NewTitle, Ev::Submit) => self.board_make(tile, cx),
            (Spot::NewTitle, Ev::Escape) => self.board_unnew(tile),
            (Spot::Find, Ev::Menu(m)) => self.board_menu(tile, m, cx),
            _ => None,
        };
        if let Some(s) = back {
            self.boards.at = Some((tile, s));
            self.boards.keys_back = true;
        }
        cx.notify();
    }

    /// The keys back to the pane, if a box's event asked (lib.rs's render).
    pub(crate) fn board_focus(&mut self, window: &mut Window) {
        if std::mem::take(&mut self.boards.keys_back) {
            window.focus(&self.focus);
        }
    }
}

// ---- keys, clicks and VoiceOver
impl PanesView {
    /// whether one of the boards' boxes has the keys
    pub(crate) fn board_typing(&self, window: &Window, cx: &App) -> bool {
        self.boards.by.values().any(|st| {
            let mut boxes: Vec<&Entity<TextInput>> = st.new_title.iter().collect();
            if let Some(o) = &st.opened {
                boxes.extend([&o.title, &o.parent, &o.body, &o.comment, &o.find]);
            }
            boxes.iter().any(|e| e.read(cx).focus_handle(cx).is_focused(window))
        })
    }

    /// the box a spot is, if it's one
    fn board_box_of(&self, tile: TileId, spot: &Spot) -> Option<Entity<TextInput>> {
        let (key, _) = self.board_pane(tile)?;
        let st = self.boards.by.get(&key)?;
        if *spot == Spot::NewTitle {
            return st.new_title.clone();
        }
        let o = st.opened.as_ref()?;
        match spot {
            Spot::Title => Some(o.title.clone()),
            Spot::Parent => Some(o.parent.clone()),
            Spot::Body => Some(o.body.clone()),
            Spot::Comment => Some(o.comment.clone()),
            Spot::Find => Some(o.find.clone()),
            _ => None,
        }
    }

    /// What a board's control does, clicked, with ↩ or Space on it, or through its node (no window: the keys stay
    /// where they are, as VoiceOver's cursor is its own).
    pub(crate) fn board_press(&mut self, tile: TileId, spot: Spot, window: Option<&mut Window>, cx: &mut Context<Self>) {
        let Some((key, pane)) = self.board_pane(tile) else { return };
        let live = !content::is_still(&pane);
        let raw = board_json(&pane);
        self.tiles.focus(tile);
        self.boards.at = Some((tile, spot.clone()));
        let to = match &spot {
            Spot::Card(id) => {
                self.board_open(tile, id, cx);
                None
            }
            Spot::New(state) if live => self.board_new(tile, state, cx),
            Spot::Close => {
                self.board_close(tile);
                None
            }
            Spot::Link => {
                let url = self.boards.by.get(&key).and_then(|s| s.opened.as_ref()).and_then(|o| item_of(&raw, &o.id)).and_then(|i| str_of(i, "url"));
                if let Some(url) = url {
                    cx.open_url(&url);
                }
                None
            }
            Spot::Field(pick) if live => self.board_pick(tile, *pick, cx),
            Spot::Choice(row) if live => {
                self.board_choose(tile, row, cx);
                None
            }
            Spot::EditBody if live => self.board_start_body(tile, cx),
            Spot::SaveBody => {
                self.board_save_body(tile, cx);
                None
            }
            Spot::CancelBody => {
                self.board_cancel_body(tile);
                None
            }
            Spot::Child(r) => {
                if let Some(id) = id_by_ref(&raw, r) {
                    self.board_open(tile, &id, cx);
                }
                None
            }
            Spot::Send => {
                self.board_send_comment(tile, cx);
                None
            }
            Spot::NewTitle | Spot::Find | Spot::Body => self.board_box_of(tile, &spot),
            Spot::Title | Spot::Parent | Spot::Comment if live => self.board_box_of(tile, &spot),
            _ => None,
        };
        if let Some(w) = window {
            match to {
                Some(e) => {
                    let h = e.read(cx).focus_handle(cx);
                    w.focus(&h);
                }
                None => w.focus(&self.focus),
            }
        }
        cx.notify();
    }

    /// The keys on a board tile (lib.rs's `key_down` asks first): false if the focused tile isn't a board or the key
    /// isn't one of the board's.
    /// The keys a board pane takes now, as `board_key` does (MB-1254).
    pub(crate) fn board_hints<'k>(&self, h: next_actions::hints::Hints<'k>, tile: TileId, window: &Window, cx: &App) -> next_actions::hints::Hints<'k> {
        if self.board_typing(window, cx) {
            return h.key(&["enter"], "Save").key(&["escape"], "Cancel");
        }
        let Some((key, pane)) = self.board_pane(tile) else { return h };
        let live = !content::is_still(&pane);
        let at = self.boards.at.as_ref().filter(|(t, _)| *t == tile).map(|(_, s)| s);
        let opened = self.boards.by.get(&key).is_some_and(|s| s.opened.is_some());
        if opened && at.is_some_and(Spot::in_card) {
            return h
                .key(&["tab"], "Next field")
                .key_said(&["enter"], "Press")
                .when(live, |h| h.key(&["t"], "Title").key(&["b"], "Description").key(&["m"], "Comment"))
                .key(&["escape"], "Close");
        }
        let card = matches!(at, Some(Spot::Card(_)));
        h.key(&["down", "up"], "Move")
            .key(&["right", "left"], "Column")
            .when(card, |h| h.key(&["enter"], "Open").when(live, |h| h.key_said(&["shift+right", "shift+left"], "Move the card")))
            .when(live, |h| h.key(&["n"], "New card"))
    }

    pub(crate) fn board_key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let tile = self.tiles.focused;
        let Some((key, pane)) = self.board_pane(tile) else { return false };
        let live = !content::is_still(&pane);
        let ks = &e.keystroke;
        let shift = ks.modifiers.shift;
        let k = ks.key.as_str();
        if k == "tab" {
            return self.board_step(tile, if shift { -1 } else { 1 }, window, cx);
        }
        if self.board_typing(window, cx) {
            return false; // the box's own (its Return and Esc come back as `Ev`s)
        }
        let at = self.boards.at.clone().filter(|(t, _)| *t == tile).map(|(_, s)| s);
        let st = self.boards.by.get(&key);
        let opened = st.and_then(|s| s.opened.as_ref()).map(|o| o.picking);
        let naming = st.is_some_and(|s| s.new_in.is_some());
        let in_card = opened.is_some() && at.as_ref().is_some_and(Spot::in_card);
        match k {
            "enter" | "space" => {
                if let Some(s) = at {
                    self.board_press(tile, s, Some(window), cx);
                }
                true
            }
            "escape" => {
                match (&at, opened) {
                    (Some(Spot::NewTitle), _) if naming => {
                        self.board_unnew(tile);
                    }
                    (_, Some(Some(_))) if in_card => self.board_unpick(tile, cx),
                    (_, Some(None)) if in_card => self.board_close(tile),
                    _ => self.boards.at = None,
                }
                window.focus(&self.focus);
                true
            }
            "up" | "down" | "left" | "right" if !in_card => {
                let (dx, dy) = match k {
                    "up" => (0, -1),
                    "down" => (0, 1),
                    "left" => (-1, 0),
                    _ => (1, 0),
                };
                if !shift {
                    self.board_arrow(tile, dx, dy);
                } else if live {
                    self.board_shift(tile, dx, dy, cx);
                }
                window.focus(&self.focus);
                true
            }
            "n" if !in_card && live => {
                if let Some(state) = self.board_column_of_keys(tile) {
                    self.board_press(tile, Spot::New(state), Some(window), cx);
                }
                true
            }
            _ if in_card && live => {
                let to = match Pick::of_key(k) {
                    Some(Pick::Sprint) if sprints_of(&board_json(&pane)).is_empty() => return false,
                    Some(pick) => Spot::Field(pick),
                    None => match k {
                        "t" => Spot::Title,
                        "b" => Spot::EditBody,
                        "m" => Spot::Comment,
                        _ => return false,
                    },
                };
                self.board_press(tile, to, Some(window), cx);
                true
            }
            _ => false,
        }
    }

    /// Tab and ⇧Tab: on to the next control in the board's tile (round), a box taking the keys.
    fn board_step(&mut self, tile: TileId, by: i32, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let stops: Vec<Spot> = self.boards.seen.borrow().get(&tile).map(|v| v.iter().filter(|s| !s.disabled).filter_map(|s| s.spot.clone()).collect()).unwrap_or_default();
        if stops.is_empty() {
            return false;
        }
        let n = stops.len() as i32;
        let now = self.boards.at.as_ref().filter(|(t, _)| *t == tile).and_then(|(_, s)| stops.iter().position(|x| x == s));
        let next = match now {
            Some(i) => (i as i32 + by).rem_euclid(n),
            None if by < 0 => n - 1,
            None => 0,
        } as usize;
        let spot = stops[next].clone();
        self.boards.at = Some((tile, spot.clone()));
        if let (Spot::Card(id), Some((key, _))) = (&spot, self.board_pane(tile)) {
            self.boards.by.entry(key).or_default().selected = Some(id.clone());
        }
        match self.board_box_of(tile, &spot) {
            Some(e) => {
                let h = e.read(cx).focus_handle(cx);
                window.focus(&h);
            }
            None => window.focus(&self.focus),
        }
        true
    }

    /// A board tile's control clicked through its accessibility node: what a click on it does (lib.rs's `act`). None:
    /// not a board's tile.
    pub(crate) fn board_act(&mut self, tile: TileId, n: usize, cx: &mut Context<Self>) -> Option<bool> {
        self.board_pane(tile)?;
        let spot = self.boards.seen.borrow().get(&tile).and_then(|v| v.get(n).filter(|s| !s.disabled).and_then(|s| s.spot.clone()));
        Some(match spot {
            Some(s) => {
                self.board_press(tile, s, None, cx);
                true
            }
            None => false,
        })
    }

    /// The node of the control the keys are on, if it's a board's in the focused tile.
    pub(crate) fn board_at_node(&self) -> Option<u64> {
        let (t, s) = self.boards.at.as_ref().filter(|(t, _)| *t == self.tiles.focused)?;
        let n = self.boards.seen.borrow().get(t)?.iter().position(|x| x.spot.as_ref() == Some(s))?;
        (n < MAX).then(|| A_CARD0 + place(*t) * 100 + n as u64)
    }

    /// A board tile's controls and words as accessibility nodes (lib.rs's `fragment`), as a blocks tile's are.
    pub(crate) fn board_nodes(&self, tile: TileId, rects: &HashMap<u64, gpui::Bounds<gpui::Pixels>>) -> Vec<(NodeId, Node)> {
        let s = place(tile);
        let seen = self.boards.seen.borrow();
        let mut out = vec![];
        for (n, sn) in seen.get(&tile).into_iter().flatten().take(MAX).enumerate() {
            let id = A_CARD0 + s * 100 + n as u64;
            let Some(b) = rects.get(&id) else { continue };
            let mut node = Node::new(sn.role);
            node.set_label(sn.label.clone());
            node.set_author_id(sn.ident.clone());
            if let Some(v) = &sn.value {
                node.set_value(v.clone());
            }
            if let Some(on) = sn.toggled {
                node.set_toggled(if on { accesskit::Toggled::True } else { accesskit::Toggled::False });
            }
            if sn.selected {
                node.set_selected(true);
            }
            if sn.disabled {
                node.set_disabled();
            } else if sn.spot.is_some() {
                node.add_action(A11yAction::Click);
            }
            node.set_bounds(arect(*b));
            out.push((NodeId(id), node));
        }
        out
    }
}

// ---- drawing
impl PanesView {
    /// Notes a control (or words) drawn, in Tab's order; its node's bounds come from the element it gives.
    fn board_put(&self, tile: TileId, s: Seen) -> Option<AnyElement> {
        let mut seen = self.boards.seen.borrow_mut();
        let list = seen.entry(tile).or_default();
        let n = list.len();
        list.push(s);
        (n < MAX).then(|| track(&self.rects, A_CARD0 + place(tile) * 100 + n as u64).into_any_element())
    }

    /// A board tile (lib.rs's `fn board`): its columns as they show, each card dragged, dropped on and opened, a
    /// column's "+", the card open beside them, and the node's reason for the last input it refused.
    pub(crate) fn board_draw(&self, tile: TileId, b: &BoardView, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx).clone();
        let Some((key, pane)) = self.board_pane(tile) else { return div().into_any_element() };
        let live = !content::is_still(&pane);
        let raw = board_json(&pane);
        let none = BoardState::default();
        let st = self.boards.by.get(&key).unwrap_or(&none);
        self.boards.seen.borrow_mut().insert(tile, vec![]);
        let at = self.boards.at.as_ref().filter(|(t, _)| *t == tile).map(|(_, s)| s.clone());
        let cols = lay(b, st, &order_of(&raw));
        let tool = tool_name(raw.pointer("/project/leading_tool").and_then(Value::as_str));
        let mut board = div().id(("board", tile as usize)).flex().flex_row().gap_2().flex_1().min_w_0().h_full().overflow_x_scroll();
        for (ci, c) in cols.iter().enumerate() {
            // a column a state of the tool's maps onto: cards move and are made there
            let takes = live && c.to.is_some();
            board = board.child(self.board_column(tile, ci, c, st, at.as_ref(), takes, &tool, &p, cx));
        }
        let panel = match &st.opened {
            Some(o) => Some(self.board_panel(tile, o, &cols, st, &raw, at.as_ref(), live, &tool, &p, cx)),
            None => None,
        };
        let refused = st.refused.clone().map(|why| {
            let text = format!("⚠ {why}");
            let node = self.board_put(tile, Seen::read("pane-board-refused", Role::Status, text.clone()));
            div().absolute().bottom(px(8.)).left_0().right_0().flex().justify_center().child(
                div()
                    .relative()
                    .px(pt(Space::M))
                    .py(pt(6.))
                    .rounded(pt(Radius::CARD))
                    .bg(p.surface)
                    .border_1()
                    .border_color(alpha(p.alert, 0.5))
                    .text_color(p.alert)
                    .typed(TypeStyle::Callout, &p)
                    .children(node)
                    .child(text),
            )
        });
        div().relative().size_full().flex().flex_row().gap_2().child(board).children(panel).children(refused).into_any_element()
    }

    /// A column: its title and count, its "+" (where a state of the tool's maps onto it, its machine there), the new
    /// card being named in it, its cards, and room to drop one on.
    #[allow(clippy::too_many_arguments)]
    fn board_column(&self, tile: TileId, ci: usize, c: &Column, st: &BoardState, at: Option<&Spot>, takes: bool, tool: &str, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let mut head = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(pt(Space::XS))
            .text_xs()
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .text_color(p.dim)
            .child(div().flex_1().min_w_0().child(format!("{} · {}", c.name, c.cards.len())));
        let to = c.to.clone().unwrap_or_default();
        if takes {
            let spot = Spot::New(to.clone());
            let ident = format!("board-new-{}", c.category);
            let node = self.board_put(tile, Seen { ident, ..Seen::control(spot.clone(), Role::Button, format!("New card in {}", c.name)) });
            let on = at == Some(&spot);
            let on_click = click(tile, spot, cx);
            head = head.child(
                div()
                    .id(("board-new", tile as usize * 100 + ci))
                    .relative()
                    .flex_none()
                    .px(pt(Space::XS))
                    .rounded(pt(Radius::CHIP))
                    .cursor_pointer()
                    .when(on, |d| d.bg(alpha(p.accent, Fill::CHIP)))
                    .hover(|d| d.bg(alpha(p.text, Fill::HOVER_TARGET)))
                    .children(node)
                    .child(icon("plus").size(TypeStyle::Caption.size()).color(p.dim))
                    .on_click(on_click),
            );
        }
        let mut col = div().id(("column", tile as usize * 100 + ci)).flex_none().w(rems(13.)).h_full().flex().flex_col().gap_1().overflow_y_scroll().rounded(pt(Radius::CHIP)).child(head);
        // a new card being named here (Swift's PaneNewCard sheet)
        if let (Some(e), true) = (&st.new_title, takes && st.new_in.as_deref() == Some(to.as_str())) {
            let words = format!("New card in {}", c.name);
            col = col.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(pt(Space::XS))
                    .p(pt(Space::S))
                    .rounded_md()
                    .border_1()
                    .border_color(p.accent)
                    .bg(p.surface)
                    .child(div().typed(TypeStyle::Caption, p).font_weight(gpui::FontWeight::SEMIBOLD).child(words.clone()))
                    .child(self.board_box_el(tile, Spot::NewTitle, &words, e, at, TypeStyle::Callout, p, cx))
                    .child(div().typed(TypeStyle::Caption2, p).text_color(p.faint).child(format!("Return makes it in {tool}; open it to fill in the rest."))),
            );
        }
        for card in &c.cards {
            col = col.child(self.board_card_tile(tile, card, &c.name, &to, at, takes, p, cx));
        }
        if c.cards.is_empty() {
            let words = if c.category == "done" {
                "Nothing done yet"
            } else if takes {
                "Drop a card here"
            } else {
                "Nothing here"
            };
            col = col.child(div().flex().items_center().justify_center().min_h(pt(64.)).rounded_md().border_1().border_color(p.edge).text_xs().text_color(p.faint).child(words));
        }
        if takes {
            let hi = alpha(p.accent, Fill::CHIP);
            col = col.drag_over::<DragCard>(move |s, _, _, _| s.bg(hi)).on_drop(cx.listener(move |v, d: &DragCard, _, cx| {
                v.board_drop(tile, &d.id, &to, None, cx);
            }));
        }
        col.into_any_element()
    }

    /// A card on the board: a click opens it; dragged, it moves; a card dropped on it goes just before it. One on its
    /// way says so, dimmed, and takes nothing.
    #[allow(clippy::too_many_arguments)]
    fn board_card_tile(&self, tile: TileId, card: &Card, column: &str, to: &str, at: Option<&Spot>, takes: bool, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let adding = card.id.starts_with("adding:");
        let spot = Spot::Card(card.id.clone());
        let on = at == Some(&spot);
        let node = if adding {
            self.board_put(tile, Seen::read(format!("board-{}", card.id.replace(':', "-")), Role::ListItem, format!("{}, adding…", card.title)))
        } else {
            self.board_put(tile, Seen::control(spot.clone(), Role::Button, card_words(card, card.own_state().unwrap_or(column))))
        };
        let mut el = div()
            .id(SharedString::from(format!("board-card-{tile}-{}", card.id)))
            .relative()
            .flex()
            .flex_col()
            .gap_1()
            .p_2()
            .rounded_md()
            .when(on, |d| d.border(px(2.)).border_color(p.accent))
            .when(!on, |d| d.border_1().border_color(p.edge))
            .when(adding, |d| d.opacity(0.6))
            .children(node)
            .child(div().text_xs().text_color(p.dim).child(if adding { "Adding…".to_string() } else { card.reference.clone() }))
            .child(div().text_sm().child(card.title.clone()))
            // its own state where its column's title doesn't say it (Swift's `state(of:)`): "In QA" in In review
            .child(
                div()
                    .text_xs()
                    .text_color(p.dim)
                    .child([card.own_state().filter(|_| !adding).map(str::to_string), card.owner.clone(), card.priority.clone()].into_iter().flatten().collect::<Vec<_>>().join(" · ")),
            );
        if !adding {
            el = el.cursor_pointer().on_click(click(tile, spot, cx));
            if takes {
                let (id, to) = (card.id.clone(), to.to_string());
                let drag = DragCard { id: card.id.clone(), label: format!("{} {}", card.reference, card.title).trim().to_string() };
                let hi = p.accent;
                el = el
                    .on_drag(drag, |d, _, _, cx| cx.new(|_| BoardGhost(d.label.clone())))
                    .drag_over::<DragCard>(move |s, _, _, _| s.border_color(hi))
                    .on_drop(cx.listener(move |v, d: &DragCard, _, cx| {
                        v.board_drop(tile, &d.id, &to, Some(&id), cx);
                    }));
            }
        }
        el.into_any_element()
    }

    /// One of the board's boxes, as a blocks form's text box is drawn: its node, its frame lit while the keys are in
    /// it; a click in it gives it the keys.
    #[allow(clippy::too_many_arguments)]
    fn board_box_el(&self, tile: TileId, spot: Spot, label: &str, e: &Entity<TextInput>, at: Option<&Spot>, style: TypeStyle, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let on = at == Some(&spot);
        let value = e.read(cx).value().to_string();
        let node = self.board_put(tile, Seen { value: Some(value), ..Seen::control(spot.clone(), Role::TextInput, label) });
        let s = spot.clone();
        let down = cx.listener(move |v: &mut PanesView, _: &MouseDownEvent, window, cx| v.board_press(tile, s.clone(), Some(window), cx));
        div()
            .id(SharedString::from(format!("board-{tile}-{}", spot.ident())))
            .relative()
            .px(pt(Space::S))
            .py(pt(Space::XS))
            .rounded(pt(Radius::CONTROL))
            .bg(alpha(p.text, 0.05))
            .border_1()
            .border_color(if on { p.accent } else { p.edge })
            .typed(style, p)
            .children(node)
            .child(e.clone())
            .on_mouse_down(MouseButton::Left, down)
            .into_any_element()
    }

    /// A button with words (Open in Linear, Edit, Save, Send): greyed and taking nothing while it can't be used.
    #[allow(clippy::too_many_arguments)]
    fn board_button(&self, tile: TileId, spot: Spot, role: Role, words: String, at: Option<&Spot>, enabled: bool, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let on = at == Some(&spot);
        let node = self.board_put(tile, Seen { disabled: !enabled, ..Seen::control(spot.clone(), role, words.clone()) });
        let on_click = click(tile, spot.clone(), cx);
        div()
            .id(SharedString::from(format!("board-{tile}-{}", spot.ident())))
            .relative()
            .flex_none()
            .px(pt(Space::S))
            .py(pt(2.))
            .rounded(pt(Radius::CHIP))
            .border_1()
            .border_color(if on { p.accent } else { p.edge })
            .when(on, |d| d.bg(alpha(p.accent, Fill::CHIP)))
            .typed(TypeStyle::Callout, p)
            .text_color(if enabled { p.accent } else { p.dim })
            .when(!enabled, |d| d.opacity(0.55))
            .when(enabled, move |d| d.cursor_pointer().on_click(on_click))
            .children(node)
            .child(words)
            .into_any_element()
    }

    /// Words to read, with a node of their own (a description, "Asking Linear…").
    fn board_words(&self, tile: TileId, ident: &str, role: Role, words: String, style: TypeStyle, color: Rgba, p: &Palette) -> AnyElement {
        let node = self.board_put(tile, Seen::read(ident, role, words.clone()));
        div().relative().typed(style, p).text_color(color).children(node).child(words).into_any_element()
    }

    /// A card's description as a post's words (Swift's RefText.attributed, MB-660): its markdown, its links and @names
    /// each opening as a post's would (they go up as PanesEvent::Post), with a node of its own saying its words.
    fn board_rich(&self, tile: TileId, ident: &str, words: String, p: &Palette) -> AnyElement {
        let node = self.board_put(tile, Seen::read(ident, Role::Paragraph, words.clone()));
        let shown = next_posts::text::markdown(&words, &[], p, &self.posts, &format!("card-{tile}-{ident}"), 0, None);
        div().relative().children(node).child(shown).into_any_element()
    }

    /// A field's row (Swift's PaneCardView `row`): its name, its value (dimmed when it's none), its key; a click opens
    /// its picker.
    #[allow(clippy::too_many_arguments)]
    fn board_field(&self, tile: TileId, pick: Pick, value: &str, none: bool, at: Option<&Spot>, live: bool, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let spot = Spot::Field(pick);
        let on = at == Some(&spot);
        let node = self.board_put(tile, Seen { value: Some(value.to_string()), disabled: !live, ..Seen::control(spot.clone(), Role::ComboBox, pick.row()) });
        let on_click = click(tile, spot, cx);
        div()
            .id(SharedString::from(format!("board-{tile}-field-{}", pick.name())))
            .relative()
            .flex()
            .items_center()
            .gap(pt(Space::S))
            .px(pt(Space::XS))
            .py(pt(2.))
            .rounded(pt(Radius::CHIP))
            .when(on, |d| d.bg(alpha(p.accent, Fill::CHIP)))
            .when(!live, |d| d.opacity(0.55))
            .when(live, move |d| d.cursor_pointer().on_click(on_click))
            .children(node)
            .child(div().w(pt(84.)).flex_none().typed(TypeStyle::Callout, p).text_color(p.dim).child(pick.row()))
            .child(div().flex_1().min_w_0().typed(TypeStyle::Callout, p).text_color(if none { p.dim } else { p.text }).child(value.to_string()))
            .child(
                div()
                    .flex_none()
                    .w(pt(18.))
                    .h(pt(18.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(pt(4.))
                    .bg(alpha(p.text, 0.06))
                    .text_xs()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(p.faint)
                    .child(pick.key()),
            )
            .into_any_element()
    }

    /// A field's picker, under its row (Swift's PaneCardPicker, a sheet there): its box, then its rows, the keys' row
    /// lit; ↩ takes it, Esc goes back to the card.
    fn board_picker(&self, tile: TileId, o: &Opened, raw: &Value, at: Option<&Spot>, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let Some(pick) = o.picking else { return div().into_any_element() };
        let find = o.find.read(cx).value().to_string();
        let rows = pick_rows(pick, raw, &find, &o.chosen);
        let lit = o.row.min(rows.len().saturating_sub(1));
        let mut list = div()
            .flex()
            .flex_col()
            .gap(pt(2.))
            .ml(pt(Space::S))
            .p(pt(Space::S))
            .rounded(pt(Radius::CONTROL))
            .bg(p.surface)
            .border_1()
            .border_color(p.edge)
            .child(div().typed(TypeStyle::Subheadline, p).font_weight(gpui::FontWeight::SEMIBOLD).child(pick.title()))
            .child(self.board_box_el(tile, Spot::Find, pick.prompt(), &o.find, at, TypeStyle::Callout, p, cx));
        for (i, r) in rows.iter().enumerate() {
            let spot = Spot::Choice(r.id.clone());
            let on = i == lit || at == Some(&spot);
            let role = if r.ticked.is_some() { Role::CheckBox } else { Role::ListBoxOption };
            let node = self.board_put(tile, Seen { value: r.detail.clone(), toggled: r.ticked, selected: i == lit, ..Seen::control(spot.clone(), role, r.title.clone()) });
            let on_click = click(tile, spot, cx);
            list = list.child(
                div()
                    .id(SharedString::from(format!("board-{tile}-pick-{i}")))
                    .relative()
                    .flex()
                    .items_center()
                    .gap(pt(Space::S))
                    .px(pt(Space::S))
                    .py(pt(3.))
                    .rounded(pt(Radius::CHIP))
                    .cursor_pointer()
                    .when(on, |d| d.bg(alpha(p.accent, Fill::CHIP)))
                    .hover(|d| d.bg(alpha(p.text, Fill::HOVER_TARGET)))
                    .children(node)
                    .children(r.ticked.map(|t| div().flex_none().text_color(if t { p.done } else { p.dim }).child(if t { "☑" } else { "☐" })))
                    .child(div().flex_1().min_w_0().typed(TypeStyle::Callout, p).child(r.title.clone()))
                    .children(r.detail.clone().map(|x| div().typed(TypeStyle::Caption, p).text_color(p.dim).child(x)))
                    .on_click(on_click),
            );
        }
        if rows.is_empty() {
            list = list.child(div().typed(TypeStyle::Callout, p).text_color(p.dim).child("Nothing matches"));
        }
        if pick == Pick::Labels {
            list = list.child(div().typed(TypeStyle::Caption, p).text_color(p.faint).child("Return ticks a label; Done (or Esc) sends them."));
        }
        list.into_any_element()
    }

    /// One comment: who and when, then its words; one being sent dimmed, saying so.
    fn board_comment(&self, tile: TileId, who: &str, when: Option<String>, body: &str, note: Option<&str>, p: &Palette) -> AnyElement {
        let label = match note {
            Some(n) => format!("{who}, {}: {body}", n.to_lowercase()),
            None => format!("{who}: {body}"),
        };
        let node = self.board_put(tile, Seen::read("card-comment-row", Role::Label, label));
        div()
            .relative()
            .flex()
            .flex_col()
            .gap(pt(2.))
            .when(note.is_some(), |d| d.opacity(0.6))
            .children(node)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(pt(6.))
                    .child(div().typed(TypeStyle::Callout, p).font_weight(gpui::FontWeight::SEMIBOLD).child(who.to_string()))
                    .children(when.map(|w| div().typed(TypeStyle::Caption, p).text_color(p.faint).child(w)))
                    .children(note.map(|n| div().typed(TypeStyle::Caption, p).text_color(p.faint).child(n.to_string()))),
            )
            .child(div().typed(TypeStyle::Callout, p).child(body.to_string()))
            .into_any_element()
    }

    /// The open card beside the board (Swift's PaneCardView, as the Mac has it): its ref and kind, "Open in Linear"
    /// and ✕; its title; its fields with their keys, a picker under the one open; its parent; its description; its
    /// sub-issues; its comments and the box to add one. Its machine away, it's there to read.
    #[allow(clippy::too_many_arguments)]
    fn board_panel(&self, tile: TileId, o: &Opened, cols: &[Column], st: &BoardState, raw: &Value, at: Option<&Spot>, live: bool, tool: &str, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let id = o.id.clone();
        let it = item_of(raw, &id).cloned().unwrap_or(Value::Null);
        let text = |name: &str| st.text(raw, &id, name);
        // its State row: the tool's state it's in (or is moving to), not its column's title
        let column = cols.iter().flat_map(|c| &c.cards).find(|x| x.id == id).map(|x| x.state.clone()).filter(|s| !s.is_empty()).or_else(|| str_of(&it, "state")).unwrap_or_default();
        let title = text("title").unwrap_or_default();
        // the boxes follow the node's title and parent while they aren't typed in (Swift's onChange)
        {
            let parent = text("parent");
            let mut basis = o.basis.borrow_mut();
            if basis.0.as_deref() != Some(title.as_str()) && at != Some(&Spot::Title) {
                o.title.update(cx, |b, cx| b.set_text(&title, cx));
                basis.0 = Some(title.clone());
            }
            if basis.1 != parent && at != Some(&Spot::Parent) {
                let t = parent.clone().unwrap_or_default();
                o.parent.update(cx, |b, cx| b.set_text(&t, cx));
                basis.1 = parent;
            }
        }
        let mut panel = div()
            .id(("board-card", tile as usize))
            .flex_none()
            .w(relative(0.45))
            .min_w(pt(300.))
            .max_w(pt(520.))
            .h_full()
            .overflow_y_scroll()
            .border_l_1()
            .border_color(p.edge)
            .pl(pt(Space::M))
            .pr(pt(Space::XS))
            .flex()
            .flex_col()
            .gap(pt(Space::M));

        // its ref and kind, Open in Linear, ✕; the card itself has the keys (S, A, P…) once it's opened
        let r = str_of(&it, "ref");
        let words = format!("{} {title}", r.clone().unwrap_or_default()).trim().to_string();
        let node = self.board_put(tile, Seen { selected: at == Some(&Spot::Open), ..Seen::control(Spot::Open, Role::Group, words) });
        let mut head = div().relative().flex().items_center().gap(pt(Space::S)).children(node);
        if let Some(r) = r {
            head = head.child(div().typed(TypeStyle::Callout, p).font_weight(gpui::FontWeight::SEMIBOLD).text_color(p.dim).child(r));
        }
        if let Some(k) = str_of(&it, "kind") {
            head = head.child(div().typed(TypeStyle::Caption, p).text_color(p.dim).child(k));
        }
        head = head.child(div().flex_1());
        if str_of(&it, "url").is_some() {
            head = head.child(self.board_button(tile, Spot::Link, Role::Link, format!("Open in {tool}"), at, true, p, cx));
        }
        let node = self.board_put(tile, Seen::control(Spot::Close, Role::Button, "Put the card away"));
        let on_close = click(tile, Spot::Close, cx);
        head = head.child(
            div()
                .id(("board-card-close", tile as usize))
                .relative()
                .flex_none()
                .cursor_pointer()
                .rounded(pt(Radius::CHIP))
                .when(at == Some(&Spot::Close), |d| d.bg(alpha(p.accent, Fill::CHIP)))
                .children(node)
                .child(icon("xmark.circle.fill").size(TypeStyle::Title3.size()).color(p.dim))
                .on_click(on_close),
        );
        panel = panel.child(head);

        // its title
        panel = panel.child(if live {
            self.board_box_el(tile, Spot::Title, "Title", &o.title, at, TypeStyle::Title3, p, cx)
        } else {
            self.board_words(tile, "card-title", Role::Heading, title.clone(), TypeStyle::Title3, p.text, p)
        });

        // its fields, each with its key, and the picker open under its row
        let mut fields = div().flex().flex_col().gap(pt(Space::XS));
        let sprints = sprints_of(raw);
        for pick in Pick::ALL {
            if pick == Pick::Sprint && sprints.is_empty() {
                continue;
            }
            let (value, none) = match pick {
                Pick::State => (column.clone(), false),
                Pick::Owner => match text("owner") {
                    Some(h) => (person_name(raw, &h).unwrap_or(h), false),
                    None => ("No one".to_string(), true),
                },
                Pick::Priority => {
                    let v = text("priority");
                    (priority_title(v.as_deref()), v.is_none())
                }
                Pick::Labels => {
                    let n = names(st.field(raw, &id, "labels"));
                    if n.is_empty() { ("None".to_string(), true) } else { (n.join(", "), false) }
                }
                Pick::Date => match text("target") {
                    Some(d) => (d, false),
                    None => ("No date".to_string(), true),
                },
                Pick::Estimate => match st.field(raw, &id, "estimate").and_then(|v| v.as_f64()) {
                    Some(e) => (estimate_text(e), false),
                    None => ("None".to_string(), true),
                },
                Pick::Sprint => match text("sprint") {
                    Some(s) => (sprints.iter().find(|(i, _)| *i == s).map(|(_, n)| n.clone()).unwrap_or(s), false),
                    None => ("None".to_string(), true),
                },
            };
            fields = fields.child(self.board_field(tile, pick, &value, none, at, live, p, cx));
            if o.picking == Some(pick) {
                fields = fields.child(self.board_picker(tile, o, raw, at, p, cx));
            }
        }
        let parent_row = div().flex().items_center().gap(pt(Space::S)).px(pt(Space::XS)).child(div().w(pt(84.)).flex_none().typed(TypeStyle::Callout, p).text_color(p.dim).child("Parent"));
        fields = fields.child(if live {
            parent_row.child(div().flex_1().min_w_0().child(self.board_box_el(tile, Spot::Parent, "Parent", &o.parent, at, TypeStyle::Callout, p, cx)))
        } else {
            parent_row.child(div().typed(TypeStyle::Callout, p).child(text("parent").unwrap_or_default()))
        });
        if let Some(made) = str_of(&it, "created_at") {
            let changed = str_of(&it, "updated_at").map(|u| format!(" · changed {}", prefix(&u, 10))).unwrap_or_default();
            fields = fields.child(div().typed(TypeStyle::Caption, p).text_color(p.faint).child(format!("Made {}{changed}", prefix(&made, 10))));
        }
        panel = panel.child(fields).child(rule(p));

        // its description: Asking Linear… until the open's answered, then what came, or that it didn't
        let has_body = it.get("body").is_some_and(Value::is_string);
        let has_comments = it.get("comments").is_some_and(|c| !c.is_null());
        let mut dhead = div().flex().items_center().gap(pt(Space::S)).child(div().flex_1().typed(TypeStyle::Headline, p).child("Description"));
        if o.editing {
            dhead = dhead
                .child(self.board_button(tile, Spot::CancelBody, Role::Button, "Cancel".into(), at, true, p, cx))
                .child(self.board_button(tile, Spot::SaveBody, Role::Button, "Save".into(), at, true, p, cx));
        } else {
            dhead = dhead.child(self.board_button(tile, Spot::EditBody, Role::Button, "Edit (B)".into(), at, live, p, cx));
        }
        let mut desc = div().flex().flex_col().gap(pt(Space::S)).child(dhead);
        desc = if o.editing {
            desc.child(self.board_box_el(tile, Spot::Body, "Description", &o.body, at, TypeStyle::Body, p, cx))
                .child(div().typed(TypeStyle::Caption, p).text_color(p.faint).child(format!("⌘Return saves it to {tool}, Esc puts it back.")))
        } else if let Some(t) = text("body") {
            desc.child(self.board_rich(tile, "card-description", t, p))
        } else if !has_body && !has_comments && !o.answered {
            desc.child(self.board_words(tile, "card-asking", Role::Status, format!("Asking {tool}…"), TypeStyle::Callout, p.dim, p))
        } else if !has_body && !has_comments {
            desc.child(self.board_words(tile, "card-asking", Role::Status, format!("{tool} didn't send this card's description."), TypeStyle::Callout, p.dim, p))
        } else {
            desc.child(self.board_words(tile, "card-description", Role::Label, "No description".into(), TypeStyle::Body, p.dim, p))
        };
        panel = panel.child(desc);

        // its sub-issues: each opens its card, where the board has it
        let children: Vec<String> = it.get("children").and_then(Value::as_array).map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect()).unwrap_or_default();
        if !children.is_empty() {
            let mut subs = div().flex().flex_col().gap(pt(Space::XS)).child(div().typed(TypeStyle::Headline, p).child("Sub-issues"));
            for r in children {
                let child_title = id_by_ref(raw, &r).and_then(|c| item_of(raw, &c).and_then(|i| str_of(i, "title"))).unwrap_or_default();
                let spot = Spot::Child(r.clone());
                let node = self.board_put(tile, Seen::control(spot.clone(), Role::Button, format!("{r} {child_title}").trim().to_string()));
                let on = at == Some(&spot);
                let on_click = click(tile, spot, cx);
                subs = subs.child(
                    div()
                        .id(SharedString::from(format!("board-{tile}-child-{r}")))
                        .relative()
                        .flex()
                        .gap(pt(6.))
                        .cursor_pointer()
                        .rounded(pt(Radius::CHIP))
                        .when(on, |d| d.bg(alpha(p.accent, Fill::CHIP)))
                        .children(node)
                        .child(div().flex_none().typed(TypeStyle::Callout, p).text_color(p.dim).child(r))
                        .child(div().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().typed(TypeStyle::Callout, p).child(child_title))
                        .on_click(on_click),
                );
            }
            panel = panel.child(subs);
        }

        // its comments, those being sent, and the box to add one
        let mut talk = div().flex().flex_col().gap(pt(Space::S)).child(div().typed(TypeStyle::Headline, p).child("Comments"));
        let shown = comments_of(raw, &id);
        for c in shown.clone().unwrap_or_default() {
            let who = c.author.as_deref().map(|a| person_name(raw, a).unwrap_or_else(|| a.to_string())).unwrap_or_else(|| "Someone".into());
            let when = c.at.as_deref().map(|t| prefix(t, 16).replace('T', " "));
            talk = talk.child(self.board_comment(tile, &who, when, &c.body, None, p));
        }
        let saying = st.saying(raw, &id);
        for (body, out) in &saying {
            talk = talk.child(self.board_comment(tile, "You", None, body, out.then_some("Sending…"), p));
        }
        if shown.as_ref().is_some_and(Vec::is_empty) && saying.is_empty() {
            talk = talk.child(div().typed(TypeStyle::Callout, p).text_color(p.dim).child("No comments yet"));
        }
        if live {
            let empty = o.comment.read(cx).value().trim().is_empty();
            talk = talk.child(
                div()
                    .flex()
                    .items_end()
                    .gap(pt(Space::S))
                    .child(div().flex_1().min_w_0().child(self.board_box_el(tile, Spot::Comment, &format!("Comment in {tool}"), &o.comment, at, TypeStyle::Callout, p, cx)))
                    .child(self.board_button(tile, Spot::Send, Role::Button, "Send".into(), at, !empty, p, cx)),
            );
        }
        panel = panel.child(rule(p)).child(talk);
        panel.into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{TestAppContext, VisualTestContext, point, size};
    use next_board::SharedBoard;
    use next_ui::a11y::Screen;
    use std::rc::Rc;
    use std::time::Duration;

    type Fixture = Rc<RefCell<next_board::FixtureBoard>>;

    /// The fixture's Linear board (pane_1, the view's first tile), its extension not answering until told; the keys
    /// in the panes.
    fn linear(cx: &mut TestAppContext) -> (Entity<PanesView>, Fixture, &mut VisualTestContext) {
        cx.update(|cx| {
            next_theme::install(cx, "night");
            next_ui::text_input::bind_keys(cx);
        });
        let fx = Rc::new(RefCell::new(next_board::FixtureBoard::new()));
        fx.borrow_mut().pane_delay = Duration::from_secs(3600);
        let board: SharedBoard = fx.clone();
        let (v, cx) = cx.add_window_view(|_, cx| PanesView::new(board, cx));
        draw(&v, cx);
        cx.update(|window, cx| window.focus(&v.focus_handle(cx)));
        (v, fx, cx)
    }

    fn draw(v: &Entity<PanesView>, cx: &mut VisualTestContext) {
        let v = v.clone();
        cx.draw(point(px(0.), px(0.)), size(px(1400.), px(800.)), move |_, _| div().size_full().child(v));
    }

    /// keys pressed, then drawn (a box's Return or Esc gives the keys back at the next draw)
    fn keys(v: &Entity<PanesView>, k: &str, cx: &mut VisualTestContext) {
        cx.simulate_keystrokes(k);
        draw(v, cx);
    }

    fn typed(v: &Entity<PanesView>, text: &str, cx: &mut VisualTestContext) {
        cx.simulate_input(text);
        draw(v, cx);
    }

    /// the extension answers what's out now, and the view's timer asks once
    fn answer(fx: &Fixture, cx: &mut VisualTestContext) {
        fx.borrow_mut().pane_delay = Duration::ZERO;
        cx.executor().advance_clock(crate::POLL * 2);
        cx.run_until_parked();
    }

    /// what's sent from now waits until `answer`
    fn hold(fx: &Fixture) {
        fx.borrow_mut().pane_delay = Duration::from_secs(3600);
    }

    fn tile(v: &Entity<PanesView>, cx: &mut VisualTestContext) -> TileId {
        v.read_with(cx, |v, _| v.tiles.focused)
    }

    fn sent(fx: &Fixture) -> Vec<PaneInput> {
        fx.borrow().pane_inputs.iter().map(|(_, i)| i.clone()).collect()
    }

    fn edit(id: &str, name: &str, value: Value) -> PaneInput {
        let mut fields = Map::new();
        fields.insert(name.into(), value);
        PaneInput::Edit { item: id.into(), fields }
    }

    /// a column's cards as they show, by id
    fn cards_in(v: &Entity<PanesView>, column: &str, cx: &mut VisualTestContext) -> Vec<String> {
        draw(v, cx);
        v.read_with(cx, |v, _| {
            let (key, pane) = v.board_pane(v.tiles.focused).expect("a board");
            let Body::Board(b) = content::body(&pane) else { panic!("a board") };
            let none = BoardState::default();
            let st = v.boards.by.get(&key).unwrap_or(&none);
            lay(&b, st, &order_of(&board_json(&pane))).into_iter().find(|c| c.name == column).map(|c| c.cards.into_iter().map(|x| x.id).collect()).unwrap_or_default()
        })
    }

    /// One node as a screen reader has it.
    #[derive(Clone, Debug, PartialEq)]
    struct Ctl {
        role: Role,
        label: String,
        value: Option<String>,
        toggled: Option<bool>,
        disabled: bool,
        clicks: bool,
        ident: String,
    }

    /// the focused tile's nodes, in order
    fn ctls(v: &Entity<PanesView>, cx: &mut VisualTestContext) -> Vec<Ctl> {
        draw(v, cx);
        let (frag, base) = v.read_with(cx, |v, cx| (v.fragment(cx), A_CARD0 + place(v.tiles.focused) * 100));
        let mut out: Vec<(u64, Ctl)> = frag
            .nodes
            .iter()
            .filter(|(i, _)| (base..base + 100).contains(&i.0))
            .map(|(i, n)| {
                (i.0, Ctl {
                    role: n.role(),
                    label: n.label().unwrap_or_default().to_string(),
                    value: n.value().map(str::to_string),
                    toggled: n.toggled().map(|t| t == accesskit::Toggled::True),
                    disabled: n.is_disabled(),
                    clicks: n.supports_action(A11yAction::Click),
                    ident: n.author_id().unwrap_or_default().to_string(),
                })
            })
            .collect();
        out.sort_by_key(|(i, _)| *i);
        out.into_iter().map(|(_, c)| c).collect()
    }

    fn by_ident(all: &[Ctl], ident: &str) -> Ctl {
        all.iter().find(|c| c.ident == ident).cloned().unwrap_or_else(|| panic!("no node {ident}: {all:?}"))
    }

    fn has(all: &[Ctl], label: &str) -> bool {
        all.iter().any(|c| c.label == label)
    }

    fn at(v: &Entity<PanesView>, cx: &mut VisualTestContext) -> Option<Spot> {
        v.read_with(cx, |v, _| v.boards.at.clone().map(|(_, s)| s))
    }

    /// a click on the node with this identifier, as VoiceOver's
    fn click_node(v: &Entity<PanesView>, ident: &str, cx: &mut VisualTestContext) -> bool {
        draw(v, cx);
        let id = v.read_with(cx, |v, _| {
            let t = v.tiles.focused;
            let n = v.boards.seen.borrow()[&t].iter().position(|s| s.ident == ident).unwrap_or_else(|| panic!("no node {ident}"));
            A_CARD0 + place(t) * 100 + n as u64
        });
        let req = accesskit::ActionRequest { action: A11yAction::Click, target_node: NodeId(id), target_tree: accesskit::TreeId::ROOT, data: None };
        v.update(cx, |v, cx| v.act(&req, cx))
    }

    /// VEL-29's card opened with the keys, its open answered, and what's sent from then held
    fn opened(v: &Entity<PanesView>, fx: &Fixture, cx: &mut VisualTestContext) {
        keys(v, "down right right enter", cx);
        assert_eq!(sent(fx), [PaneInput::Open { item: "lin_0".into() }]);
        answer(fx, cx);
        hold(fx);
        draw(v, cx);
    }

    #[gpui::test]
    fn a_card_dropped_on_another_column_moves_there_at_once_and_settles_where_the_node_puts_it(cx: &mut TestAppContext) {
        let (v, fx, cx) = linear(cx);
        let t = tile(&v, cx);
        // VEL-31, Todo, dropped on In Progress
        assert!(v.update(cx, |v, cx| v.board_drop(t, "lin_2", "In Progress", None, cx)), "taken");
        assert_eq!(sent(&fx), [PaneInput::Move { item: "lin_2".into(), to: "In Progress".into() }], "as Swift's move");
        assert_eq!(cards_in(&v, "In progress", cx), ["lin_0", "lin_1", "lin_2"], "there before any answer");
        assert_eq!(cards_in(&v, "Todo", cx), ["lin_3"]);
        assert_eq!(by_ident(&ctls(&v, cx), "board-card-lin_2").label, "VEL-31 Themes and zoom, In progress, james", "and said there: its column, which says its state");
        answer(&fx, cx);
        assert_eq!(cards_in(&v, "In progress", cx), ["lin_0", "lin_1", "lin_2"], "where the node put it");
        assert!(v.read_with(cx, |v, _| v.boards.by["pane_1"].out.is_none()), "nothing out");
        // where it is already, or a state the board doesn't list: nothing goes
        assert!(!v.update(cx, |v, cx| v.board_drop(t, "lin_2", "In Progress", None, cx)));
        assert!(!v.update(cx, |v, cx| v.board_drop(t, "lin_3", "Shipped", None, cx)));
        assert_eq!(sent(&fx).len(), 1);
        // the keys: the arrows pick VEL-32 in Todo, ⇧→ moves it a column, ⇧← back
        hold(&fx);
        keys(&v, "down right", cx);
        assert_eq!(at(&v, cx), Some(Spot::Card("lin_3".into())));
        keys(&v, "shift-right", cx);
        assert_eq!(sent(&fx)[1], PaneInput::Move { item: "lin_3".into(), to: "In Progress".into() });
        assert_eq!(cards_in(&v, "In progress", cx), ["lin_0", "lin_1", "lin_2", "lin_3"]);
        assert_eq!(at(&v, cx), Some(Spot::Card("lin_3".into())), "the keys go with it");
        keys(&v, "shift-left", cx);
        assert_eq!(sent(&fx).len(), 2, "waits its turn behind the move out");
        assert_eq!(cards_in(&v, "Todo", cx), ["lin_3"], "shown back at once all the same");
        answer(&fx, cx);
        assert_eq!(sent(&fx)[2], PaneInput::Move { item: "lin_3".into(), to: "Todo".into() }, "its turn");
    }

    #[gpui::test]
    fn a_card_dropped_on_a_card_goes_just_before_it_and_shift_arrows_rank_it(cx: &mut TestAppContext) {
        let (v, fx, cx) = linear(cx);
        let t = tile(&v, cx);
        // VEL-30 onto VEL-29, the same column: a rank alone
        assert!(v.update(cx, |v, cx| v.board_drop(t, "lin_1", "In Progress", Some("lin_0"), cx)));
        assert_eq!(sent(&fx), [PaneInput::Rank { item: "lin_1".into(), before: Some("lin_0".into()), after: None }]);
        assert_eq!(cards_in(&v, "In progress", cx), ["lin_1", "lin_0"], "before it at once");
        answer(&fx, cx);
        assert_eq!(cards_in(&v, "In progress", cx), ["lin_1", "lin_0"], "where the node put it");
        assert!(!v.update(cx, |v, cx| v.board_drop(t, "lin_1", "In Progress", Some("lin_1"), cx)), "on itself: nothing");
        // ⇧↓: just after the card below
        hold(&fx);
        v.update(cx, |v, _| v.boards.at = Some((t, Spot::Card("lin_1".into()))));
        keys(&v, "shift-down", cx);
        assert_eq!(sent(&fx)[1], PaneInput::Rank { item: "lin_1".into(), before: None, after: Some("lin_0".into()) });
        assert_eq!(cards_in(&v, "In progress", cx), ["lin_0", "lin_1"]);
        // ⇧↑ while that's out: it waits its turn, shown meanwhile
        keys(&v, "shift-up", cx);
        assert_eq!(sent(&fx).len(), 2, "a board takes one at a time");
        assert_eq!(cards_in(&v, "In progress", cx), ["lin_1", "lin_0"]);
        answer(&fx, cx);
        assert_eq!(sent(&fx)[2], PaneInput::Rank { item: "lin_1".into(), before: Some("lin_0".into()), after: None }, "its turn");
        answer(&fx, cx);
        assert_eq!(cards_in(&v, "In progress", cx), ["lin_1", "lin_0"]);
        // onto a card in another column: the move, then the rank behind it
        hold(&fx);
        assert!(v.update(cx, |v, cx| v.board_drop(t, "lin_2", "In Progress", Some("lin_0"), cx)));
        assert_eq!(sent(&fx)[3], PaneInput::Move { item: "lin_2".into(), to: "In Progress".into() });
        assert_eq!(sent(&fx).len(), 4, "the rank waits for the move");
        assert_eq!(cards_in(&v, "In progress", cx), ["lin_1", "lin_2", "lin_0"], "both shown at once");
        answer(&fx, cx);
        assert_eq!(sent(&fx)[4], PaneInput::Rank { item: "lin_2".into(), before: Some("lin_0".into()), after: None });
        answer(&fx, cx);
        assert_eq!(cards_in(&v, "In progress", cx), ["lin_1", "lin_2", "lin_0"], "settled");
        assert_eq!(cards_in(&v, "Todo", cx), ["lin_3"]);
    }

    #[gpui::test]
    fn a_card_opens_with_return_or_its_node_and_shows_its_detail_beside_the_board(cx: &mut TestAppContext) {
        let (v, fx, cx) = linear(cx);
        keys(&v, "down right right", cx);
        assert_eq!(at(&v, cx), Some(Spot::Card("lin_0".into())), "Backlog's card, then Todo's, then In Progress's");
        let (want, got) = cx.update(|window, cx| (v.read(cx).board_at_node(), v.read(cx).focus(window, cx)));
        assert!(want.is_some());
        assert_eq!(got.map(|n| n.0), want, "a screen reader's focus is on the card the keys are on");
        keys(&v, "enter", cx);
        assert_eq!(sent(&fx), [PaneInput::Open { item: "lin_0".into() }], "as Swift's open");
        let all = ctls(&v, cx);
        assert_eq!(by_ident(&all, "card-title").value.as_deref(), Some("Rewrite the Mac app on GPUI"));
        assert_eq!(by_ident(&all, "card-title").role, Role::TextInput);
        fn field(all: &[Ctl], f: &str) -> Option<String> {
            by_ident(all, &format!("card-field-{f}")).value
        }
        assert_eq!(field(&all, "state").as_deref(), Some("In Progress"));
        assert_eq!(field(&all, "owner").as_deref(), Some("velocity"));
        assert_eq!(field(&all, "priority").as_deref(), Some("High"));
        assert_eq!(field(&all, "labels").as_deref(), Some("None"));
        assert_eq!(field(&all, "date").as_deref(), Some("No date"));
        assert_eq!(field(&all, "estimate").as_deref(), Some("None"));
        assert!(!all.iter().any(|c| c.ident == "card-field-sprint"), "no sprints, no row");
        assert_eq!(by_ident(&all, "card-field-priority").role, Role::ComboBox);
        assert_eq!(by_ident(&all, "card-asking").label, "Asking Linear…");
        assert_eq!(by_ident(&all, "card-asking").role, Role::Status);
        assert!(by_ident(&all, "card-send").disabled, "nothing typed to send");
        answer(&fx, cx);
        assert_eq!(by_ident(&ctls(&v, cx), "card-asking").label, "Linear didn't send this card's description.", "answered with none");
        // another card through its node
        assert!(click_node(&v, "board-card-lin_5", cx));
        assert_eq!(sent(&fx)[1], PaneInput::Open { item: "lin_5".into() });
        let all = ctls(&v, cx);
        assert_eq!(by_ident(&all, "card-title").value.as_deref(), Some("Spike: thread view"));
        assert_eq!(by_ident(&all, "card-asking").label, "Asking Linear…", "asked anew");
        // Esc puts it away, the keys on its card
        keys(&v, "escape", cx);
        assert!(!ctls(&v, cx).iter().any(|c| c.ident == "card-title"));
        assert_eq!(at(&v, cx), Some(Spot::Card("lin_5".into())));
        // ✕ too
        keys(&v, "enter", cx);
        assert!(click_node(&v, "card-close", cx));
        assert!(!ctls(&v, cx).iter().any(|c| c.ident == "card-title"));
    }

    #[gpui::test]
    fn a_cards_fields_change_from_their_pickers_and_title_box_and_show_at_once(cx: &mut TestAppContext) {
        let (v, fx, cx) = linear(cx);
        opened(&v, &fx, cx);
        // P: its picker, the keys in its box; ↓ ↓ ↩ takes Normal
        keys(&v, "p", cx);
        assert_eq!(at(&v, cx), Some(Spot::Find));
        let all = ctls(&v, cx);
        let rows: Vec<_> = all.iter().filter(|c| c.role == Role::ListBoxOption).map(|c| c.label.clone()).collect();
        assert_eq!(rows, ["Urgent", "High", "Normal", "Low", "No priority"]);
        keys(&v, "down down enter", cx);
        assert_eq!(sent(&fx)[1], edit("lin_0", "priority", json!("normal")), "as Swift's edit");
        assert_eq!(by_ident(&ctls(&v, cx), "card-field-priority").value.as_deref(), Some("Normal"), "before any answer");
        assert_eq!(at(&v, cx), Some(Spot::Field(Pick::Priority)), "the keys back on its row");
        answer(&fx, cx);
        assert_eq!(by_ident(&ctls(&v, cx), "card-field-priority").value.as_deref(), Some("Normal"), "the node's now");
        // E, a number typed
        hold(&fx);
        keys(&v, "e", cx);
        typed(&v, "3", cx);
        assert!(has(&ctls(&v, cx), "Estimate 3"), "the number as a row of its own");
        keys(&v, "enter", cx);
        assert_eq!(sent(&fx)[2], edit("lin_0", "estimate", json!(3.0)));
        assert_eq!(by_ident(&ctls(&v, cx), "card-field-estimate").value.as_deref(), Some("3"));
        // D, a date typed, while the estimate's out: it waits its turn, shown meanwhile
        keys(&v, "d", cx);
        typed(&v, "2026-12-01", cx);
        keys(&v, "enter", cx);
        assert_eq!(sent(&fx).len(), 3);
        assert_eq!(by_ident(&ctls(&v, cx), "card-field-date").value.as_deref(), Some("2026-12-01"));
        answer(&fx, cx);
        assert_eq!(sent(&fx)[3], edit("lin_0", "target", json!("2026-12-01")));
        answer(&fx, cx);
        // A, through VoiceOver: its row's node opens it, a row's node takes it
        hold(&fx);
        assert!(click_node(&v, "card-field-owner", cx));
        assert!(click_node(&v, "card-pick--", cx), "No one");
        assert_eq!(sent(&fx)[4], edit("lin_0", "owner", Value::Null));
        assert_eq!(by_ident(&ctls(&v, cx), "card-field-owner").value.as_deref(), Some("No one"));
        answer(&fx, cx);
        // S: a state is a move
        hold(&fx);
        cx.update(|window, cx| window.focus(&v.focus_handle(cx)));
        v.update(cx, |v, _| v.boards.at = Some((v.tiles.focused, Spot::Open)));
        keys(&v, "s", cx);
        typed(&v, "Done", cx);
        keys(&v, "enter", cx);
        assert_eq!(sent(&fx)[5], PaneInput::Move { item: "lin_0".into(), to: "Done".into() });
        assert_eq!(cards_in(&v, "Done", cx), ["lin_0", "lin_5"]);
        assert_eq!(by_ident(&ctls(&v, cx), "card-field-state").value.as_deref(), Some("Done"));
        answer(&fx, cx);
        // Esc in a picker: back to the card, nothing sent
        hold(&fx);
        keys(&v, "p", cx);
        keys(&v, "escape", cx);
        assert_eq!(at(&v, cx), Some(Spot::Field(Pick::Priority)));
        assert_eq!(sent(&fx).len(), 6);
        // T: the title's box; Return sends what's typed
        keys(&v, "t", cx);
        assert_eq!(at(&v, cx), Some(Spot::Title));
        assert!(cx.update(|window, cx| v.read(cx).board_typing(window, cx)), "the title's box has the keys");
        typed(&v, " now", cx);
        keys(&v, "enter", cx);
        assert_eq!(sent(&fx)[6], edit("lin_0", "title", json!("Rewrite the Mac app on GPUI now")));
        assert_eq!(at(&v, cx), Some(Spot::Open));
        assert!(!cx.update(|window, cx| v.read(cx).board_typing(window, cx)), "the keys back on the card");
        answer(&fx, cx);
        assert_eq!(by_ident(&ctls(&v, cx), "board-card-lin_0").label, "VEL-29 Rewrite the Mac app on GPUI now, Done", "the board's card too");
    }

    #[gpui::test]
    fn a_comment_goes_from_its_box_shows_as_sending_and_stays_once_taken(cx: &mut TestAppContext) {
        let (v, fx, cx) = linear(cx);
        opened(&v, &fx, cx);
        keys(&v, "m", cx);
        assert_eq!(at(&v, cx), Some(Spot::Comment));
        typed(&v, "Looks right", cx);
        let all = ctls(&v, cx);
        assert_eq!(by_ident(&all, "card-comment").value.as_deref(), Some("Looks right"));
        assert!(!by_ident(&all, "card-send").disabled, "something to send");
        keys(&v, "enter", cx);
        assert_eq!(sent(&fx)[1], PaneInput::Comment { item: "lin_0".into(), body: "Looks right".into() }, "as Swift's comment");
        let all = ctls(&v, cx);
        assert!(has(&all, "You, sending…: Looks right"), "shown at once: {all:?}");
        assert_eq!(by_ident(&all, "card-comment").value.as_deref(), Some(""), "the box empties");
        answer(&fx, cx);
        let all = ctls(&v, cx);
        assert!(has(&all, "You: Looks right"), "taken, until the tool's comments have it: {all:?}");
        // nothing typed: Send can't, and Return (the box keeps the keys) sends nothing
        assert!(by_ident(&all, "card-send").disabled);
        assert_eq!(at(&v, cx), Some(Spot::Comment));
        keys(&v, "enter", cx);
        assert_eq!(sent(&fx).len(), 2);
        // Send through its node
        hold(&fx);
        typed(&v, "Shipped", cx);
        assert!(click_node(&v, "card-send", cx));
        assert_eq!(sent(&fx)[2], PaneInput::Comment { item: "lin_0".into(), body: "Shipped".into() });
    }

    /// VEL-103: a card's description box takes Return as a new line and ⌘Return saves it, as Swift's TextEditor and its
    /// Save on ⌘Return (PaneCard.swift:214, :227).
    #[gpui::test]
    fn the_description_takes_return_as_a_new_line_and_cmd_return_saves_it(cx: &mut TestAppContext) {
        let (v, fx, cx) = linear(cx);
        opened(&v, &fx, cx);
        keys(&v, "b", cx);
        assert_eq!(at(&v, cx), Some(Spot::Body));
        assert!(cx.update(|window, cx| v.read(cx).board_typing(window, cx)), "the description's box has the keys");
        let tile = v.read_with(cx, |v, _| v.tiles.focused);
        let text = |v: &Entity<PanesView>, cx: &mut VisualTestContext| {
            v.read_with(cx, |v, cx| v.board_box_of(tile, &Spot::Body).map(|e| e.read(cx).value().to_string())).expect("its box")
        };
        let before = text(&v, cx);
        typed(&v, "One", cx);
        keys(&v, "enter", cx);
        typed(&v, "Two, see https://example.com/plan", cx);
        assert_eq!(sent(&fx).len(), 1, "Return is a new line: nothing sent");
        assert!(cx.update(|window, cx| v.read(cx).board_typing(window, cx)), "the box keeps the keys");
        let now = text(&v, cx);
        assert_eq!(now, format!("{before}One\nTwo, see https://example.com/plan"));
        keys(&v, "cmd-enter", cx);
        assert_eq!(sent(&fx)[1], edit("lin_0", "body", json!(now)), "⌘Return saves it, as Swift's edit");
        assert_eq!(at(&v, cx), Some(Spot::EditBody), "the keys back on its Edit");
        assert!(!cx.update(|window, cx| v.read(cx).board_typing(window, cx)));
        // shown at once, as a post's words (its link drawn as one): its node says them
        assert_eq!(by_ident(&ctls(&v, cx), "card-description").label, now);
    }

    #[gpui::test]
    fn a_new_card_is_named_in_its_column_and_comes_on_the_board(cx: &mut TestAppContext) {
        let (v, fx, cx) = linear(cx);
        // N with the keys on a Todo card: a box in Todo
        keys(&v, "down right n", cx);
        assert_eq!(at(&v, cx), Some(Spot::NewTitle));
        let all = ctls(&v, cx);
        assert_eq!(by_ident(&all, "board-new-title").label, "New card in Todo");
        assert_eq!(by_ident(&all, "board-new-todo").label, "New card in Todo", "its column's + as Swift names it");
        typed(&v, "Ship it", cx);
        keys(&v, "enter", cx);
        let mut fields = Map::new();
        fields.insert("title".into(), json!("Ship it"));
        fields.insert("state".into(), json!("Todo"));
        assert_eq!(sent(&fx), [PaneInput::Create { fields }], "as Swift's create");
        assert_eq!(cards_in(&v, "Todo", cx), ["adding:1", "lin_2", "lin_3"], "at the top of its column at once");
        let all = ctls(&v, cx);
        assert!(has(&all, "Ship it, adding…"), "{all:?}");
        assert!(!all.iter().any(|c| c.ident == "board-new-title"), "the box goes");
        assert_eq!(at(&v, cx), Some(Spot::New("Todo".into())), "the keys on its column's +");
        answer(&fx, cx);
        assert_eq!(cards_in(&v, "Todo", cx), ["lin_2", "lin_3", "created-1"], "the node's card in its place");
        // Done's + through its node; Esc puts the box away
        hold(&fx);
        assert!(click_node(&v, "board-new-done", cx));
        assert!(ctls(&v, cx).iter().any(|c| c.ident == "board-new-title" && c.label == "New card in Done"));
        cx.update(|window, cx| {
            let e = v.read(cx).boards.by["pane_1"].new_title.clone().unwrap();
            window.focus(&e.read(cx).focus_handle(cx));
        });
        keys(&v, "escape", cx);
        assert!(!ctls(&v, cx).iter().any(|c| c.ident == "board-new-title"));
        assert_eq!(sent(&fx).len(), 1, "nothing made");
    }

    #[gpui::test]
    fn a_refused_move_goes_back_says_why_and_takes_back_what_waited(cx: &mut TestAppContext) {
        let (v, fx, cx) = linear(cx);
        let t = tile(&v, cx);
        fx.borrow_mut().pane_refuse = Some("Linear won't close a card with no estimate.".into());
        // VEL-31 onto VEL-28 in Done: the move out, its rank waiting
        assert!(v.update(cx, |v, cx| v.board_drop(t, "lin_2", "Done", Some("lin_5"), cx)));
        assert_eq!(cards_in(&v, "Done", cx), ["lin_2", "lin_5"]);
        answer(&fx, cx);
        assert_eq!(cards_in(&v, "Done", cx), ["lin_5"], "back where it was");
        assert_eq!(cards_in(&v, "Todo", cx), ["lin_2", "lin_3"]);
        assert_eq!(sent(&fx).len(), 1, "the rank never went");
        let all = ctls(&v, cx);
        let why = by_ident(&all, "pane-board-refused");
        assert_eq!((why.role, why.label.as_str()), (Role::Status, "⚠ Linear won't close a card with no estimate."), "the tool's reason");
        // the next gesture: the reason goes
        fx.borrow_mut().pane_refuse = None;
        hold(&fx);
        assert!(v.update(cx, |v, cx| v.board_drop(t, "lin_3", "Backlog", None, cx)));
        assert!(!ctls(&v, cx).iter().any(|c| c.ident == "pane-board-refused"));
    }

    #[gpui::test]
    fn with_its_machine_away_a_board_is_there_to_read_and_takes_nothing(cx: &mut TestAppContext) {
        let (v, fx, cx) = linear(cx);
        let t = tile(&v, cx);
        v.update(cx, |v, cx| {
            let mut p = v.available[0].clone();
            p.state = next_board::pb::pane::State::STATE_AWAY.into();
            v.tiles.set_content(t, Content::Extension(p));
            cx.notify();
        });
        let all = ctls(&v, cx);
        assert!(!all.iter().any(|c| c.ident.starts_with("board-new-")), "no +: {all:?}");
        assert!(!v.update(cx, |v, cx| v.board_drop(t, "lin_2", "In Progress", None, cx)), "no drop");
        keys(&v, "down right shift-right n", cx);
        assert_eq!(cards_in(&v, "Todo", cx), ["lin_2", "lin_3"], "no move");
        // a card still opens, to read: nothing asked, its fields greyed, no boxes
        keys(&v, "enter", cx);
        let all = ctls(&v, cx);
        assert_eq!(by_ident(&all, "card-title").role, Role::Heading, "its title as words");
        assert!(by_ident(&all, "card-field-state").disabled && !by_ident(&all, "card-field-state").clicks, "greyed: {all:?}");
        assert!(!all.iter().any(|c| c.role == Role::TextInput), "nothing to type in");
        assert_eq!(by_ident(&all, "card-asking").label, "Linear didn't send this card's description.");
        keys(&v, "p t m", cx);
        assert!(fx.borrow().pane_inputs.is_empty(), "nothing goes to a machine that's away");
    }

    #[test]
    fn a_column_holds_every_state_of_its_category_and_a_move_shows_the_cards_own_state() {
        let raw = json!({"states": [{"name": "Todo", "category": "todo"}, {"name": "In QA", "category": "review"},
                                    {"name": "Code review", "category": "review"}],
            "items": [{"id": "a", "ref": "ALA-1", "title": "One", "state": "Todo", "category": "todo"},
                      {"id": "b", "ref": "ALA-2", "title": "Two", "state": "In QA", "category": "review"}]});
        let b = content::board_view(&raw);
        let names = |cols: &[Column]| cols.iter().map(|c| (c.name.clone(), c.cards.iter().map(|x| x.id.clone()).collect::<Vec<_>>())).collect::<Vec<_>>();
        let mut st = BoardState::default();
        // moved to the second of In review's states: in that column, saying its own state
        st.queue.push_back(PaneInput::Move { item: "a".into(), to: "Code review".into() });
        let mut fields = Map::new();
        fields.insert("title".into(), json!("Three"));
        fields.insert("state".into(), json!("In QA"));
        st.queue.push_back(PaneInput::Create { fields });
        let cols = lay(&b, &st, &order_of(&raw));
        assert_eq!(names(&cols), [("Todo".to_string(), vec![]), ("In review".to_string(), vec!["adding:1".to_string(), "a".into(), "b".into()])]);
        let a = &cols[1].cards[1];
        assert_eq!((a.state.as_str(), a.category.as_str(), a.own_state()), ("Code review", "review", Some("Code review")));
        assert_eq!(card_words(a, a.own_state().unwrap_or(&cols[1].name)), "ALA-1 One, Code review");
        // a move to a state the board doesn't list stays where it was
        let mut st = BoardState::default();
        st.queue.push_back(PaneInput::Move { item: "a".into(), to: "Shipped".into() });
        assert_eq!(names(&lay(&b, &st, &order_of(&raw)))[0].1, ["a"]);
    }

    #[test]
    fn a_pickers_rows_are_swifts_with_a_date_or_number_typed_first() {
        let raw = json!({"states": [{"name": "Todo", "category": "todo"}, {"name": "In QA", "category": "review"}],
            "groups": {"people": [{"handle": "james", "name": "James Briggs"}], "labels": [{"name": "bug"}, {"name": "ios"}],
                       "sprints": [{"id": 41, "name": "Sprint 41"}]}});
        let none = BTreeSet::new();
        let titles = |p: Pick, find: &str, chosen: &BTreeSet<String>| pick_rows(p, &raw, find, chosen).into_iter().map(|r| r.title).collect::<Vec<_>>();
        assert_eq!(titles(Pick::State, "", &none), ["Todo", "In QA"]);
        assert_eq!(pick_rows(Pick::State, &raw, "", &none)[1].detail.as_deref(), Some("In review"), "its column, as core's");
        assert_eq!(titles(Pick::Owner, "", &none), ["James Briggs", "No one"]);
        assert_eq!(titles(Pick::Owner, "jam", &none), ["James Briggs"], "found by name or handle");
        assert_eq!(titles(Pick::Sprint, "", &none), ["Sprint 41", "None"]);
        assert_eq!(pick_rows(Pick::Sprint, &raw, "", &none)[0].id, "41", "a number id as words");
        let ticked: BTreeSet<String> = ["ios".to_string()].into();
        let labels = pick_rows(Pick::Labels, &raw, "", &ticked);
        assert_eq!(labels.iter().map(|r| (r.title.as_str(), r.ticked)).collect::<Vec<_>>(), [("bug", Some(false)), ("ios", Some(true)), ("Done", None)]);
        assert_eq!(titles(Pick::Labels, "zzz", &none), ["Done"], "Done stays");
        // (a day years off: one near today is also one of the offered days, as 2026-12-01 was two weeks from 17 Nov)
        assert_eq!(titles(Pick::Date, "2031-02-03", &none), ["Due 2031-02-03"]);
        assert_eq!(titles(Pick::Date, "", &none).len(), 5, "today, tomorrow, a week, two weeks, none");
        assert!(is_day(&pick_rows(Pick::Date, &raw, "", &none)[0].id), "today as a day");
        assert_eq!(titles(Pick::Estimate, "2.5", &none), ["Estimate 2.5"]);
        assert_eq!(titles(Pick::Estimate, "", &none), ["1", "2", "3", "5", "8", "None"]);
    }

    #[test]
    fn a_tool_priority_and_estimate_read_as_swifts_do() {
        assert_eq!(tool_name(Some("linear")), "Linear");
        assert_eq!(tool_name(Some("LINEAR")), "Linear");
        assert_eq!(tool_name(Some("github")), "GitHub");
        assert_eq!(tool_name(None), "its tool");
        assert_eq!(priority_title(Some("urgent")), "Urgent");
        assert_eq!(priority_title(Some("medium")), "Medium");
        assert_eq!(priority_title(None), "No priority");
        assert_eq!(estimate_text(3.0), "3");
        assert_eq!(estimate_text(2.5), "2.5");
        assert_eq!(estimate_text(1e19), "10000000000000000000", "no trap on a huge one");
    }
}
