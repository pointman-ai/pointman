//! The pane area beside a thread (VEL-29, wave 2): the tile tree, open/close/move, and the panes an extension
//! describes through the API (`Pane` from `Board::panes()`): a board's columns, a blocks pane's lines.
//!
//!   - `tiles.rs`: the tree itself (splits, focus, swap, move, resize, zoom, reopen), no GPUI, tested.
//!   - `content.rs`: a `Pane`'s snapshot as plain data to draw (a board's cards, blocks' lines).
//!   - `blocks.rs`: a blocks pane's lines as elements: next-trace's charts, next-posts' lists, files and code.
//!   - `slot.rs`: where a native view (web, video) goes, and what its owner must do (`NativeHost`). Not built here.
//!   - this file: the view, its actions and its accessibility tree (node ids 130_000 to 139_999).
//!
//! Terminal and call panes are later waves: a tile for one says so. Sizes are rems, colours `palette(cx)`, data `Board`.

pub mod blocks;
pub mod content;
pub mod slot;
pub mod tiles;

use std::collections::HashSet;
use std::rc::Rc;

use gpui::{
    AnyElement, App, Context, Entity, FocusHandle, Focusable, IntoElement, MouseButton, Render, Window, div, prelude::*, relative,
    rems,
};
use next_actions::Action;
use next_board::pb::PaneFormat;
use next_board::{Pane, SharedBoard};
use next_posts::PostCtx;
use next_theme::palette;
use next_ui::a11y::{self, Fragment, Screen};
use next_ui::accesskit::{self, Action as A11yAction, Node, NodeId, Role};
use next_ui::{Rects, arect, forget, track};

use content::Body;
use slot::SharedHost;
use tiles::{Axis, Content, Dir, Node as TreeNode, Tile, TileId, Tiles};

/// this screen's node ids: 130_000 to 139_999
const A_ROOT: u64 = 130_000;
const A_SPLIT_H: u64 = 130_001;
const A_SPLIT_V: u64 = 130_002;
const A_REOPEN: u64 = 130_003;
/// the bar's "open" buttons, one per pane the board lists (up to 30)
const A_OPEN0: u64 = 130_010;
/// a tile's nodes: 131_000 + 10 a place (the tile's id mod 60) + one of these
const A_TILE0: u64 = 131_000;
const T_TILE: u64 = 0;
const T_CLOSE: u64 = 1;
const T_LEFT: u64 = 2;
const T_RIGHT: u64 = 3;
const T_ZOOM: u64 = 4;
const T_SLOT: u64 = 6;
/// a tile's cards: 132_000 + 100 a place + the card's number
const A_CARD0: u64 = 132_000;
/// a blocks tile's top-level blocks: 138_000 + 30 a place + the block's number (below 139_800)
const A_BLOCK0: u64 = 138_000;
const A_END: u64 = 140_000;

fn place(id: TileId) -> u64 {
    id % 60
}

/// the `panels.*` actions this view handles are keys.toml's own; it adds none
pub fn actions() -> Vec<Action> {
    vec![]
}

pub struct PanesView {
    board: SharedBoard,
    pub tiles: Tiles,
    rects: Rects,
    focus: FocusHandle,
    native: Option<SharedHost>,
    /// something of GPUI's is drawn over the panes: native views are hidden meanwhile
    overlay: bool,
    /// the native panes the host was told of, so one that stops being drawn is removed there
    placed: HashSet<String>,
    /// the panes the board listed when the view was made
    available: Vec<Pane>,
    /// what next-posts' drawers draw a blocks pane's lists and files with; its tabs and "Show all" redraw this view
    posts: Rc<PostCtx>,
}

/// The pane area: Linear's pane open first (the fixture's first), the rest in the bar to open.
pub fn view(board: SharedBoard, cx: &mut App) -> Entity<PanesView> {
    cx.new(|cx| PanesView::new(board, cx))
}

impl PanesView {
    pub fn new(board: SharedBoard, cx: &mut Context<Self>) -> PanesView {
        let available = board.borrow().panes();
        let mut tiles = Tiles::new();
        if let Some(first) = available.first() {
            tiles.open(Content::Extension(first.clone()));
        }
        let mut posts = PostCtx::new(board.clone(), "");
        let weak = cx.entity().downgrade();
        posts.refresh = Rc::new(move |_, cx| {
            let _ = weak.update(cx, |_, cx| cx.notify());
        });
        PanesView {
            board,
            tiles,
            rects: Rects::default(),
            focus: cx.focus_handle(),
            native: None,
            overlay: false,
            placed: HashSet::new(),
            available,
            posts: Rc::new(posts),
        }
    }
}

impl PanesView {
    /// The owner of the native views gives its host here (see slot.rs).
    pub fn set_native(&mut self, host: SharedHost, cx: &mut Context<Self>) {
        self.native = Some(host);
        cx.notify();
    }

    /// A menu, popover or sheet opened (or closed) over the panes: a native view can't be covered, so it hides.
    pub fn set_overlay(&mut self, open: bool, cx: &mut Context<Self>) {
        if self.overlay != open {
            self.overlay = open;
            cx.notify();
        }
    }

    /// A native view took a click: the tiles' focus follows it.
    pub fn slot_took_focus(&mut self, tile: TileId, cx: &mut Context<Self>) {
        self.tiles.focus(tile);
        cx.notify();
    }

    /// Reloads the list of panes the board offers.
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        self.board.borrow_mut().refresh();
        self.available = self.board.borrow().panes();
        cx.notify();
    }

    /// Opens (or brings forward) an extension's pane.
    pub fn open(&mut self, pane: Pane, cx: &mut Context<Self>) -> TileId {
        let id = self.tiles.open(Content::Extension(pane));
        self.focus_changed();
        cx.notify();
        id
    }

    /// Opens the nth pane the bar lists.
    pub fn open_nth(&mut self, n: usize, cx: &mut Context<Self>) -> Option<TileId> {
        let p = self.available.get(n)?.clone();
        Some(self.open(p, cx))
    }

    pub fn focus_tile(&mut self, id: TileId, cx: &mut Context<Self>) {
        self.tiles.focus(id);
        self.focus_changed();
        cx.notify();
    }

    /// The tile in front changed: a native view's pane takes the key view, anything else gives it back to GPUI.
    fn focus_changed(&mut self) {
        let Some(host) = self.native.clone() else { return };
        match self.tiles.tile(self.tiles.focused).map(|t| &t.content) {
            Some(Content::Extension(p)) if matches!(content::body(p), Body::Native(_)) => {
                host.borrow_mut().take_focus(&tiles::pane_key(p));
            }
            _ => host.borrow_mut().release_focus(),
        }
    }

    /// The panels.* actions of keys.toml, by id. Whether it was one of this view's.
    pub fn run(&mut self, action: &str, cx: &mut Context<Self>) -> bool {
        let t = &mut self.tiles;
        let done = match action {
            "panels.new" | "panels.split_right" => {
                t.split(Axis::H);
                true
            }
            "panels.split_down" => {
                t.split(Axis::V);
                true
            }
            "panels.close" => t.close(None),
            "panels.reopen" => t.reopen().is_some(),
            "panels.zoom" => {
                t.toggle_zoom();
                true
            }
            "panels.even" => {
                t.even();
                true
            }
            "panels.focus_next" => {
                t.step(1);
                true
            }
            "panels.focus_previous" => {
                t.step(-1);
                true
            }
            "panels.focus_left" => t.move_focus(Dir::Left),
            "panels.focus_right" => t.move_focus(Dir::Right),
            "panels.focus_up" => t.move_focus(Dir::Up),
            "panels.focus_down" => t.move_focus(Dir::Down),
            "panels.resize_left" => dir(|| t.resize(Dir::Left)),
            "panels.resize_right" => dir(|| t.resize(Dir::Right)),
            "panels.resize_up" => dir(|| t.resize(Dir::Up)),
            "panels.resize_down" => dir(|| t.resize(Dir::Down)),
            "panels.swap_left" => t.swap(Dir::Left),
            "panels.swap_right" => t.swap(Dir::Right),
            "panels.swap_up" => t.swap(Dir::Up),
            "panels.swap_down" => t.swap(Dir::Down),
            _ => return false,
        };
        if done {
            self.focus_changed();
            cx.notify();
        }
        true
    }

    fn tile_with_place(&self, s: u64) -> Option<TileId> {
        self.tiles.leaves().iter().find(|t| place(t.id) == s).map(|t| t.id)
    }

    fn button(
        &self,
        key: (&'static str, usize),
        node: u64,
        glyph: String,
        cx: &mut Context<Self>,
        f: impl Fn(&mut Self, &mut Context<Self>) + 'static,
    ) -> AnyElement {
        let p = palette(cx).clone();
        div()
            .id(key)
            .relative()
            .px_2()
            .py_1()
            .rounded_md()
            .cursor_pointer()
            .text_sm()
            .text_color(p.text)
            .hover(|d| d.bg(p.surface))
            .child(track(&self.rects, node))
            .child(glyph)
            .on_click(cx.listener(move |v, _, window, cx| {
                window.focus(&v.focus);
                f(v, cx);
            }))
            .into_any_element()
    }

    fn bar(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx).clone();
        let mut row = div().flex().flex_row().items_center().gap_1().px_2().py_1().border_b_1().border_color(p.edge);
        for (i, pane) in self.available.iter().enumerate() {
            let open = pane.id.as_deref().and_then(|id| self.tiles.showing(id)).is_some();
            let title = content::title(pane);
            row = row.child(self.button(("open-pane", i), A_OPEN0 + i.min(29) as u64, format!("{}{title}", if open { "● " } else { "" }), cx, move |v, cx| {
                v.open_nth(i, cx);
            }));
        }
        row.child(div().flex_1())
            .child(self.button(("split-h", 0), A_SPLIT_H, "Split right".into(), cx, |v, cx| {
                v.run("panels.split_right", cx);
            }))
            .child(self.button(("split-v", 0), A_SPLIT_V, "Split down".into(), cx, |v, cx| {
                v.run("panels.split_down", cx);
            }))
            .child(self.button(("reopen", 0), A_REOPEN, "Reopen".into(), cx, |v, cx| {
                v.run("panels.reopen", cx);
            }))
            .into_any_element()
    }

    fn node(&self, n: &TreeNode, shown: &mut HashSet<String>, cx: &mut Context<Self>) -> AnyElement {
        match n {
            TreeNode::Leaf(t) => self.tile(t, shown, cx),
            TreeNode::Split { axis, ratio, a, b } => {
                let (a, b) = (self.node(a, shown, cx), self.node(b, shown, cx));
                let first = div().size_full().child(a);
                let first = match axis {
                    Axis::H => first.w(relative(*ratio)).h_full(),
                    Axis::V => first.h(relative(*ratio)).w_full(),
                };
                let second = div().flex_1().size_full().child(b);
                let split = div().size_full().flex().gap_1();
                match axis {
                    Axis::H => split.flex_row(),
                    Axis::V => split.flex_col(),
                }
                .child(first.flex_none())
                .child(second)
                .into_any_element()
            }
        }
    }

    fn tile(&self, t: &Tile, shown: &mut HashSet<String>, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx).clone();
        let id = t.id;
        let s = place(id);
        let base = A_TILE0 + s * 10;
        let focused = id == self.tiles.focused;
        let alone = self.tiles.count() == 1;
        let (title, note, body) = match &t.content {
            Content::Empty | Content::Host(_) => ("New pane".to_string(), None, None),
            Content::Extension(pane) => {
                let note = if content::is_away(pane) {
                    Some("away: as it was")
                } else if content::is_opening(pane) {
                    Some("opening…")
                } else {
                    None
                };
                (content::title(pane), note, Some((tiles::pane_key(pane), content::body(pane), content::is_away(pane))))
            }
        };
        let header = div()
            .id(("tile-head", id as usize))
            .flex()
            .flex_row()
            .items_center()
            .gap_1()
            .px_2()
            .py_1()
            .border_b_1()
            .border_color(p.edge)
            .child(div().flex_1().font_weight(gpui::FontWeight::SEMIBOLD).text_sm().child(title.clone()))
            .children(note.map(|n| div().text_xs().text_color(p.dim).child(n)))
            .child(self.button(("tile-left", id as usize), base + T_LEFT, "◀".into(), cx, move |v, cx| {
                v.tiles.focus(id);
                v.run("panels.swap_left", cx);
                v.run("panels.swap_up", cx);
            }))
            .child(self.button(("tile-right", id as usize), base + T_RIGHT, "▶".into(), cx, move |v, cx| {
                v.tiles.focus(id);
                v.run("panels.swap_right", cx);
                v.run("panels.swap_down", cx);
            }))
            .children((!alone).then(|| {
                self.button(("tile-zoom", id as usize), base + T_ZOOM, if self.tiles.zoomed == Some(id) { "⤡" } else { "⤢" }.into(), cx, move |v, cx| {
                    v.tiles.focus(id);
                    v.run("panels.zoom", cx);
                })
            }))
            .child(self.button(("tile-close", id as usize), base + T_CLOSE, "✕".into(), cx, move |v, cx| {
                v.tiles.close(Some(id));
                v.focus_changed();
                cx.notify();
            }));
        let mut main = div().id(("tile-body", id as usize)).relative().flex_1().min_h_0().overflow_hidden().p_2();
        match body {
            None => {
                main = main.child(div().text_color(p.dim).text_sm().child("Empty: open a pane from the bar above."));
            }
            Some((key, Body::Board(b), away)) => {
                main = main.when(away, |d| d.opacity(0.55)).child(self.board(id, &b, cx));
                let _ = key;
            }
            Some((key, Body::Blocks(lines), away)) => {
                let d = blocks::Draw { p: &p, ctx: &self.posts, key: &key, rects: &self.rects, node: A_BLOCK0 + s * blocks::NODES as u64 };
                main = main.child(
                    div()
                        .id(("tile-blocks", id as usize))
                        .size_full()
                        .overflow_y_scroll()
                        .when(away, |d| d.opacity(0.55))
                        .child(blocks::lines(&lines, &d)),
                );
            }
            Some((key, Body::Native(fmt), _)) => {
                shown.insert(key.clone());
                let name = if fmt == PaneFormat::PANE_FORMAT_VIDEO { "video" } else { "page" };
                main = main
                    .p_0()
                    .child(track(&self.rects, base + T_SLOT))
                    .child(slot::canvas(self.native.clone(), key, fmt, !self.overlay))
                    .children(self.native.is_none().then(|| {
                        div()
                            .size_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_sm()
                            .text_color(p.dim)
                            .child(format!("A native {name} view goes here."))
                    }));
            }
            Some((_, Body::Later(what), _)) => {
                main = main.child(div().text_color(p.dim).text_sm().child(format!("The {what} pane comes in a later wave.")));
            }
            Some((_, Body::Nothing, _)) => {
                main = main.child(div().text_color(p.dim).text_sm().child("Waiting for its extension…"));
            }
        }
        div()
            .id(("tile", id as usize))
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .rounded_md()
            .border_1()
            .border_color(if focused { p.accent } else { p.edge })
            .bg(p.surface)
            .child(track(&self.rects, base + T_TILE))
            .child(header)
            .child(main)
            .on_mouse_down(MouseButton::Left, cx.listener(move |v, _, window, cx| {
                window.focus(&v.focus);
                v.focus_tile(id, cx);
            }))
            .into_any_element()
    }

    fn board(&self, tile: TileId, b: &content::BoardView, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx).clone();
        let s = place(tile);
        let mut n = 0u64;
        let mut cols = div().id(("board", tile as usize)).flex().flex_row().gap_2().size_full().overflow_x_scroll();
        for (ci, c) in b.columns.iter().enumerate() {
            let mut col = div()
                .id(("column", tile as usize * 100 + ci))
                .flex_none()
                .w(rems(13.))
                .h_full()
                .flex()
                .flex_col()
                .gap_1()
                .overflow_y_scroll()
                .child(
                    div()
                        .text_xs()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(p.dim)
                        .child(format!("{} · {}", c.name, c.cards.len())),
                );
            for card in &c.cards {
                let node = A_CARD0 + s * 100 + n.min(99);
                n += 1;
                col = col.child(
                    div()
                        .relative()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .p_2()
                        .rounded_md()
                        .border_1()
                        .border_color(p.edge)
                        .child(track(&self.rects, node))
                        .child(div().text_xs().text_color(p.dim).child(card.reference.clone()))
                        .child(div().text_sm().child(card.title.clone()))
                        .child(div().text_xs().text_color(p.dim).child(
                            [card.owner.clone(), card.priority.clone()].into_iter().flatten().collect::<Vec<_>>().join(" · "),
                        )),
                );
            }
            cols = cols.child(col);
        }
        cols.into_any_element()
    }
}

fn dir(f: impl FnOnce()) -> bool {
    f();
    true
}

impl Focusable for PanesView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for PanesView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        forget(&self.rects, A_ROOT..A_END);
        a11y::request(window, cx);
        let mut shown = HashSet::new();
        let area = match self.tiles.zoomed.and_then(|z| self.tiles.tile(z).cloned()) {
            Some(t) => self.tile(&t, &mut shown, cx),
            None => {
                let root = self.tiles.root.clone();
                self.node(&root, &mut shown, cx)
            }
        };
        // a native view whose tile isn't drawn now (closed, or another zoomed) is taken from the host
        if let Some(host) = self.native.clone() {
            for gone in self.placed.difference(&shown) {
                host.borrow_mut().remove(gone);
            }
        }
        self.placed = shown;
        div()
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .track_focus(&self.focus)
            .child(track(&self.rects, A_ROOT))
            .child(self.bar(cx))
            .child(div().flex_1().min_h_0().p_1().child(area))
    }
}

impl Screen for PanesView {
    fn rects(&self) -> Rects {
        self.rects.clone()
    }

    fn focus(&self, window: &Window, _cx: &App) -> Option<NodeId> {
        self.focus.is_focused(window).then_some(NodeId(A_TILE0 + place(self.tiles.focused) * 10 + T_TILE))
    }

    fn fragment(&self, _cx: &App) -> Fragment {
        let rects = self.rects.borrow();
        let mut nodes: Vec<(NodeId, Node)> = vec![];
        let mut root_children: Vec<NodeId> = vec![];
        let put = |nodes: &mut Vec<(NodeId, Node)>, id: u64, role: Role, label: String, click: bool| -> Option<NodeId> {
            let b = rects.get(&id)?;
            let mut n = Node::new(role);
            n.set_label(label);
            if click {
                n.add_action(A11yAction::Click);
            }
            n.set_bounds(arect(*b));
            nodes.push((NodeId(id), n));
            Some(NodeId(id))
        };
        for (i, pane) in self.available.iter().enumerate() {
            if let Some(n) = put(&mut nodes, A_OPEN0 + i.min(29) as u64, Role::Button, format!("Open {}", content::title(pane)), true) {
                root_children.push(n);
            }
        }
        for (id, label) in [(A_SPLIT_H, "Split right"), (A_SPLIT_V, "Split down"), (A_REOPEN, "Reopen the closed pane")] {
            if let Some(n) = put(&mut nodes, id, Role::Button, label.into(), true) {
                root_children.push(n);
            }
        }
        let mut tile_nodes: Vec<(u64, Vec<NodeId>, String, bool)> = vec![];
        for t in self.tiles.leaves() {
            let s = place(t.id);
            let base = A_TILE0 + s * 10;
            let title = match &t.content {
                Content::Empty | Content::Host(_) => "New pane".to_string(),
                Content::Extension(p) => content::title(p),
            };
            let mut kids = vec![];
            for (k, label) in [(T_LEFT, "Move left"), (T_RIGHT, "Move right"), (T_ZOOM, "Zoom"), (T_CLOSE, "Close")] {
                if let Some(n) = put(&mut nodes, base + k, Role::Button, format!("{label}: {title}"), true) {
                    kids.push(n);
                }
            }
            if let Some(n) = put(&mut nodes, base + T_SLOT, Role::GenericContainer, format!("{title}: native view"), false) {
                kids.push(n);
            }
            let mut c = 0;
            while let Some(n) = put(&mut nodes, A_CARD0 + s * 100 + c, Role::ListItem, String::new(), false) {
                kids.push(n);
                c += 1;
            }
            if let Content::Extension(p) = &t.content {
                if let Body::Blocks(lines) = content::body(p) {
                    for (i, l) in lines.iter().take(blocks::NODES).enumerate() {
                        let (role, label) = content::words(l);
                        if let Some(n) = put(&mut nodes, A_BLOCK0 + s * blocks::NODES as u64 + i as u64, block_role(role), label, false) {
                            kids.push(n);
                        }
                    }
                }
            }
            tile_nodes.push((base + T_TILE, kids, title, t.id == self.tiles.focused));
        }
        for (id, kids, title, focused) in tile_nodes {
            if let Some(b) = rects.get(&id) {
                let mut n = Node::new(Role::Pane);
                n.set_label(title);
                n.set_selected(focused);
                n.add_action(A11yAction::Click);
                n.set_bounds(arect(*b));
                n.set_children(kids);
                nodes.push((NodeId(id), n));
                root_children.push(NodeId(id));
            }
        }
        // cards carry their words: the label of a card node is its reference and title
        let labels = self.card_labels();
        for (id, n) in nodes.iter_mut() {
            if (A_CARD0..A_END).contains(&id.0) {
                if let Some(l) = labels.get(&id.0) {
                    n.set_label(l.clone());
                }
            }
        }
        let mut root = Node::new(Role::Group);
        root.set_label("Panes");
        if let Some(b) = rects.get(&A_ROOT) {
            root.set_bounds(arect(*b));
        }
        root.set_children(root_children);
        nodes.push((NodeId(A_ROOT), root));
        Fragment { root: NodeId(A_ROOT), nodes, focus: None }
    }

    fn act(&mut self, req: &accesskit::ActionRequest, cx: &mut Context<Self>) -> bool {
        let id = req.target_node.0;
        if req.action != A11yAction::Click || !(A_ROOT..A_END).contains(&id) {
            return false;
        }
        match id {
            A_SPLIT_H => return self.run("panels.split_right", cx),
            A_SPLIT_V => return self.run("panels.split_down", cx),
            A_REOPEN => return self.run("panels.reopen", cx),
            _ => {}
        }
        if (A_OPEN0..A_OPEN0 + 30).contains(&id) {
            return self.open_nth((id - A_OPEN0) as usize, cx).is_some();
        }
        if (A_TILE0..A_CARD0).contains(&id) {
            let (s, k) = ((id - A_TILE0) / 10, (id - A_TILE0) % 10);
            let Some(tile) = self.tile_with_place(s) else { return false };
            self.tiles.focus(tile);
            match k {
                T_TILE => {}
                T_CLOSE => {
                    self.tiles.close(Some(tile));
                }
                T_LEFT => {
                    if !self.tiles.swap(Dir::Left) {
                        self.tiles.swap(Dir::Up);
                    }
                }
                T_RIGHT => {
                    if !self.tiles.swap(Dir::Right) {
                        self.tiles.swap(Dir::Down);
                    }
                }
                T_ZOOM => self.tiles.toggle_zoom(),
                _ => return false,
            }
            self.focus_changed();
            cx.notify();
            return true;
        }
        false
    }
}

/// a block's role, from the name `content::words` gives it
fn block_role(name: &str) -> Role {
    match name {
        "heading" => Role::Heading,
        "text" => Role::Paragraph,
        "stat" | "empty" | "other" => Role::Label,
        "meter" | "ring" => Role::Meter,
        "table" => Role::Table,
        "chart" | "image" => Role::Image,
        "list" | "timeline" | "checklist" => Role::List,
        "code" | "diff" => Role::Code,
        "tabs" => Role::TabList,
        "form" => Role::Form,
        _ => Role::Group,
    }
}

impl PanesView {
    /// "VEL-29 Rewrite…, james, high" by a card's node id, for the tiles showing a board
    fn card_labels(&self) -> std::collections::HashMap<u64, String> {
        let mut out = std::collections::HashMap::new();
        for t in self.tiles.leaves() {
            if let Content::Extension(p) = &t.content {
                if let Body::Board(b) = content::body(p) {
                    let mut n = 0;
                    for c in b.columns.iter().flat_map(|c| c.cards.iter().map(move |card| (c, card))) {
                        let (col, card) = c;
                        let owner = card.owner.clone().map(|o| format!(", {o}")).unwrap_or_default();
                        out.insert(A_CARD0 + place(t.id) * 100 + n.min(99), format!("{} {}, {}{owner}", card.reference, card.title, col.name));
                        n += 1;
                    }
                }
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{TestAppContext, point, px, size};
    use next_board::pb;
    use std::cell::RefCell;
    use std::rc::Rc;

    #[derive(Default)]
    struct Log {
        placed: Vec<(String, bool)>,
        removed: Vec<String>,
        released: usize,
        taken: Vec<String>,
    }

    struct Host(Rc<RefCell<Log>>);

    impl slot::NativeHost for Host {
        fn place(&mut self, pane: &str, _: PaneFormat, _: gpui::Bounds<gpui::Pixels>, visible: bool) {
            self.0.borrow_mut().placed.push((pane.into(), visible));
        }
        fn remove(&mut self, pane: &str) {
            self.0.borrow_mut().removed.push(pane.into());
        }
        fn release_focus(&mut self) {
            self.0.borrow_mut().released += 1;
        }
        fn take_focus(&mut self, pane: &str) {
            self.0.borrow_mut().taken.push(pane.into());
        }
    }

    fn setup(cx: &mut TestAppContext) -> (Entity<PanesView>, &mut gpui::VisualTestContext) {
        cx.update(|cx| next_theme::install(cx, "night"));
        let board = next_board::fixture();
        cx.add_window_view(|_, cx| PanesView::new(board, cx))
    }

    fn draw(v: &Entity<PanesView>, cx: &mut gpui::VisualTestContext) {
        let v = v.clone();
        cx.draw(point(px(0.), px(0.)), size(px(1200.), px(800.)), move |_, _| div().size_full().child(v));
    }

    #[gpui::test]
    fn linear_opens_as_a_board_and_the_rest_open_beside_it(cx: &mut TestAppContext) {
        let (v, cx) = setup(cx);
        v.update(cx, |v, cx| {
            v.open_nth(0, cx);
            v.open_nth(1, cx);
            assert_eq!(v.tiles.count(), 2);
            v.open_nth(0, cx);
            assert_eq!(v.tiles.count(), 2, "one view is one tile");
        });
        draw(&v, cx);
        let frag = v.read_with(cx, |v, cx| v.fragment(cx));
        let ids: Vec<u64> = frag.nodes.iter().map(|(i, _)| i.0).collect();
        assert!(ids.iter().all(|i| (130_000..140_000).contains(i)), "inside this view's node range: {ids:?}");
        assert!(ids.iter().any(|i| *i >= A_CARD0 && *i < A_END), "cards are in the tree");
    }

    #[gpui::test]
    fn the_actions_open_split_close_and_reopen(cx: &mut TestAppContext) {
        let (v, cx) = setup(cx);
        v.update(cx, |v, cx| {
            v.open_nth(0, cx);
            assert!(v.run("panels.split_right", cx));
            assert_eq!(v.tiles.count(), 2);
            assert!(v.run("panels.close", cx));
            assert_eq!(v.tiles.count(), 1);
            assert!(v.run("panels.close", cx), "the last pane closes to an empty tile");
            assert!(v.run("panels.reopen", cx));
            assert_eq!(v.tiles.leaves()[0].content.key().as_deref(), Some("pane_1"));
            assert!(!v.run("thread.next", cx), "not this view's");
        });
    }

    #[gpui::test]
    fn the_accessibility_clicks_do_what_the_buttons_do(cx: &mut TestAppContext) {
        let (v, cx) = setup(cx);
        draw(&v, cx);
        let click = |id: u64| accesskit::ActionRequest {
            action: A11yAction::Click,
            target_node: NodeId(id),
            target_tree: accesskit::TreeId::ROOT,
            data: None,
        };
        v.update(cx, |v, cx| {
            assert!(v.act(&click(A_OPEN0 + 1), cx), "Open GitHub");
            assert_eq!(v.tiles.count(), 2, "beside Linear");
            assert!(v.act(&click(A_OPEN0), cx), "Linear is open already: it comes forward");
            assert_eq!(v.tiles.count(), 2);
            assert!(v.act(&click(A_SPLIT_V), cx));
            assert_eq!(v.tiles.count(), 3);
            assert!(!v.act(&click(50_000), cx), "another screen's");
        });
    }

    #[gpui::test]
    fn a_native_slot_reports_its_bounds_hides_for_an_overlay_and_leaves_with_its_tile(cx: &mut TestAppContext) {
        let (v, cx) = setup(cx);
        let log = Rc::new(RefCell::new(Log::default()));
        v.update(cx, |v, cx| {
            v.set_native(Rc::new(RefCell::new(Host(log.clone()))), cx);
            v.open_nth(2, cx); // the page pane
        });
        assert_eq!(log.borrow().taken, ["pane_3"], "a native tile in front has the key view");
        draw(&v, cx);
        assert_eq!(log.borrow().placed.last(), Some(&("pane_3".to_string(), true)), "bounds each frame");
        v.update(cx, |v, cx| v.set_overlay(true, cx));
        draw(&v, cx);
        assert_eq!(log.borrow().placed.last(), Some(&("pane_3".to_string(), false)), "hidden while a menu is open");
        v.update(cx, |v, cx| v.set_overlay(false, cx));
        draw(&v, cx);
        assert_eq!(log.borrow().placed.last(), Some(&("pane_3".to_string(), true)));
        v.update(cx, |v, cx| {
            v.run("panels.close", cx);
        });
        assert!(log.borrow().released >= 1, "the key view goes back to GPUI");
        draw(&v, cx);
        assert_eq!(log.borrow().removed, ["pane_3"]);
    }

    #[gpui::test]
    fn a_blocks_pane_draws_its_chart_list_code_and_image_not_the_fallback(cx: &mut TestAppContext) {
        let (v, cx) = setup(cx);
        let last = v.read_with(cx, |v, _| v.available.len() - 1);
        v.update(cx, |v, cx| {
            v.tiles.close(None);
            v.open_nth(last, cx); // Release 18: every kind
            v.run("panels.zoom", cx);
        });
        draw(&v, cx);
        let frag = v.read_with(cx, |v, cx| v.fragment(cx));
        let ids: Vec<u64> = frag.nodes.iter().map(|(i, _)| i.0).collect();
        assert!(ids.iter().all(|i| (130_000..140_000).contains(i)), "inside this view's node range: {ids:?}");
        let blocks: Vec<(Role, String)> = frag
            .nodes
            .iter()
            .filter(|(i, _)| (A_BLOCK0..A_BLOCK0 + 1800).contains(&i.0))
            .map(|(_, n)| (n.role(), n.label().unwrap_or_default().to_string()))
            .collect();
        assert_eq!(blocks.len(), 16, "a node for each block drawn: {blocks:?}");
        let has = |role: Role, words: &str| blocks.iter().any(|(r, l)| *r == role && l.contains(words));
        assert!(has(Role::Image, "Runs") && has(Role::Image, "Mon, 12"), "the chart: {blocks:?}");
        assert!(has(Role::Table, "Android, fail"), "the table");
        assert!(has(Role::List, "MB-12 Ship the GPUI app"), "the list");
        assert!(has(Role::Code, "src/main.rs"), "the code");
        assert!(!blocks.iter().any(|(_, l)| l.contains("not drawn here yet")), "nothing falls back");
        // each was laid out with a height of its own, and the image is next-posts' file tile
        let (heights, file) = v.read_with(cx, |v, _| {
            let r = v.rects.borrow();
            let place = place(v.tiles.focused) * blocks::NODES as u64;
            let h = |n: u64| r.get(&(A_BLOCK0 + place + n)).map(|b| f32::from(b.size.height)).unwrap_or(0.);
            ([h(3), h(4), h(5), h(8)], v.posts.rects.borrow().contains_key(&(139_900 + next_posts::blocks::OFF_FILE)))
        });
        assert!(heights[0] > 60. && heights[1] > 100., "the table and the bars are drawn, not a line of text: {heights:?}");
        assert!(heights[2] > 30. && heights[3] > 40., "the list's two rows and the code's three lines: {heights:?}");
        assert!(file, "the image tile is next-posts' files drawer's");
    }

    #[test]
    fn a_pane_with_no_id_is_one_view_by_its_extension_and_name() {
        let mut p = pb::Pane::default();
        p.open = "board".into();
        assert_eq!(tiles::pane_key(&p), ":board");
    }

    #[gpui::test]
    fn the_trees_focus_is_the_focused_tile_while_the_panes_have_it(cx: &mut TestAppContext) {
        let (v, cx) = setup(cx);
        cx.update(|window, cx| {
            next_ui::a11y::attach_untethered(window, cx, "test");
            next_ui::a11y::add_screen(cx, &v);
            window.focus(&v.read(cx).focus);
        });
        draw(&v, cx);
        let want = v.read_with(cx, |v, _| NodeId(A_TILE0 + place(v.tiles.focused) * 10 + T_TILE));
        cx.update(|window, cx| {
            let got = next_ui::a11y::focused(cx, window);
            assert_ne!(got, NodeId(0));
            assert_eq!(got, want);
        });
    }
}
