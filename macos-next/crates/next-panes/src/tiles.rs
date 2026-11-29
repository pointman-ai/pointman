//! The tile tree: panes beside a thread as splits (ios/MessageBoard/Panes/TouchTiles.swift, PanelTree.swift).
//! Pure data, no GPUI: open, close, move, resize and focus are all here, and tested here.

use next_board::Pane;

pub type TileId = u64;

/// `H`: side by side. `V`: one above another.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Axis {
    H,
    V,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dir {
    Left,
    Right,
    Up,
    Down,
}

impl Dir {
    fn axis(self) -> Axis {
        match self {
            Dir::Left | Dir::Right => Axis::H,
            _ => Axis::V,
        }
    }
    fn forward(self) -> bool {
        matches!(self, Dir::Right | Dir::Down)
    }
}

/// Where a tile dropped onto another lands: the side of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Zone {
    Left,
    Right,
    Top,
    Bottom,
}

/// What a tile shows.
#[derive(Clone, Debug, Default)]
pub enum Content {
    /// a tile with nothing yet: the next pane opened fills it
    #[default]
    Empty,
    /// an extension's pane, as the API describes it
    Extension(Pane),
    /// something the window holding the tiles draws itself (the main window's thread and trace panels), by its key
    Host(String),
}

impl Content {
    /// the pane's id, or its extension and open name for one with no id (away)
    pub fn key(&self) -> Option<String> {
        match self {
            Content::Empty => None,
            Content::Extension(p) => Some(pane_key(p)),
            Content::Host(key) => Some(key.clone()),
        }
    }
}

/// One view is one pane: a pane's id, else its extension and which of its panes.
pub fn pane_key(p: &Pane) -> String {
    match p.id.as_deref() {
        Some(id) if !id.is_empty() => id.to_string(),
        _ => format!("{}:{}", p.extension.as_option().map(|e| e.id.as_str()).unwrap_or(""), p.open),
    }
}

#[derive(Clone, Debug)]
pub struct Tile {
    pub id: TileId,
    pub content: Content,
}

#[derive(Clone, Debug)]
pub enum Node {
    Leaf(Tile),
    Split { axis: Axis, ratio: f32, a: Box<Node>, b: Box<Node> },
}

/// A tile's place in the unit square.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

const MIN_RATIO: f32 = 0.15;
const NUDGE: f32 = 0.05;

pub struct Tiles {
    pub root: Node,
    pub focused: TileId,
    /// a tile shown alone, the others kept
    pub zoomed: Option<TileId>,
    next: TileId,
    closed: Vec<Content>,
}

impl Default for Tiles {
    fn default() -> Self {
        Tiles::new()
    }
}

impl Tiles {
    /// one empty tile
    pub fn new() -> Tiles {
        Tiles { root: Node::Leaf(Tile { id: 1, content: Content::Empty }), focused: 1, zoomed: None, next: 2, closed: vec![] }
    }

    pub fn leaves(&self) -> Vec<&Tile> {
        fn walk<'a>(n: &'a Node, out: &mut Vec<&'a Tile>) {
            match n {
                Node::Leaf(t) => out.push(t),
                Node::Split { a, b, .. } => {
                    walk(a, out);
                    walk(b, out);
                }
            }
        }
        let mut out = vec![];
        walk(&self.root, &mut out);
        out
    }

    pub fn count(&self) -> usize {
        self.leaves().len()
    }

    pub fn tile(&self, id: TileId) -> Option<&Tile> {
        self.leaves().into_iter().find(|t| t.id == id)
    }

    pub fn can_reopen(&self) -> bool {
        !self.closed.is_empty()
    }

    /// the tile that shows this view, if one does
    pub fn showing(&self, key: &str) -> Option<TileId> {
        self.leaves().into_iter().find(|t| t.content.key().as_deref() == Some(key)).map(|t| t.id)
    }

    fn fresh(&mut self, content: Content) -> Tile {
        let id = self.next;
        self.next += 1;
        Tile { id, content }
    }

    /// Opens a pane: where it already is, else in the focused tile when that's empty, else beside it.
    pub fn open(&mut self, content: Content) -> TileId {
        if let Some(key) = content.key() {
            if let Some(id) = self.showing(&key) {
                self.set_content(id, content);
                self.focus(id);
                return id;
            }
        }
        let f = self.focused;
        if matches!(self.tile(f).map(|t| &t.content), Some(Content::Empty)) {
            self.set_content(f, content);
            return f;
        }
        let id = self.split(Axis::H);
        self.set_content(id, content);
        id
    }

    pub fn set_content(&mut self, id: TileId, content: Content) {
        fn go(n: &mut Node, id: TileId, c: &mut Option<Content>) {
            match n {
                Node::Leaf(t) if t.id == id => t.content = c.take().unwrap_or_default(),
                Node::Leaf(_) => {}
                Node::Split { a, b, .. } => {
                    go(a, id, c);
                    go(b, id, c);
                }
            }
        }
        go(&mut self.root, id, &mut Some(content));
    }

    /// An empty tile beside the focused one (after it), focused.
    pub fn split(&mut self, axis: Axis) -> TileId {
        let at = self.focused;
        let tile = self.fresh(Content::Empty);
        let id = tile.id;
        insert(&mut self.root, at, tile, axis, false);
        self.zoomed = None;
        self.focused = id;
        id
    }

    pub fn focus(&mut self, id: TileId) {
        if self.tile(id).is_some() {
            self.focused = id;
        }
    }

    /// the next tile in reading order (`by` -1: the one before), round the ends
    pub fn step(&mut self, by: i32) {
        let ids: Vec<TileId> = self.leaves().iter().map(|t| t.id).collect();
        let at = ids.iter().position(|i| *i == self.focused).unwrap_or(0) as i32;
        self.focused = ids[(at + by).rem_euclid(ids.len() as i32) as usize];
    }

    /// Closes a tile (the focused one by default). The last one stays, emptied. The sibling takes the room and focus.
    pub fn close(&mut self, id: Option<TileId>) -> bool {
        let id = id.unwrap_or(self.focused);
        let Some(content) = self.tile(id).map(|t| t.content.clone()) else { return false };
        if self.count() == 1 {
            if matches!(content, Content::Empty) {
                return false;
            }
            self.closed.push(content);
            self.set_content(id, Content::Empty);
            return true;
        }
        let ids: Vec<TileId> = self.leaves().iter().map(|t| t.id).collect();
        let at = ids.iter().position(|i| *i == id).unwrap_or(0);
        if !matches!(content, Content::Empty) {
            self.closed.push(content);
        }
        let root = std::mem::replace(&mut self.root, Node::Leaf(Tile { id: 0, content: Content::Empty }));
        self.root = remove(root, id).expect("another tile is left");
        if self.zoomed == Some(id) {
            self.zoomed = None;
        }
        if self.focused == id {
            let left: Vec<TileId> = ids.into_iter().filter(|i| *i != id).collect();
            self.focused = left[at.saturating_sub(1).min(left.len() - 1)];
        }
        true
    }

    /// The last pane closed comes back, beside the focused tile.
    pub fn reopen(&mut self) -> Option<TileId> {
        let c = self.closed.pop()?;
        Some(self.open(c))
    }

    /// Reopen won't bring this view back.
    pub fn forget_closed(&mut self, key: &str) {
        self.closed.retain(|c| c.key().as_deref() != Some(key));
    }

    pub fn toggle_zoom(&mut self) {
        self.zoomed = if self.zoomed.is_some() || self.count() == 1 { None } else { Some(self.focused) };
    }

    /// every tile's place in the unit square
    pub fn rects(&self) -> Vec<(TileId, Rect)> {
        fn go(n: &Node, r: Rect, out: &mut Vec<(TileId, Rect)>) {
            match n {
                Node::Leaf(t) => out.push((t.id, r)),
                Node::Split { axis, ratio, a, b } => match axis {
                    Axis::H => {
                        go(a, Rect { w: r.w * ratio, ..r }, out);
                        go(b, Rect { x: r.x + r.w * ratio, w: r.w * (1. - ratio), ..r }, out);
                    }
                    Axis::V => {
                        go(a, Rect { h: r.h * ratio, ..r }, out);
                        go(b, Rect { y: r.y + r.h * ratio, h: r.h * (1. - ratio), ..r }, out);
                    }
                },
            }
        }
        let mut out = vec![];
        go(&self.root, Rect { x: 0., y: 0., w: 1., h: 1. }, &mut out);
        out
    }

    /// The tile next to the focused one in a direction: the nearest that shares some of its edge.
    pub fn neighbour(&self, d: Dir) -> Option<TileId> {
        let rects = self.rects();
        let me = rects.iter().find(|(i, _)| *i == self.focused)?.1;
        let eps = 1e-4;
        let overlap = |a0: f32, a1: f32, b0: f32, b1: f32| a1.min(b1) - a0.max(b0) > eps;
        rects
            .iter()
            .filter(|(i, _)| *i != self.focused)
            .filter(|(_, r)| match d {
                Dir::Right => r.x >= me.x + me.w - eps && overlap(me.y, me.y + me.h, r.y, r.y + r.h),
                Dir::Left => r.x + r.w <= me.x + eps && overlap(me.y, me.y + me.h, r.y, r.y + r.h),
                Dir::Down => r.y >= me.y + me.h - eps && overlap(me.x, me.x + me.w, r.x, r.x + r.w),
                Dir::Up => r.y + r.h <= me.y + eps && overlap(me.x, me.x + me.w, r.x, r.x + r.w),
            })
            .min_by(|(_, a), (_, b)| {
                let dist = |r: &Rect| match d {
                    Dir::Right => r.x - me.x,
                    Dir::Left => me.x - r.x,
                    Dir::Down => r.y - me.y,
                    Dir::Up => me.y - r.y,
                };
                dist(a).partial_cmp(&dist(b)).unwrap()
            })
            .map(|(i, _)| *i)
    }

    pub fn move_focus(&mut self, d: Dir) -> bool {
        match self.neighbour(d) {
            Some(i) => {
                self.focused = i;
                true
            }
            None => false,
        }
    }

    /// The focused pane trades places with its neighbour's; focus goes with it.
    pub fn swap(&mut self, d: Dir) -> bool {
        let Some(other) = self.neighbour(d) else { return false };
        let (a, b) = (self.tile(self.focused).unwrap().content.clone(), self.tile(other).unwrap().content.clone());
        self.set_content(self.focused, b);
        self.set_content(other, a);
        self.focused = other;
        true
    }

    /// A tile dragged onto another: it leaves its place and lands beside the target, on that side.
    pub fn move_onto(&mut self, id: TileId, target: TileId, zone: Zone) -> bool {
        if id == target || self.tile(id).is_none() || self.tile(target).is_none() {
            return false;
        }
        let content = self.tile(id).unwrap().content.clone();
        let root = std::mem::replace(&mut self.root, Node::Leaf(Tile { id: 0, content: Content::Empty }));
        self.root = remove(root, id).expect("the target is left");
        let (axis, before) = match zone {
            Zone::Left => (Axis::H, true),
            Zone::Right => (Axis::H, false),
            Zone::Top => (Axis::V, true),
            Zone::Bottom => (Axis::V, false),
        };
        insert(&mut self.root, target, Tile { id, content }, axis, before);
        self.focused = id;
        self.zoomed = None;
        true
    }

    /// Moves the edge of the focused tile that faces `d` by a step, in the nearest split along that axis.
    pub fn resize(&mut self, d: Dir) {
        let at = self.focused;
        fn go(n: &mut Node, at: TileId, d: Dir) -> (bool, bool) {
            // (contains the tile, handled)
            match n {
                Node::Leaf(t) => (t.id == at, false),
                Node::Split { axis, ratio, a, b } => {
                    let (in_a, done_a) = go(a, at, d);
                    let (in_b, done_b) = if in_a { (false, false) } else { go(b, at, d) };
                    if done_a || done_b {
                        return (true, true);
                    }
                    if (in_a || in_b) && *axis == d.axis() {
                        // the first child grows going forward, the second shrinks (a's edge moves)
                        let step = if d.forward() { NUDGE } else { -NUDGE };
                        *ratio = (*ratio + step).clamp(MIN_RATIO, 1. - MIN_RATIO);
                        return (true, true);
                    }
                    (in_a || in_b, false)
                }
            }
        }
        go(&mut self.root, at, d);
    }

    /// A tree as it was kept (a saved layout, the last launch's window): its tiles keep their ids, new ones come after them.
    /// The focus goes to `focused`, else the first tile.
    pub fn from_root(root: Node, focused: Option<TileId>) -> Tiles {
        let mut t = Tiles { root, focused: 0, zoomed: None, next: 1, closed: vec![] };
        let ids: Vec<TileId> = t.leaves().iter().map(|l| l.id).collect();
        t.next = ids.iter().max().copied().unwrap_or(0) + 1;
        t.focused = focused.filter(|f| ids.contains(f)).or(ids.first().copied()).unwrap_or(0);
        t
    }

    /// A split's share by its place from the root (false: the first child); None if no split is there.
    pub fn ratio(&self, path: &[bool]) -> Option<f32> {
        let mut n = &self.root;
        for second in path {
            match n {
                Node::Split { a, b, .. } => n = if *second { b } else { a },
                _ => return None,
            }
        }
        match n {
            Node::Split { ratio, .. } => Some(*ratio),
            _ => None,
        }
    }

    /// A split's share by its place from the root (false: the first child), for a divider dragged.
    pub fn set_ratio(&mut self, path: &[bool], ratio: f32) {
        let mut n = &mut self.root;
        for second in path {
            match n {
                Node::Split { a, b, .. } => n = if *second { b } else { a },
                _ => return,
            }
        }
        if let Node::Split { ratio: r, .. } = n {
            *r = ratio.clamp(MIN_RATIO, 1. - MIN_RATIO);
        }
    }

    /// every split shared equally by the tiles beneath it
    pub fn even(&mut self) {
        fn count(n: &Node) -> f32 {
            match n {
                Node::Leaf(_) => 1.,
                Node::Split { a, b, .. } => count(a) + count(b),
            }
        }
        fn go(n: &mut Node) {
            if let Node::Split { ratio, a, b, .. } = n {
                *ratio = count(a) / (count(a) + count(b));
                go(a);
                go(b);
            }
        }
        go(&mut self.root);
    }
}

/// `new` beside `at`, in a split of `axis` (or in the split already there, if it has that axis, so a row of three stays one row)
fn insert(n: &mut Node, at: TileId, new: Tile, axis: Axis, before: bool) -> Option<Tile> {
    match n {
        Node::Leaf(t) if t.id == at => {
            let old = std::mem::replace(n, Node::Leaf(Tile { id: 0, content: Content::Empty }));
            let new = Node::Leaf(new);
            let (a, b) = if before { (new, old) } else { (old, new) };
            *n = Node::Split { axis, ratio: 0.5, a: Box::new(a), b: Box::new(b) };
            None
        }
        Node::Leaf(_) => Some(new),
        Node::Split { a, b, .. } => match insert(a, at, new, axis, before) {
            None => None,
            Some(new) => insert(b, at, new, axis, before),
        },
    }
}

/// the tree without a tile: its sibling takes the split's room
fn remove(n: Node, id: TileId) -> Option<Node> {
    match n {
        Node::Leaf(t) if t.id == id => None,
        Node::Leaf(t) => Some(Node::Leaf(t)),
        Node::Split { axis, ratio, a, b } => match (remove(*a, id), remove(*b, id)) {
            (Some(a), Some(b)) => Some(Node::Split { axis, ratio, a: Box::new(a), b: Box::new(b) }),
            (Some(x), None) | (None, Some(x)) => Some(x),
            (None, None) => None,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use next_board::pb;

    fn pane(id: &str) -> Content {
        let mut p = pb::Pane::default();
        p.id = Some(id.into());
        p.title = Some(id.into());
        Content::Extension(p)
    }

    fn keys(t: &Tiles) -> Vec<String> {
        t.leaves().iter().map(|l| l.content.key().unwrap_or_else(|| "-".into())).collect()
    }

    #[test]
    fn the_first_pane_fills_the_empty_tile_and_the_next_goes_beside() {
        let mut t = Tiles::new();
        let a = t.open(pane("pane_1"));
        assert_eq!((t.count(), a), (1, 1));
        let b = t.open(pane("pane_2"));
        assert_eq!(t.count(), 2);
        assert_eq!(t.focused, b);
        assert_eq!(keys(&t), ["pane_1", "pane_2"]);
    }

    #[test]
    fn one_view_is_one_tile() {
        let mut t = Tiles::new();
        t.open(pane("pane_1"));
        t.open(pane("pane_2"));
        t.open(pane("pane_1"));
        assert_eq!(t.count(), 2);
        assert_eq!(t.focused, 1);
    }

    #[test]
    fn close_gives_the_room_back_and_the_last_tile_stays() {
        let mut t = Tiles::new();
        t.open(pane("pane_1"));
        t.open(pane("pane_2"));
        assert!(t.close(None));
        assert_eq!((t.count(), keys(&t)), (1, vec!["pane_1".to_string()]));
        assert_eq!(t.focused, 1);
        assert!(t.close(None), "the last pane closes to an empty tile");
        assert_eq!((t.count(), keys(&t)), (1, vec!["-".to_string()]));
        assert!(!t.close(None), "an empty last tile stays as it is");
    }

    #[test]
    fn reopen_brings_back_the_last_closed() {
        let mut t = Tiles::new();
        t.open(pane("pane_1"));
        t.open(pane("pane_2"));
        t.close(None);
        assert!(t.can_reopen());
        t.reopen();
        assert_eq!(keys(&t), ["pane_1", "pane_2"]);
        assert!(!t.can_reopen());
    }

    #[test]
    fn a_forgotten_one_isnt_reopened() {
        let mut t = Tiles::new();
        t.open(pane("pane_1"));
        t.open(pane("pane_2"));
        t.open(pane("pane_3"));
        t.close(None);
        t.close(None);
        t.forget_closed("pane_2");
        t.reopen();
        assert_eq!(keys(&t), ["pane_1", "pane_3"]);
        assert!(!t.can_reopen());
    }

    #[test]
    fn focus_steps_round_and_follows_the_arrows() {
        let mut t = Tiles::new();
        t.open(pane("pane_1"));
        t.open(pane("pane_2")); // row: 1 | 2
        t.focus(1);
        let below = t.split(Axis::V); // 1 above 3, then 2
        assert!(t.move_focus(Dir::Right));
        assert_eq!(t.focused, 2);
        assert!(!t.move_focus(Dir::Right));
        assert!(t.move_focus(Dir::Left));
        assert_eq!(t.focused, 1, "two tiles share the edge: the first in reading order");
        assert!(t.move_focus(Dir::Down));
        assert_eq!(t.focused, below);
        assert!(t.move_focus(Dir::Up));
        assert_eq!(t.focused, 1);
        t.step(-1);
        assert_eq!(t.focused, 2, "round the end");
    }

    #[test]
    fn swap_trades_contents_and_focus_goes_with_the_pane() {
        let mut t = Tiles::new();
        t.open(pane("pane_1"));
        t.open(pane("pane_2"));
        t.focus(1);
        assert!(t.swap(Dir::Right));
        assert_eq!(keys(&t), ["pane_2", "pane_1"]);
        assert_eq!(t.tile(t.focused).unwrap().content.key().unwrap(), "pane_1");
        assert!(!t.swap(Dir::Right));
    }

    #[test]
    fn a_tile_moved_onto_another_lands_on_its_side() {
        let mut t = Tiles::new();
        t.open(pane("pane_1"));
        t.open(pane("pane_2"));
        t.open(pane("pane_3"));
        assert_eq!(keys(&t), ["pane_1", "pane_2", "pane_3"]);
        let three = t.focused;
        assert!(t.move_onto(three, 1, Zone::Top));
        assert_eq!(keys(&t), ["pane_3", "pane_1", "pane_2"]);
        let r: Vec<_> = t.rects().into_iter().filter(|(i, _)| *i == three).collect();
        assert_eq!((r[0].1.y, r[0].1.h), (0., 0.5), "above tile 1, in the left half");
        assert!(!t.move_onto(three, three, Zone::Left));
    }

    #[test]
    fn a_kept_tree_keeps_its_ids_and_a_divider_sets_its_split() {
        let leaf = |id| Box::new(Node::Leaf(Tile { id, content: Content::Host(format!("panel:{id}")) }));
        let root = Node::Split { axis: Axis::H, ratio: 0.62, a: leaf(7), b: Box::new(Node::Split { axis: Axis::V, ratio: 0.4, a: leaf(3), b: leaf(9) }) };
        let mut t = Tiles::from_root(root.clone(), Some(3));
        assert_eq!((t.focused, t.count()), (3, 3));
        assert_eq!(t.split(Axis::H), 10, "a new tile comes after the kept ones");
        let mut t = Tiles::from_root(root, Some(42));
        assert_eq!(t.focused, 7, "a focus that isn't there: the first tile");
        assert_eq!((t.ratio(&[]), t.ratio(&[true]), t.ratio(&[false])), (Some(0.62), Some(0.4), None));
        t.set_ratio(&[true], 0.02);
        assert_eq!(t.ratio(&[true]), Some(MIN_RATIO), "kept to the minimum");
        t.set_ratio(&[], 0.7);
        assert_eq!(t.ratio(&[]), Some(0.7));
    }

    #[test]
    fn resize_moves_the_edge_and_stays_in_bounds() {
        let mut t = Tiles::new();
        t.open(pane("pane_1"));
        t.open(pane("pane_2"));
        t.focus(1);
        t.resize(Dir::Right);
        let w = |t: &Tiles| t.rects()[0].1.w;
        assert!((w(&t) - 0.55).abs() < 1e-4);
        for _ in 0..30 {
            t.resize(Dir::Right);
        }
        assert!((w(&t) - 0.85).abs() < 1e-4);
        t.even();
        assert!((w(&t) - 0.5).abs() < 1e-4);
        t.resize(Dir::Down); // no split along that axis: nothing moves
        assert!((w(&t) - 0.5).abs() < 1e-4);
    }

    #[test]
    fn even_shares_by_count() {
        let mut t = Tiles::new();
        t.open(pane("pane_1"));
        t.open(pane("pane_2"));
        t.open(pane("pane_3"));
        t.even();
        let widths: Vec<f32> = t.rects().iter().map(|(_, r)| r.w).collect();
        // 1 | (2 | 3): the first takes half, as the tree nests (splitting the focused tile in two)
        assert!((widths.iter().sum::<f32>() - 1.).abs() < 1e-4);
    }

    #[test]
    fn zoom_shows_one_and_a_split_leaves_it() {
        let mut t = Tiles::new();
        t.toggle_zoom();
        assert_eq!(t.zoomed, None, "one tile is already alone");
        t.open(pane("pane_1"));
        t.open(pane("pane_2"));
        t.toggle_zoom();
        assert_eq!(t.zoomed, Some(2));
        t.toggle_zoom();
        assert_eq!(t.zoomed, None);
        t.toggle_zoom();
        t.split(Axis::V);
        assert_eq!(t.zoomed, None);
    }
}
