//! What an extension's pane describes, as plain data for the tile to draw: a board's columns and cards, a blocks
//! pane's lines. Read from the `Pane` the API gives (its `snapshot`), never from the network (docs/dev/panes.md).

use next_board::Pane;
use next_board::pb::{Pane as PbPane, PaneFormat};
use next_board::types::pointman::v1::__buffa::oneof::block::Family;
use serde_json::Value;

#[derive(Clone, Debug, PartialEq)]
pub struct Card {
    pub id: String,
    pub reference: String,
    pub title: String,
    pub owner: Option<String>,
    pub priority: Option<String>,
    pub category: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Column {
    pub name: String,
    pub category: String,
    pub cards: Vec<Card>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct BoardView {
    pub project: String,
    pub columns: Vec<Column>,
}

fn text(v: &Value, key: &str) -> Option<String> {
    v.get(key).and_then(|x| x.as_str()).filter(|s| !s.is_empty()).map(str::to_string)
}

/// A board pane's content (docs/dev/panes.md, "Boards"): states are the columns, in order; an item's `state` says
/// its column; a state no item names is an empty column, and an item in a state nobody listed gets one after.
pub fn board_view(board: &Value) -> BoardView {
    let mut columns: Vec<Column> = board
        .get("states")
        .and_then(|s| s.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|s| {
                    Some(Column { name: text(s, "name")?, category: text(s, "category").unwrap_or_default(), cards: vec![] })
                })
                .collect()
        })
        .unwrap_or_default();
    for item in board.get("items").and_then(|i| i.as_array()).into_iter().flatten() {
        let state = text(item, "state").unwrap_or_default();
        let card = Card {
            id: text(item, "id").unwrap_or_default(),
            reference: text(item, "ref").unwrap_or_default(),
            title: text(item, "title").unwrap_or_default(),
            owner: text(item, "owner"),
            priority: text(item, "priority"),
            category: text(item, "category").unwrap_or_default(),
        };
        match columns.iter_mut().find(|c| c.name == state) {
            Some(c) => c.cards.push(card),
            None => columns.push(Column { name: state, category: card.category.clone(), cards: vec![card] }),
        }
    }
    let project = board
        .get("project")
        .and_then(|p| text(p, "title").or_else(|| text(p, "key")))
        .unwrap_or_default();
    BoardView { project, columns }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Line {
    /// a title: level 1 to 3
    Heading(u8, String),
    Text(String),
    /// a block this pane view doesn't draw yet, by its kind
    Other(&'static str),
}

/// A blocks pane's lines (the text family; the rest, charts, lists, forms, come with the blocks view of the post views).
pub fn blocks_view(blocks: &[next_board::types::pointman::v1::Block]) -> Vec<Line> {
    blocks
        .iter()
        .map(|b| match &b.family {
            Some(Family::Text(t)) => match t.heading.as_option() {
                Some(h) => Line::Heading(h.level.clamp(1, 3) as u8, t.markdown.clone()),
                None => Line::Text(t.markdown.clone()),
            },
            Some(Family::Chart(_)) => Line::Other("chart"),
            Some(Family::List(_)) => Line::Other("list"),
            Some(Family::Files(_)) => Line::Other("files"),
            Some(Family::Code(_)) => Line::Other("code"),
            Some(Family::Layout(_)) => Line::Other("layout"),
            _ => Line::Other("block"),
        })
        .collect()
}

/// What a tile draws for a pane.
#[derive(Clone, Debug, PartialEq)]
pub enum Body {
    Board(BoardView),
    Blocks(Vec<Line>),
    /// a page or a video: a native view's, in a slot (slot.rs)
    Native(PaneFormat),
    /// a call or a terminal: a later wave's
    Later(&'static str),
    /// the node hasn't said what it draws, and there is no snapshot
    Nothing,
}

pub fn body(p: &PbPane) -> Body {
    let snap = p.snapshot.as_option();
    let fmt = if p.format == PaneFormat::PANE_FORMAT_UNSPECIFIED {
        snap.map(|s| s.format.as_known()).unwrap_or(None).unwrap_or(PaneFormat::PANE_FORMAT_UNSPECIFIED)
    } else {
        p.format.as_known().unwrap_or(PaneFormat::PANE_FORMAT_UNSPECIFIED)
    };
    match fmt {
        PaneFormat::PANE_FORMAT_BOARD => match snap.and_then(|s| s.board.as_option()).and_then(|b| serde_json::to_value(b).ok()) {
            Some(v) => Body::Board(board_view(&v)),
            None => Body::Nothing,
        },
        PaneFormat::PANE_FORMAT_BLOCKS => match snap {
            Some(s) => Body::Blocks(blocks_view(&s.blocks)),
            None => Body::Nothing,
        },
        PaneFormat::PANE_FORMAT_PAGE | PaneFormat::PANE_FORMAT_VIDEO => Body::Native(fmt),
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

pub fn is_opening(p: &Pane) -> bool {
    p.state == next_board::pb::pane::State::STATE_OPENING
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_board_is_its_states_as_columns_with_the_items_in_them() {
        let v = serde_json::json!({
            "project": {"key": "VEL", "title": "Velocity"},
            "states": [{"name": "Todo", "category": "unstarted"}, {"name": "Done", "category": "completed"}],
            "items": [
                {"id": "a", "ref": "VEL-1", "title": "One", "state": "Todo", "owner": "james"},
                {"id": "b", "ref": "VEL-2", "title": "Two", "state": "Todo"},
                {"id": "c", "ref": "VEL-3", "title": "Three", "state": "Review", "category": "review"}]});
        let b = board_view(&v);
        assert_eq!(b.project, "Velocity");
        let names: Vec<_> = b.columns.iter().map(|c| (c.name.as_str(), c.cards.len())).collect();
        assert_eq!(names, [("Todo", 2), ("Done", 0), ("Review", 1)], "a state nobody listed gets a column after");
        assert_eq!(b.columns[0].cards[0].owner.as_deref(), Some("james"));
        assert_eq!(b.columns[0].cards[1].owner, None);
    }

    #[test]
    fn linear_in_the_fixture_is_a_board_of_four_columns() {
        let panes = next_board::fixture().borrow().panes();
        let Body::Board(b) = body(&panes[0]) else { panic!("a board") };
        assert_eq!(b.columns.len(), 4);
        assert_eq!(b.columns[2].name, "In Progress");
        assert_eq!(b.columns[2].cards.len(), 2);
    }

    #[test]
    fn each_format_has_its_body() {
        let panes = next_board::fixture().borrow().panes();
        assert!(matches!(body(&panes[1]), Body::Blocks(l) if l[0] == Line::Heading(1, "Pull requests".into()) && l.len() == 4));
        assert_eq!(body(&panes[2]), Body::Native(PaneFormat::PANE_FORMAT_PAGE));
        assert_eq!(body(&panes[3]), Body::Native(PaneFormat::PANE_FORMAT_VIDEO));
        assert!(is_away(&panes[4]) && matches!(body(&panes[4]), Body::Blocks(_)), "away, drawn from its snapshot");
        assert_eq!(title(&panes[0]), "Linear");
    }
}
