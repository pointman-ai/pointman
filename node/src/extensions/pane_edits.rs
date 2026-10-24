//! Pane edits applied to a pane's content (TYPES-9; panes.proto's PaneEdit): the one way they apply, as
//! src/messageboard/typed/pane_edits.py does, with the same cases (proto/fixtures/panes/edits.json). They apply in
//! order, all or none: one that can't (a name or an item that isn't there, a name used twice, an item of the wrong
//! kind) is an error saying why, and the content is left as it was.
//!
//! - A block is found by its `name` anywhere in the pane, inside stacks and tabs too. Names are unique in a pane.
//! - `parent` is a stack's name or a tab's id; unset, the top. `after` is a sibling's name there; unset, first.
//! - A block's items: a list's, a table's rows, a waterfall's spans, a traces block's rows. A board's items when
//!   `block` is unset. Each is put by its id: replaced where it is, or added at the end.
//! - `replace` with `keep_items` replaces the block's own fields and keeps its items (a waterfall's totals and state).

use buffa_types::google::protobuf as pb;

use crate::types::pointman::v1::{
    block, chart, layout, pane_edit, view, Block, PaneContent, PaneEdit,
};

/// `content` with `edits` applied, as a new value; the reason if any can't apply.
pub fn apply(content: &PaneContent, edits: &[PaneEdit]) -> Result<PaneContent, String> {
    let mut out = content.clone();
    apply_in_place(&mut out, edits)?;
    Ok(out)
}

/// `edits` applied to `content`, all or none: on an error the content is as it was.
pub fn apply_in_place(content: &mut PaneContent, edits: &[PaneEdit]) -> Result<(), String> {
    let mut work = content.clone();
    for (n, e) in edits.iter().enumerate() {
        one(&mut work, e).map_err(|why| format!("edit {}: {why}", n + 1))?;
    }
    *content = work;
    Ok(())
}

fn name(b: &Block) -> &str {
    b.name.as_deref().unwrap_or("")
}

/// The lists of blocks inside a block: a stack's children, each tab's.
fn child_lists(b: &Block) -> Vec<&Vec<Block>> {
    match b.family.as_ref() {
        Some(block::Family::Layout(l)) => match l.kind.as_ref() {
            Some(layout::Kind::Stack(s)) => vec![&s.children],
            Some(layout::Kind::Tabs(t)) => t.tabs.iter().map(|t| &t.children).collect(),
            None => vec![],
        },
        _ => vec![],
    }
}

fn child_list_mut(b: &mut Block, k: usize) -> Option<&mut Vec<Block>> {
    match b.family.as_mut() {
        Some(block::Family::Layout(l)) => match l.kind.as_mut() {
            Some(layout::Kind::Stack(s)) if k == 0 => Some(&mut s.children),
            Some(layout::Kind::Tabs(t)) => t.tabs.get_mut(k).map(|t| &mut t.children),
            _ => None,
        },
        _ => None,
    }
}

fn walk<'a>(b: &'a Block, out: &mut Vec<&'a Block>) {
    out.push(b);
    for kids in child_lists(b) {
        for k in kids {
            walk(k, out);
        }
    }
}

fn walk_all(blocks: &[Block]) -> Vec<&Block> {
    let mut out = Vec::new();
    for b in blocks {
        walk(b, &mut out);
    }
    out
}

/// A list of blocks in the pane: for each step, which block of the list so far, and which of its child lists.
type Path = Vec<(usize, usize)>;

fn list_mut<'a>(mut blocks: &'a mut Vec<Block>, path: &[(usize, usize)]) -> &'a mut Vec<Block> {
    for &(i, k) in path {
        blocks = child_list_mut(&mut blocks[i], k).expect("a path made from this content");
    }
    blocks
}

/// (the path to the list it's in, its place there) for the block with that name, anywhere.
fn find(blocks: &[Block], want: &str) -> Option<(Path, usize)> {
    for (i, b) in blocks.iter().enumerate() {
        if name(b) == want {
            return Some((vec![], i));
        }
        for (k, kids) in child_lists(b).into_iter().enumerate() {
            if let Some((mut p, at)) = find(kids, want) {
                p.insert(0, (i, k));
                return Some((p, at));
            }
        }
    }
    None
}

/// The path to the list that is a stack's (by its name) or a tab's (by its id).
fn find_parent(blocks: &[Block], want: &str) -> Option<Path> {
    for (i, b) in blocks.iter().enumerate() {
        if let Some(block::Family::Layout(l)) = b.family.as_ref() {
            match l.kind.as_ref() {
                Some(layout::Kind::Stack(_)) if name(b) == want => return Some(vec![(i, 0)]),
                Some(layout::Kind::Tabs(t)) => {
                    if let Some(k) = t.tabs.iter().position(|t| t.id == want) {
                        return Some(vec![(i, k)]);
                    }
                }
                _ => {}
            }
        }
        for (k, kids) in child_lists(b).into_iter().enumerate() {
            if let Some(mut p) = find_parent(kids, want) {
                p.insert(0, (i, k));
                return Some(p);
            }
        }
    }
    None
}

fn place(c: &mut PaneContent, parent: Option<&str>, after: Option<&str>, b: Block) -> Result<(), String> {
    let path = match parent {
        None => vec![],
        Some(p) => find_parent(&c.blocks, p).ok_or_else(|| format!("no stack or tab {p:?}"))?,
    };
    let siblings = list_mut(&mut c.blocks, &path);
    let at = match after {
        None => 0,
        Some(a) => siblings.iter().position(|x| name(x) == a).ok_or_else(|| format!("no block {a:?} there to follow"))? + 1,
    };
    siblings.insert(at, b);
    Ok(())
}

fn one(c: &mut PaneContent, e: &PaneEdit) -> Result<(), String> {
    match e.edit.as_ref() {
        Some(pane_edit::Edit::Insert(i)) => {
            let b = i.block.as_option().cloned().unwrap_or_default();
            if name(&b).is_empty() {
                return Err("a block to insert has no name".into());
            }
            if find(&c.blocks, name(&b)).is_some() {
                return Err(format!("there's a block {:?} already", name(&b)));
            }
            let have: Vec<&str> = walk_all(&c.blocks).into_iter().map(name).collect();
            let mut inside = Vec::new();
            walk(&b, &mut inside);
            if inside.iter().any(|x| !name(x).is_empty() && have.contains(&name(x))) {
                return Err(format!("a block inside {:?} has a name the pane has", name(&b)));
            }
            place(c, i.parent.as_deref(), i.after.as_deref(), b)
        }
        Some(pane_edit::Edit::Replace(r)) => {
            let b = r.block.as_option().cloned().unwrap_or_default();
            let (path, at) = find_named(&c.blocks, name(&b))?;
            let siblings = list_mut(&mut c.blocks, &path);
            let mut new = b;
            if r.keep_items {
                keep_items(&siblings[at], &mut new)?;
            }
            siblings[at] = new;
            Ok(())
        }
        Some(pane_edit::Edit::Remove(n)) => {
            let (path, at) = find_named(&c.blocks, n)?;
            list_mut(&mut c.blocks, &path).remove(at);
            Ok(())
        }
        Some(pane_edit::Edit::Move(m)) => {
            let (path, at) = find_named(&c.blocks, &m.block)?;
            let b = list_mut(&mut c.blocks, &path).remove(at);
            if let Some(p) = m.parent.as_deref() {
                let mut inside = Vec::new();
                walk(&b, &mut inside);
                if inside.iter().any(|x| name(x) == p) {
                    return Err(format!("{:?} can't go inside itself", m.block));
                }
            }
            place(c, m.parent.as_deref(), m.after.as_deref(), b)
        }
        Some(pane_edit::Edit::PutItems(p)) => {
            let mut items = items_of(c, p.block.as_deref())?;
            for item in &p.items {
                let kind = item.kind.as_ref().ok_or_else(|| "an item of no kind".to_string())?;
                items.put(kind)?;
            }
            Ok(())
        }
        Some(pane_edit::Edit::RemoveItems(r)) => {
            let mut items = items_of(c, r.block.as_deref())?;
            for id in &r.ids {
                items.remove(id)?;
            }
            Ok(())
        }
        None => Err("an edit of no kind this node knows".into()),
    }
}

fn find_named(blocks: &[Block], want: &str) -> Result<(Path, usize), String> {
    if want.is_empty() {
        return Err("no block \"\"".into());
    }
    find(blocks, want).ok_or_else(|| format!("no block {want:?}"))
}

/// A block's items, of the kind its block holds.
enum Items<'a> {
    List(&'a mut Vec<crate::types::pointman::v1::list::Item>),
    Table(&'a mut chart::Data),
    Spans(&'a mut Vec<crate::types::pointman::v1::waterfall_view::Span>),
    Traces(&'a mut Vec<crate::types::pointman::v1::traces_view::Row>),
    Board(&'a mut Vec<pb::Value>),
}

impl Items<'_> {
    fn of(&self) -> &'static str {
        match self {
            Items::List(_) => "list",
            Items::Table(_) => "row",
            Items::Spans(_) => "span",
            Items::Traces(_) => "trace",
            Items::Board(_) => "board",
        }
    }

    fn index(&self, id: &str) -> Option<usize> {
        match self {
            Items::List(v) => v.iter().position(|i| i.id == id),
            Items::Table(d) => (0..d.rows.len()).position(|i| d.row_ids.get(i).map(String::as_str).unwrap_or("") == id),
            Items::Spans(v) => v.iter().position(|i| i.id == id),
            Items::Traces(v) => v.iter().position(|i| i.id == id),
            Items::Board(v) => v.iter().position(|i| board_id(i) == id),
        }
    }

    fn remove(&mut self, id: &str) -> Result<(), String> {
        let i = self.index(id).ok_or_else(|| format!("no item {id:?}"))?;
        match self {
            Items::List(v) => drop(v.remove(i)),
            Items::Table(d) => {
                d.rows.remove(i);
                if i < d.row_ids.len() {
                    d.row_ids.remove(i);
                }
            }
            Items::Spans(v) => drop(v.remove(i)),
            Items::Traces(v) => drop(v.remove(i)),
            Items::Board(v) => drop(v.remove(i)),
        }
        Ok(())
    }

    fn put(&mut self, item: &pane_edit::item::Kind) -> Result<(), String> {
        use pane_edit::item::Kind as K;
        let got = match item {
            K::List(_) => "list",
            K::Row(_) => "row",
            K::Span(_) => "span",
            K::Trace(_) => "trace",
            K::Board(_) => "board",
        };
        if got != self.of() {
            return Err(format!("a {got} item for a block of {} items", self.of()));
        }
        let id = match item {
            K::List(i) => i.id.clone(),
            K::Row(i) => i.id.clone(),
            K::Span(i) => i.id.clone(),
            K::Trace(i) => i.id.clone(),
            K::Board(s) => s.fields.get("id").map(string_of).unwrap_or_default(),
        };
        if id.is_empty() {
            return Err("an item with no id".into());
        }
        let at = if matches!(self, Items::Table(_)) { None } else { self.index(&id) };
        match (self, item) {
            (Items::List(v), K::List(i)) => set(v, at, (**i).clone()),
            (Items::Spans(v), K::Span(i)) => set(v, at, (**i).clone()),
            (Items::Traces(v), K::Trace(i)) => set(v, at, (**i).clone()),
            (Items::Board(v), K::Board(s)) => set(
                v,
                at,
                pb::Value { kind: Some(pb::value::Kind::StructValue(Box::new((**s).clone()))), ..Default::default() },
            ),
            (Items::Table(d), K::Row(r)) => {
                let cells = r.cells.as_option().cloned().unwrap_or_default();
                if let Some(i) = d.row_ids.iter().position(|x| *x == r.id) {
                    // more ids than rows: the id names no row
                    let Some(row) = d.rows.get_mut(i) else { return Err("a table whose rows have no ids".into()) };
                    *row = cells;
                } else {
                    if d.row_ids.len() != d.rows.len() {
                        return Err("a table whose rows have no ids".into());
                    }
                    d.rows.push(cells);
                    d.row_ids.push(r.id.clone());
                }
            }
            _ => unreachable!("kinds were compared"),
        }
        Ok(())
    }
}

fn set<T>(v: &mut Vec<T>, at: Option<usize>, item: T) {
    match at {
        Some(i) => v[i] = item,
        None => v.push(item),
    }
}

fn string_of(v: &pb::Value) -> String {
    match v.kind.as_ref() {
        Some(pb::value::Kind::StringValue(s)) => s.clone(),
        _ => String::new(),
    }
}

fn board_id(v: &pb::Value) -> String {
    match v.kind.as_ref() {
        Some(pb::value::Kind::StructValue(s)) => s.fields.get("id").map(string_of).unwrap_or_default(),
        _ => String::new(),
    }
}

/// The items of the named block, or the board's with no name.
fn items_of<'a>(c: &'a mut PaneContent, block_name: Option<&str>) -> Result<Items<'a>, String> {
    let Some(want) = block_name else {
        let board = c.board.as_option_mut().ok_or("no board")?;
        return match board.fields.get_mut("items").and_then(|v| v.kind.as_mut()) {
            Some(pb::value::Kind::ListValue(l)) => Ok(Items::Board(&mut l.values)),
            _ => Err("a board with no items".into()),
        };
    };
    let (path, at) = find_named(&c.blocks, want)?;
    let b = &mut list_mut(&mut c.blocks, &path)[at];
    match b.family.as_mut() {
        Some(block::Family::List(l)) => Ok(Items::List(&mut l.items)),
        Some(block::Family::Chart(ch)) if ch.r#type == chart::Type::TYPE_TABLE => {
            Ok(Items::Table(ch.data.get_or_insert_default()))
        }
        Some(block::Family::View(v)) => match v.kind.as_mut() {
            Some(view::Kind::Waterfall(w)) => Ok(Items::Spans(&mut w.spans)),
            Some(view::Kind::Traces(t)) => Ok(Items::Traces(&mut t.items)),
            _ => Err(format!("{want:?} has no items")),
        },
        _ => Err(format!("{want:?} has no items")),
    }
}

/// `new` with `old`'s items, for a replace that keeps them.
fn keep_items(old: &Block, new: &mut Block) -> Result<(), String> {
    use block::Family as F;
    match (old.family.as_ref(), new.family.as_mut()) {
        (Some(F::List(o)), Some(F::List(n))) => n.items = o.items.clone(),
        (Some(F::Chart(o)), Some(F::Chart(n))) => {
            let od = o.data.as_option().cloned().unwrap_or_default();
            let nd = n.data.get_or_insert_default();
            nd.rows = od.rows;
            nd.row_ids = od.row_ids;
        }
        (Some(F::View(o)), Some(F::View(n))) => match (o.kind.as_ref(), n.kind.as_mut()) {
            (Some(view::Kind::Waterfall(o)), Some(view::Kind::Waterfall(n))) => n.spans = o.spans.clone(),
            (Some(view::Kind::Traces(o)), Some(view::Kind::Traces(n))) => n.items = o.items.clone(),
            _ => return Err(format!("{:?} has no items to keep", name(new))),
        },
        (Some(o), Some(n)) if std::mem::discriminant(o) != std::mem::discriminant(&*n) => {
            return Err(format!("{:?} would keep its items as another family", name(new)));
        }
        _ => return Err(format!("{:?} has no items to keep", name(new))),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::Value;

    use super::*;

    fn cases() -> Vec<Value> {
        let text = include_str!("../../../proto/fixtures/panes/edits.json");
        serde_json::from_str::<Value>(text).unwrap()["cases"].as_array().unwrap().clone()
    }

    /// Standard JSON of a message, as the fixtures write it (what protobuf's JSON leaves out stays out).
    fn json<T: serde::Serialize>(m: &T) -> Value {
        serde_json::to_value(m).unwrap()
    }

    #[test]
    fn every_fixture_case_applies_as_written_or_is_refused_whole() {
        let all = cases();
        assert!(all.len() >= 8, "the cases are read");
        for case in all {
            let title = case["title"].as_str().unwrap();
            let content: PaneContent = serde_json::from_value(case["content"].clone()).unwrap_or_else(|e| panic!("{title}: {e}"));
            let edits: Vec<PaneEdit> = serde_json::from_value(case["edits"].clone()).unwrap_or_else(|e| panic!("{title}: {e}"));
            let before = content.clone();
            let got = apply(&content, &edits);
            assert_eq!(content, before, "{title}: what it had stays as it was");
            if case.get("refused").is_some() {
                assert!(got.is_err(), "{title}: refused");
                let mut again = content.clone();
                assert!(apply_in_place(&mut again, &edits).is_err());
                assert_eq!(again, before, "{title}: all or none");
                continue;
            }
            let got = got.unwrap_or_else(|e| panic!("{title}: {e}"));
            assert_eq!(json(&got), case["after"], "{title}");
        }
    }
}
