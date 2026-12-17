//! What an extension's pane describes, as plain data for the tile to draw: a board's columns and cards, a blocks
//! pane's lines. Read from the `Pane` the API gives (its `snapshot`), never from the network (docs/dev/panes.md).

use next_board::Pane;
use next_board::pb::{self, Pane as PbPane, PaneFormat};
use next_board::types::pointman::v1::__buffa::oneof::block::Family;
use serde_json::Value;

#[derive(Clone, Debug, PartialEq)]
pub struct Card {
    pub id: String,
    pub reference: String,
    pub title: String,
    pub owner: Option<String>,
    pub priority: Option<String>,
    /// one of the six columns' categories (`COLUMNS`)
    pub category: String,
    /// the tool's own state ("In QA"), which a card shows when its column's title doesn't say it
    pub state: String,
}

impl Card {
    /// What a card says of its state (Swift's `state(of:)`): the tool's own, when its column's title doesn't say it
    /// already ("In QA" in In review; nothing for "In Progress" in In progress).
    pub fn own_state(&self) -> Option<&str> {
        let column = column_title(&self.category).unwrap_or_default();
        (!self.state.is_empty() && !self.state.eq_ignore_ascii_case(column)).then_some(self.state.as_str())
    }
}

/// A column of a board: one of the six categories every tool's states map onto (Swift's ProjectColumn), its cards,
/// and the state a card dropped or made in it goes to.
#[derive(Clone, Debug, PartialEq)]
pub struct Column {
    /// its title: "In progress"
    pub name: String,
    /// its category: "active"
    pub category: String,
    /// the first of the tool's states in its category: where a card moved or made here goes; None when the tool has
    /// none there (a column shown only for the cards in it)
    pub to: Option<String>,
    pub cards: Vec<Card>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct BoardView {
    pub project: String,
    pub columns: Vec<Column>,
    /// the tool's states, in its order: (name, category)
    pub states: Vec<(String, String)>,
}

impl BoardView {
    /// a state's category, as the tool lists it
    pub fn category_of(&self, state: &str) -> Option<&str> {
        self.states.iter().find(|(n, _)| n == state).map(|(_, c)| c.as_str())
    }
}

/// The six columns a board shows, in order (Swift's ProjectColumn): each category of projects.md's seven but
/// dropped, with its title.
pub const COLUMNS: [(&str, &str); 6] =
    [("triage", "Triage"), ("backlog", "Backlog"), ("todo", "Todo"), ("active", "In progress"), ("review", "In review"), ("done", "Done")];

/// a category's column title: "In progress" for active; None for dropped or one the board doesn't know
pub fn column_title(category: &str) -> Option<&'static str> {
    COLUMNS.iter().find(|(c, _)| *c == category).map(|(_, t)| *t)
}

fn text(v: &Value, key: &str) -> Option<String> {
    v.get(key).and_then(|x| x.as_str()).filter(|s| !s.is_empty()).map(str::to_string)
}

/// A board pane's content (docs/dev/panes.md, "Boards"), as Swift's PaneBoard lays it: a column per category, not
/// per state, so a Linear team's board looks like the MB board. A card goes in its `category`'s column (else its
/// state's); a task-level card only, in the node's order; dropped or unknown, it doesn't show. The columns that show:
/// each a state maps onto, and any with cards (all of them while the tool lists no states); Triage only while
/// something's in it.
pub fn board_view(board: &Value) -> BoardView {
    let states: Vec<(String, String)> = board
        .get("states")
        .and_then(|s| s.as_array())
        .map(|a| a.iter().filter_map(|s| Some((text(s, "name")?, text(s, "category")?))).collect())
        .unwrap_or_default();
    let mut lanes: Vec<Vec<Card>> = vec![vec![]; COLUMNS.len()];
    let mut seen = std::collections::HashSet::new();
    for item in board.get("items").and_then(|i| i.as_array()).into_iter().flatten() {
        let Some(id) = text(item, "id") else { continue };
        if text(item, "level").is_some_and(|l| l != "task") || !seen.insert(id.clone()) {
            continue;
        }
        let state = text(item, "state");
        let category = text(item, "category")
            .or_else(|| state.as_ref().and_then(|s| states.iter().find(|(n, _)| n == s).map(|(_, c)| c.clone())))
            .unwrap_or_default();
        let Some(lane) = COLUMNS.iter().position(|(c, _)| *c == category) else { continue };
        lanes[lane].push(Card {
            id,
            reference: text(item, "ref").unwrap_or_default(),
            title: text(item, "title").unwrap_or_default(),
            owner: text(item, "owner"),
            priority: text(item, "priority"),
            state: state.unwrap_or_else(|| COLUMNS[lane].1.to_string()),
            category,
        });
    }
    let columns = COLUMNS
        .iter()
        .zip(lanes)
        .filter_map(|((category, title), cards)| {
            let to = states.iter().find(|(_, c)| c == category).map(|(n, _)| n.clone());
            let shows = if *category == "triage" { !cards.is_empty() } else { states.is_empty() || to.is_some() || !cards.is_empty() };
            shows.then(|| Column { name: title.to_string(), category: category.to_string(), to, cards })
        })
        .collect();
    let project = board
        .get("project")
        .and_then(|p| text(p, "title").or_else(|| text(p, "key")))
        .unwrap_or_default();
    BoardView { project, columns, states }
}

/// The kinds a pane's block comes in: the Swift app's `PaneBlock.Kind`, each carried by a family of blocks.proto
/// (a stat, a meter and a ring are all a stat chart; a timeline is a list's style; an image is files).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Stack,
    Tabs,
    Text,
    Heading,
    Stat,
    Meter,
    Table,
    List,
    Ring,
    Checklist,
    Chart,
    Code,
    Diff,
    Image,
    Timeline,
    Actions,
    Form,
    Credential,
    Empty,
}

impl Kind {
    pub const ALL: [Kind; 19] = [
        Kind::Stack,
        Kind::Tabs,
        Kind::Text,
        Kind::Heading,
        Kind::Stat,
        Kind::Meter,
        Kind::Table,
        Kind::List,
        Kind::Ring,
        Kind::Checklist,
        Kind::Chart,
        Kind::Code,
        Kind::Diff,
        Kind::Image,
        Kind::Timeline,
        Kind::Actions,
        Kind::Form,
        Kind::Credential,
        Kind::Empty,
    ];

    /// "meter": as the Swift app and docs/dev/panes.md name it
    pub fn name(self) -> &'static str {
        match self {
            Kind::Stack => "stack",
            Kind::Tabs => "tabs",
            Kind::Text => "text",
            Kind::Heading => "heading",
            Kind::Stat => "stat",
            Kind::Meter => "meter",
            Kind::Table => "table",
            Kind::List => "list",
            Kind::Ring => "ring",
            Kind::Checklist => "checklist",
            Kind::Chart => "chart",
            Kind::Code => "code",
            Kind::Diff => "diff",
            Kind::Image => "image",
            Kind::Timeline => "timeline",
            Kind::Actions => "actions",
            Kind::Form => "form",
            Kind::Credential => "credential",
            Kind::Empty => "empty",
        }
    }
}

/// One tab of a tabs block: its id, its title and its blocks.
#[derive(Clone, Debug, PartialEq)]
pub struct Tab {
    pub id: String,
    pub title: String,
    pub lines: Vec<Line>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Line {
    /// a title: level 1 to 3, and the quieter line under it
    Heading(u8, String, Option<String>),
    Text(String),
    /// a stat, meter, ring, table or chart, and its block's name (a table's tapped row says it's from it)
    Chart(Kind, pb::Chart, String),
    /// a list's rows, cards or lines, or a timeline, and its block's name (what's done to its rows says it's from it)
    List(Kind, pb::List, String),
    /// a file's lines, or a diff
    Code(Kind, pb::Code),
    /// an image, or a strip of files
    Files(pb::Files),
    /// blocks one under another, or side by side
    Stack { horizontal: bool, gap: Option<f64>, children: Vec<Line> },
    /// one tab's blocks at a time: the one picked here, else `selected`'s, else the first's; `name` is its block's, which
    /// a pick (`select`) says it's from
    Tabs { tabs: Vec<Tab>, selected: Option<String>, name: String },
    /// a checklist, buttons, a form or a credential, and its block's name (`name`, the id its inputs say they're
    /// from): what a person does here goes back to the extension (inputs.rs)
    Input(Kind, pb::Input, String),
    /// nothing to show, and why
    Empty { title: String, note: Option<String> },
    /// VEL-103: a trace (a `waterfall` view, EXT-54) and its block's name: next-trace's trace view draws it, and a span
    /// card opened in it asks the extension for the span's input and output (`open {block, span}`). A compact one is
    /// one line and its agents' bars (the Live pane's, EXT-55)
    Waterfall(Box<pb::WaterfallView>, String),
    /// VEL-103: the trace navigator's list (a `traces` view, EXT-70) and its block's name: next-trace's navigator draws
    /// it, and asks for more at its end (`more {block, before}`)
    Traces(Box<pb::TracesView>, String),
    /// a block this pane view doesn't draw, by its family (a pane's own view: a review)
    Other(&'static str),
}

impl Line {
    /// which of the 19 kinds it is; None for a block this view doesn't draw
    pub fn kind(&self) -> Option<Kind> {
        Some(match self {
            Line::Heading(..) => Kind::Heading,
            Line::Text(_) => Kind::Text,
            Line::Chart(k, ..) | Line::List(k, ..) | Line::Code(k, _) | Line::Input(k, ..) => *k,
            Line::Files(_) => Kind::Image,
            Line::Stack { .. } => Kind::Stack,
            Line::Tabs { .. } => Kind::Tabs,
            Line::Empty { .. } => Kind::Empty,
            // a pane's own views, not one of the 19
            Line::Waterfall(..) | Line::Traces(..) | Line::Other(_) => return None,
        })
    }
}

/// What a screen reader says for a line: its role's name and its words (a chart's `description`, else its title and
/// points; a list's titles; an input's buttons, rows or fields, each also a node of its own: inputs.rs).
pub fn words(l: &Line) -> (&'static str, String) {
    use pb::__buffa::oneof::{code, input};
    let join = |v: Vec<String>| v.into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(". ");
    match l {
        Line::Heading(_, t, sub) => ("heading", join(vec![t.clone(), sub.clone().unwrap_or_default()])),
        Line::Text(t) => ("text", t.clone()),
        Line::Chart(k, c, _) => {
            let points = c.description.clone().unwrap_or_else(|| match k {
                Kind::Stat | Kind::Meter | Kind::Ring => {
                    let (v, max) = crate::blocks::stat_value(c);
                    let v = v.map(|v| next_posts::fmt::number(v, None)).unwrap_or_else(|| "–".into());
                    match (crate::blocks::ring_detail(c).filter(|_| *k == Kind::Ring), max > 0.0) {
                        (Some(line), _) => format!("{v}, {line}"),
                        (None, true) => format!("{v} of {}", next_posts::fmt::number(max, None)),
                        (None, false) => v,
                    }
                }
                _ => next_trace::chart::summary(c, 12),
            });
            (k.name(), join(vec![c.title.clone(), points]))
        }
        Line::List(k, l, _) => (k.name(), join(l.items.iter().map(|i| i.title.clone()).collect())),
        Line::Code(_, c) => match &c.kind {
            Some(code::Kind::Source(s)) => {
                let n = s.text.lines().count();
                ("code", join(vec![s.path.clone().or(s.language.clone()).unwrap_or_default(), format!("{n} line{}", if n == 1 { "" } else { "s" })]))
            }
            Some(code::Kind::Diff(d)) => ("diff", join(d.files.iter().map(|f| format!("{} {}", f.path, f.status)).collect())),
            None => ("code", String::new()),
        },
        Line::Files(f) => ("image", join(f.files.iter().map(|x| x.alt.clone().unwrap_or_else(|| "a file".into())).collect())),
        Line::Stack { children, .. } => ("stack", join(children.iter().map(|c| words(c).1).collect())),
        Line::Tabs { tabs, .. } => ("tabs", format!("Tabs: {}", tabs.iter().map(|t| t.title.as_str()).collect::<Vec<_>>().join(", "))),
        Line::Input(k, i, _) => {
            let what = match &i.kind {
                Some(input::Kind::Actions(a)) => a.buttons.iter().map(|b| b.title.clone()).collect::<Vec<_>>().join(", "),
                Some(input::Kind::Checklist(c)) => c.items.iter().map(|i| format!("{}{}", i.text, if i.done { ", done" } else { "" })).collect::<Vec<_>>().join("; "),
                Some(input::Kind::Form(f)) => f.fields.iter().map(|f| if f.label.is_empty() { f.id.clone() } else { f.label.clone() }).collect::<Vec<_>>().join(", "),
                Some(input::Kind::Credential(c)) => join(vec![c.title.clone(), format!("{} credential", c.form)]),
                None => String::new(),
            };
            (k.name(), what)
        }
        Line::Empty { title, note } => ("empty", join(vec![title.clone(), note.clone().unwrap_or_default()])),
        Line::Waterfall(w, _) => {
            let state = if w.state == pb::waterfall_view::State::STATE_LIVE { "live" } else { "done" };
            let n = w.spans.len();
            ("trace", join(vec![w.title.clone(), state.into(), format!("{n} span{}", if n == 1 { "" } else { "s" })]))
        }
        Line::Traces(t, _) => {
            let n = t.items.len();
            ("traces", format!("Traces: {n} listed{}", if t.more { ", more older" } else { "" }))
        }
        Line::Other(kind) => ("other", format!("{kind} block: not drawn here yet")),
    }
}

/// A stat chart is a stat, a meter (against `options.max`) or a ring (`options.ring` as well); a table is the
/// fallback every renderer draws; the rest are charts.
pub fn chart_kind(c: &pb::Chart) -> Kind {
    use pb::chart::Type;
    match c.r#type.as_known() {
        // a ring is filled against `max`, or by its own `fill` with max left out (Today's Needs you and Asked)
        Some(Type::TYPE_STAT) => match c.options.as_option() {
            Some(o) if o.ring && (o.max.is_some_and(|m| m > 0.0) || o.fill.is_some()) => Kind::Ring,
            Some(o) if o.max.is_some_and(|m| m > 0.0) => Kind::Meter,
            _ => Kind::Stat,
        },
        Some(Type::TYPE_TABLE) | Some(Type::TYPE_UNSPECIFIED) | None => Kind::Table,
        _ => Kind::Chart,
    }
}

/// A blocks pane's lines: every family a pane can hold (docs/dev/panes.md), a custom block by its fallback blocks.
pub fn blocks_view(blocks: &[next_board::types::pointman::v1::Block]) -> Vec<Line> {
    use pb::__buffa::oneof::{code, input, layout, view};
    blocks
        .iter()
        .map(|b| match &b.family {
            Some(Family::Text(t)) => match t.heading.as_option() {
                Some(h) => Line::Heading(h.level.clamp(1, 3) as u8, t.markdown.clone(), h.subtitle.clone().filter(|s| !s.is_empty())),
                None => Line::Text(t.markdown.clone()),
            },
            Some(Family::Chart(c)) => Line::Chart(chart_kind(c), (**c).clone(), b.name.clone().unwrap_or_default()),
            Some(Family::List(l)) => {
                let timeline = l.style.as_known() == Some(pb::list::Style::STYLE_TIMELINE);
                Line::List(if timeline { Kind::Timeline } else { Kind::List }, (**l).clone(), b.name.clone().unwrap_or_default())
            }
            Some(Family::Files(f)) => Line::Files((**f).clone()),
            Some(Family::Code(c)) => Line::Code(if matches!(c.kind, Some(code::Kind::Diff(_))) { Kind::Diff } else { Kind::Code }, (**c).clone()),
            Some(Family::Layout(l)) => match &l.kind {
                Some(layout::Kind::Stack(s)) => Line::Stack { horizontal: s.horizontal, gap: s.gap, children: blocks_view(&s.children) },
                Some(layout::Kind::Tabs(t)) => Line::Tabs {
                    tabs: t.tabs.iter().map(|x| Tab { id: x.id.clone(), title: x.title.clone(), lines: blocks_view(&x.children) }).collect(),
                    selected: t.selected.clone(),
                    name: b.name.clone().unwrap_or_default(),
                },
                None => Line::Other("layout"),
            },
            Some(Family::Input(i)) => match &i.kind {
                Some(input::Kind::Checklist(_)) => Line::Input(Kind::Checklist, (**i).clone(), b.name.clone().unwrap_or_default()),
                Some(input::Kind::Actions(_)) => Line::Input(Kind::Actions, (**i).clone(), b.name.clone().unwrap_or_default()),
                Some(input::Kind::Form(_)) => Line::Input(Kind::Form, (**i).clone(), b.name.clone().unwrap_or_default()),
                Some(input::Kind::Credential(_)) => Line::Input(Kind::Credential, (**i).clone(), b.name.clone().unwrap_or_default()),
                None => Line::Other("input"),
            },
            Some(Family::Empty(e)) => Line::Empty { title: e.title.clone(), note: e.note.clone().filter(|n| !n.is_empty()) },
            Some(Family::Custom(c)) if !c.fallback.is_empty() => Line::Stack { horizontal: false, gap: None, children: blocks_view(&c.fallback) },
            Some(Family::Custom(_)) => Line::Other("custom"),
            Some(Family::View(v)) => match &v.kind {
                Some(view::Kind::Waterfall(w)) => Line::Waterfall(w.clone(), b.name.clone().unwrap_or_default()),
                Some(view::Kind::Traces(t)) => Line::Traces(t.clone(), b.name.clone().unwrap_or_default()),
                _ => Line::Other("view"),
            },
            _ => Line::Other("block"),
        })
        .collect()
}

/// What a tile draws for a pane.
#[derive(Clone, Debug, PartialEq)]
pub enum Body {
    Board(BoardView),
    Blocks(Vec<Line>),
    /// a page: a native view's, in a slot (slot.rs)
    Native(PaneFormat),
    /// a video: its pictures, drawn by GPUI (video.rs)
    Video,
    /// a call or a terminal: a later wave's
    Later(&'static str),
    /// the node hasn't said what it draws, and there is no snapshot
    Nothing,
}

/// What a pane draws: its own format, else its snapshot's.
fn format_of(p: &PbPane) -> PaneFormat {
    if p.format == PaneFormat::PANE_FORMAT_UNSPECIFIED {
        p.snapshot.as_option().map(|s| s.format.as_known()).unwrap_or(None).unwrap_or(PaneFormat::PANE_FORMAT_UNSPECIFIED)
    } else {
        p.format.as_known().unwrap_or(PaneFormat::PANE_FORMAT_UNSPECIFIED)
    }
}

/// Whether it's a video pane (`Body::Video`), without making its body.
pub fn is_video(p: &PbPane) -> bool {
    format_of(p) == PaneFormat::PANE_FORMAT_VIDEO
}

pub fn body(p: &PbPane) -> Body {
    let snap = p.snapshot.as_option();
    let fmt = format_of(p);
    match fmt {
        PaneFormat::PANE_FORMAT_BOARD => match snap.and_then(|s| s.board.as_option()).and_then(|b| serde_json::to_value(b).ok()) {
            Some(v) => Body::Board(board_view(&v)),
            None => Body::Nothing,
        },
        PaneFormat::PANE_FORMAT_BLOCKS => match snap {
            Some(s) => Body::Blocks(blocks_view(&s.blocks)),
            None => Body::Nothing,
        },
        PaneFormat::PANE_FORMAT_PAGE => Body::Native(fmt),
        PaneFormat::PANE_FORMAT_VIDEO => Body::Video,
        PaneFormat::PANE_FORMAT_CALL => Body::Later("call"),
        _ => Body::Nothing,
    }
}

pub fn title(p: &Pane) -> String {
    p.title.clone().filter(|t| !t.is_empty()).unwrap_or_else(|| {
        let ext = p.extension.as_option().map(|e| e.id.clone()).unwrap_or_default();
        format!("{ext} {}", p.open).trim().to_string()
    })
}

/// the pane's node has gone: what it last showed, greyed
pub fn is_away(p: &Pane) -> bool {
    p.state == next_board::pb::pane::State::STATE_AWAY
}

pub fn is_closed(p: &Pane) -> bool {
    p.state == next_board::pb::pane::State::STATE_CLOSED
}

/// Away or closed: drawn as it was, greyed, taking no input.
pub fn is_still(p: &Pane) -> bool {
    is_away(p) || is_closed(p)
}

/// Why a closed pane closed, in the Swift app's words (PaneSession.reason, the same as an input's refusal says).
pub fn closed_words(p: &Pane) -> Option<String> {
    is_closed(p).then(|| next_board::pane_closed(p.close_reason.as_deref()))
}

/// What a pane with nothing to draw says: why it closed (its node refused it, say), else that it waits (EXT-224).
pub fn nothing_words(p: &Pane) -> String {
    closed_words(p).unwrap_or_else(|| "Waiting for its extension…".into())
}

pub fn is_opening(p: &Pane) -> bool {
    p.state == next_board::pb::pane::State::STATE_OPENING
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pane_with_nothing_to_draw_waits_until_it_closes_then_says_why() {
        let mut p = Pane::default();
        assert_eq!(nothing_words(&p), "Waiting for its extension…");
        p.state = next_board::pb::pane::State::STATE_CLOSED.into();
        p.close_reason = Some("\"view\" isn't one of draw's panes".into());
        assert_eq!(nothing_words(&p), "\"view\" isn't one of draw's panes.", "the node's refusal, as a sentence");
    }

    #[test]
    fn a_board_is_a_column_per_category_with_the_items_in_them() {
        let v = serde_json::json!({
            "project": {"key": "VEL", "title": "Velocity"},
            "states": [{"name": "Todo", "category": "todo"}, {"name": "In QA", "category": "review"},
                       {"name": "Code review", "category": "review"}, {"name": "Done", "category": "done"}],
            "items": [
                {"id": "a", "ref": "VEL-1", "title": "One", "state": "Todo", "category": "todo", "owner": "james"},
                {"id": "b", "ref": "VEL-2", "title": "Two", "state": "Todo"},
                {"id": "c", "ref": "VEL-3", "title": "Three", "state": "Code review", "category": "review"},
                {"id": "d", "ref": "VEL-4", "title": "Four", "state": "Started", "category": "active"},
                {"id": "e", "ref": "VEL-5", "title": "Five", "state": "Triage", "category": "triage"},
                {"id": "f", "ref": "VEL-6", "title": "Gone", "state": "Canceled", "category": "dropped"},
                {"id": "g", "ref": "VEL-7", "title": "A sub-issue", "level": "subtask", "state": "Todo", "category": "todo"},
                {"id": "a", "ref": "VEL-1", "title": "One again", "state": "Done", "category": "done"}]});
        let b = board_view(&v);
        assert_eq!(b.project, "Velocity");
        let names: Vec<_> = b.columns.iter().map(|c| (c.name.as_str(), c.cards.len())).collect();
        assert_eq!(
            names,
            [("Triage", 1), ("Todo", 2), ("In progress", 1), ("In review", 1), ("Done", 0)],
            "Triage for its card, In progress for its card though no state maps there, no Backlog; dropped, sub-issues \
             and a repeated id don't show"
        );
        assert_eq!(b.columns[1].cards[0].owner.as_deref(), Some("james"));
        assert_eq!(b.columns[1].cards[1].category, "todo", "no category of its own: its state's");
        // where a card moved or made in a column goes: the first of the tool's states in its category
        let to: Vec<_> = b.columns.iter().map(|c| c.to.as_deref()).collect();
        assert_eq!(to, [None, Some("Todo"), None, Some("In QA"), Some("Done")]);
        assert_eq!(b.category_of("Code review"), Some("review"));
        // a card says its own state only when its column's title doesn't
        assert_eq!(b.columns[3].cards[0].own_state(), Some("Code review"));
        assert_eq!(b.columns[1].cards[0].own_state(), None);
        // a tool that lists no states: every column but Triage
        let bare = board_view(&serde_json::json!({"items": []}));
        assert_eq!(bare.columns.iter().map(|c| c.category.as_str()).collect::<Vec<_>>(), ["backlog", "todo", "active", "review", "done"]);
    }

    #[test]
    fn linear_in_the_fixture_is_a_board_of_four_columns() {
        let panes = next_board::fixture().borrow().panes();
        let Body::Board(b) = body(&panes[0]) else { panic!("a board") };
        let names: Vec<_> = b.columns.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["Backlog", "Todo", "In progress", "Done"], "the six's titles, not Linear's own");
        assert_eq!(b.columns[2].to.as_deref(), Some("In Progress"), "a move there goes to Linear's state");
        assert_eq!(b.columns[2].cards.len(), 2);
        assert_eq!(b.columns[2].cards[0].own_state(), None, "In Progress is In progress");
    }

    #[test]
    fn each_format_has_its_body() {
        let panes = next_board::fixture().borrow().panes();
        assert!(matches!(body(&panes[1]), Body::Blocks(l) if l[0] == Line::Heading(1, "Pull requests".into(), None) && l.len() == 4));
        assert_eq!(body(&panes[2]), Body::Native(PaneFormat::PANE_FORMAT_PAGE));
        assert_eq!(body(&panes[3]), Body::Video, "a video's pictures are GPUI's to draw, not a native view's");
        assert!(is_away(&panes[4]) && matches!(body(&panes[4]), Body::Blocks(_)), "away, drawn from its snapshot");
        assert_eq!(title(&panes[0]), "Linear");
    }

    /// the fixture's last pane: one of every kind
    fn release() -> Vec<Line> {
        let panes = next_board::fixture().borrow().panes();
        let Body::Blocks(lines) = body(panes.last().unwrap()) else { panic!("a blocks pane") };
        lines
    }

    fn kinds(lines: &[Line], out: &mut Vec<Kind>) {
        for l in lines {
            out.extend(l.kind());
            match l {
                Line::Stack { children, .. } => kinds(children, out),
                Line::Tabs { tabs, .. } => tabs.iter().for_each(|t| kinds(&t.lines, out)),
                _ => {}
            }
        }
    }

    fn block(json: serde_json::Value) -> next_board::types::pointman::v1::Block {
        serde_json::from_value(json).unwrap()
    }

    #[test]
    fn every_kind_is_drawn_and_none_falls_back() {
        let lines = release();
        let mut seen = vec![];
        kinds(&lines, &mut seen);
        for k in Kind::ALL {
            assert!(seen.contains(&k), "{} is in the fixture's pane and drawn", k.name());
        }
        assert!(!lines.iter().any(|l| matches!(l, Line::Other(_))), "nothing falls back");
    }

    #[test]
    fn text_is_a_heading_with_its_subtitle_or_words() {
        let lines = release();
        assert_eq!(lines[0], Line::Heading(1, "Release 18".into(), Some("3 of 4 checks passed".into())));
        assert_eq!(lines[1], Line::Text("Builds from main at 7cc2d983.".into()));
    }

    #[test]
    fn a_stat_chart_is_a_stat_a_meter_or_a_ring_and_the_rest_tables_and_charts() {
        let lines = release();
        let Line::Stack { children, .. } = &lines[2] else { panic!("the numbers' stack") };
        let ks: Vec<_> = children.iter().filter_map(Line::kind).collect();
        assert_eq!(ks, [Kind::Stat, Kind::Meter, Kind::Ring]);
        let Line::Chart(_, ring, _) = &children[2] else { panic!() };
        assert_eq!(crate::blocks::stat_value(ring), (Some(3.0), 4.0), "3 of 4");
        assert!(matches!(&lines[3], Line::Chart(Kind::Table, c, name) if c.title == "Checks" && name == "table"));
        assert!(matches!(&lines[4], Line::Chart(Kind::Chart, c, _) if c.title == "Runs"));
        let no_type = block(serde_json::json!({"chart": {"data": {"columns": ["a"], "rows": [["x"]]}}}));
        assert!(matches!(blocks_view(&[no_type])[0], Line::Chart(Kind::Table, ..)), "no type: a table, the fallback");
        let max_zero = block(serde_json::json!({"chart": {"type": "TYPE_STAT", "options": {"max": 0.0, "ring": true}}}));
        assert!(matches!(blocks_view(&[max_zero])[0], Line::Chart(Kind::Stat, ..)), "a ring needs a max");
    }

    /// Today's rings as core makes them (tests/test_typed_today.py): Needs you filled by its own `fill` with max left
    /// out, Agents against max, each with its line in `data`'s detail column.
    #[test]
    fn todays_rings_fill_by_their_own_fill_and_say_their_line() {
        let ring = |options: serde_json::Value, row: serde_json::Value| {
            block(serde_json::json!({"chart": {"type": "TYPE_STAT", "title": "Needs you", "data": {"columns": ["value", "detail"], "rows": [row]},
                "encoding": {"y": {"field": "value", "type": "FIELD_TYPE_QUANTITATIVE"}, "label": {"field": "detail", "type": "FIELD_TYPE_NOMINAL"}},
                "options": options, "tone": "TONE_BAD"}}))
        };
        let lines = blocks_view(&[ring(serde_json::json!({"ring": true, "fill": 1.0 / 3.0}), serde_json::json!([1, "1 decision"])),
            ring(serde_json::json!({"ring": true, "max": 3}), serde_json::json!([2, "2 busy"]))]);
        let (Line::Chart(Kind::Ring, need, _), Line::Chart(Kind::Ring, agents, _)) = (&lines[0], &lines[1]) else { panic!("{lines:?}") };
        assert!((crate::blocks::ring_fill(need) - 1.0 / 3.0).abs() < 1e-6, "its own fill");
        assert!((crate::blocks::ring_fill(agents) - 2.0 / 3.0).abs() < 1e-6, "2 of 3");
        assert_eq!(crate::blocks::ring_detail(need).as_deref(), Some("1 decision"));
        assert_eq!(words(&lines[0]), ("ring", "Needs you. 1, 1 decision".into()));
        assert_eq!(words(&lines[1]).1, "Needs you. 2, 2 busy", "its line, not 'of 3'");
    }

    #[test]
    fn a_list_is_rows_or_a_timeline() {
        let lines = release();
        assert!(matches!(&lines[5], Line::List(Kind::List, l, name) if l.items.len() == 2 && name == "prs"));
        assert!(matches!(&lines[6], Line::List(Kind::Timeline, l, _) if l.items[1].title == "Notarised"));
    }

    #[test]
    fn files_are_an_image() {
        let lines = release();
        let Line::Files(f) = &lines[10] else { panic!("files") };
        assert_eq!(f.files[0].file.as_option().map(|x| x.id.as_str()), Some("file_3711"));
        assert_eq!(lines[10].kind(), Some(Kind::Image));
    }

    #[test]
    fn code_is_a_source_or_a_diff() {
        let lines = release();
        assert!(matches!(&lines[8], Line::Code(Kind::Code, _)));
        assert!(matches!(&lines[9], Line::Code(Kind::Diff, _)));
    }

    #[test]
    fn a_layout_holds_lines_a_stack_and_tabs_and_a_custom_block_its_fallback() {
        let lines = release();
        assert!(matches!(&lines[2], Line::Stack { horizontal: true, children, .. } if children.len() == 3));
        let Line::Tabs { tabs, selected, name } = &lines[11] else { panic!("tabs") };
        assert_eq!(selected.as_deref(), Some("notes"));
        assert_eq!(name, "tabs", "its block's name, which a pick says it's from");
        assert_eq!(tabs[1].lines, [Line::Text("build 1842".into())]);
        let custom = block(serde_json::json!({"custom": {"type": "resolve.timeline", "fallback": [{"text": {"markdown": "3 cuts"}}]}}));
        assert_eq!(blocks_view(&[custom])[0], Line::Stack { horizontal: false, gap: None, children: vec![Line::Text("3 cuts".into())] });
        let bare = block(serde_json::json!({"custom": {"type": "resolve.timeline"}}));
        assert_eq!(blocks_view(&[bare])[0], Line::Other("custom"));
    }

    #[test]
    fn inputs_are_a_checklist_buttons_a_form_or_a_credential() {
        let lines = release();
        let ks: Vec<_> = [7, 12, 13, 14].iter().map(|i| lines[*i].kind()).collect();
        assert_eq!(ks, [Some(Kind::Checklist), Some(Kind::Actions), Some(Kind::Form), Some(Kind::Credential)]);
    }

    #[test]
    fn each_line_has_words_for_a_screen_reader() {
        let lines = release();
        let said: Vec<_> = lines.iter().map(words).collect();
        assert_eq!(said[0], ("heading", "Release 18. 3 of 4 checks passed".into()));
        assert_eq!(said[2], ("stack", "Tests. 1,584. Disk. 62 of 100. Checks. 3 of 4".into()));
        assert_eq!(said[3].0, "table");
        assert!(said[3].1.starts_with("Checks. iOS, pass; Mac, pass"), "{}", said[3].1);
        assert!(said[4].1.contains("Mon, 12"), "a chart's points: {}", said[4].1);
        assert_eq!(said[5], ("list", "MB-12 Ship the GPUI app. MB-13 Keys and menus".into()));
        assert_eq!(said[8], ("code", "src/main.rs. 3 lines".into()));
        assert_eq!(said[12], ("actions", "Ship, Hold".into()));
        assert_eq!(said[14], ("credential", "Add a GitHub token. github credential".into()), "its name and kind, nothing else");
    }

    #[test]
    fn empty_is_its_title_and_note() {
        let lines = release();
        assert_eq!(lines[15], Line::Empty { title: "No crashes".into(), note: Some("Nothing in the last 24 hours.".into()) });
        let view = block(serde_json::json!({"view": {"review": {}}}));
        assert_eq!(blocks_view(&[view])[0], Line::Other("view"), "a pane's own view isn't one of the 19");
    }

    /// VEL-103: a pane's trace and the navigator's list are lines of their own, by their blocks' names (what an
    /// `open` or a `more` says it's from), and not one of the 19 kinds; each has words for a screen reader.
    #[test]
    fn a_waterfall_and_a_traces_list_are_lines_of_their_own() {
        let fall = block(serde_json::json!({"name": "fall", "view": {"waterfall": {"title": "Planning", "state": "STATE_LIVE", "spans": [
            {"id": "a1", "kind": "KIND_AGENT", "name": "@dd-panes"}
        ]}}}));
        let list = block(serde_json::json!({"name": "traces", "view": {"traces": {"days": 7, "more": true, "items": [
            {"id": "28818", "title": "Planning", "state": "STATE_LIVE"}
        ]}}}));
        let lines = blocks_view(&[fall, list]);
        let Line::Waterfall(w, name) = &lines[0] else { panic!("a waterfall: {:?}", lines[0]) };
        assert_eq!((w.title.as_str(), w.spans.len(), name.as_str()), ("Planning", 1, "fall"));
        let Line::Traces(t, name) = &lines[1] else { panic!("a traces list: {:?}", lines[1]) };
        assert_eq!((t.items.len(), t.more, name.as_str()), (1, true, "traces"));
        assert_eq!(lines.iter().map(Line::kind).collect::<Vec<_>>(), [None, None], "a pane's own views, not one of the 19");
        assert_eq!(words(&lines[0]), ("trace", "Planning. live. 1 span".into()));
        assert_eq!(words(&lines[1]), ("traces", "Traces: 1 listed, more older".into()));
    }
}
