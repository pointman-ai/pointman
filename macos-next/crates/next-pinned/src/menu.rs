//! A pin's row menu (VEL-104), as PinnedListView.swift's: right-clicked, or VoiceOver's Show Menu on it: Open Post (a
//! side pin's Open Side Thread), then Unpin under a line. In the accessibility tree a Menu of MenuItems, the first with
//! the focus; a click outside, or Esc, closes it.

use gpui::{AnyElement, Context, Pixels, Point, div, prelude::*, px};
use next_theme::palette;
use next_theme::tokens::{self, Fill, Radius, Space, pt};
use next_ui::accesskit::{Action as A11yAction, Node, NodeId, Role};
use next_ui::{arect, track};

use crate::{A_ROW0, PinnedEvent, PinnedView};

/// the menu's node ids: the menu, then its items
pub const A_MENU: u64 = 229_000;
const A_MENU_END: u64 = 229_010;

/// Its items for a pin: their words and whether a line goes over it.
pub fn items(side: bool) -> [(&'static str, bool); 2] {
    [(if side { "Open Side Thread" } else { "Open Post" }, false), ("Unpin", true)]
}

/// Whether `id` is the menu's or one of its items.
pub(crate) fn owns(id: u64) -> bool {
    (A_MENU..A_MENU_END).contains(&id)
}

impl PinnedView {
    /// A row right-clicked: its menu there, the row selected.
    pub fn open_menu(&mut self, post: &str, at: Point<Pixels>, cx: &mut Context<Self>) {
        self.selected = Some(post.to_string());
        self.menu = Some((post.to_string(), at));
        cx.notify();
    }

    /// VoiceOver's Show Menu on row `ix`: its menu over the row.
    pub(crate) fn show_menu(&mut self, ix: usize, cx: &mut Context<Self>) -> bool {
        let Some(post) = self.pins().get(ix).map(|p| p.post.clone()) else { return false };
        let at = self.rects.borrow().get(&(A_ROW0 + ix as u64)).map(|b| gpui::point(b.origin.x + px(60.), b.origin.y + b.size.height / 2.)).unwrap_or_default();
        self.open_menu(&post, at, cx);
        true
    }

    /// Item `i` of the open menu: Open (as ↩) or Unpin (as ⌫); the menu closes.
    pub(crate) fn menu_run(&mut self, i: usize, cx: &mut Context<Self>) {
        let Some((post, _)) = self.menu.take() else { return };
        match i {
            0 => self.open(&post, cx),
            1 => cx.emit(PinnedEvent::Unpin { post }),
            _ => {}
        }
        cx.notify();
    }

    /// A press from the tree on one of its items.
    pub(crate) fn menu_press(&mut self, id: u64, cx: &mut Context<Self>) -> bool {
        if self.menu.is_none() || id <= A_MENU {
            return false;
        }
        self.menu_run((id - A_MENU - 1) as usize, cx);
        true
    }

    /// The open menu's nodes, and the item with the focus.
    pub(crate) fn menu_nodes(&self, nodes: &mut Vec<(NodeId, Node)>, kids: &mut Vec<NodeId>) -> Option<NodeId> {
        let (post, _) = self.menu.as_ref()?;
        let side = self.pins().iter().find(|p| &p.post == post).is_some_and(|p| p.side);
        let rects = self.rects.borrow();
        let mut its = vec![];
        for (i, (words, _)) in items(side).into_iter().enumerate() {
            let id = A_MENU + 1 + i as u64;
            let mut n = Node::new(Role::MenuItem);
            n.set_label(words);
            n.add_action(A11yAction::Click);
            if let Some(b) = rects.get(&id) {
                n.set_bounds(arect(*b));
            }
            nodes.push((NodeId(id), n));
            its.push(NodeId(id));
        }
        let first = its.first().copied();
        let mut m = Node::new(Role::Menu);
        m.set_label("Pin");
        if let Some(b) = rects.get(&A_MENU) {
            m.set_bounds(arect(*b));
        }
        m.set_children(its);
        nodes.push((NodeId(A_MENU), m));
        kids.push(NodeId(A_MENU));
        first
    }

    /// The open menu over the panel, closed by a click outside it.
    pub(crate) fn menu_el(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (post, at) = self.menu.clone()?;
        let side = self.pins().iter().find(|p| p.post == post).is_some_and(|p| p.side);
        let p = palette(cx).clone();
        let mut rows = vec![];
        for (i, (words, line)) in items(side).into_iter().enumerate() {
            if line {
                rows.push(div().my(pt(Space::XS)).h(px(1.)).bg(p.edge).into_any_element());
            }
            rows.push(
                div()
                    .id(("pinned-menu-item", i))
                    .relative()
                    .child(track(&self.rects, A_MENU + 1 + i as u64))
                    .px(pt(Space::S))
                    .py(pt(Space::XS))
                    .rounded(pt(Radius::CHIP))
                    .cursor_pointer()
                    .whitespace_nowrap()
                    .hover(|d| d.bg(tokens::alpha(p.accent, Fill::CHIP)))
                    .child(words)
                    .on_click(cx.listener(move |v, _, _, cx| v.menu_run(i, cx)))
                    .into_any_element(),
            );
        }
        Some(
            div()
                .id("pinned-menu-away")
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .on_mouse_down(gpui::MouseButton::Left, cx.listener(|v, _, _, cx| {
                    v.menu = None;
                    cx.notify();
                }))
                .child(
                    div()
                        .id("pinned-menu")
                        .occlude()
                        .absolute()
                        .child(track(&self.rects, A_MENU))
                        .left(at.x)
                        .top(at.y)
                        .min_w(pt(160.))
                        .p(pt(Space::XS))
                        .rounded(pt(Radius::CONTROL))
                        .border_1()
                        .border_color(p.edge)
                        .bg(p.surface)
                        .shadow_md()
                        .text_color(p.text)
                        .children(rows),
                )
                .into_any_element(),
        )
    }
}

impl PinnedView {
    /// The stale banner (PinnedListView.swift's StaleBanner): over the pins already here when the last read of them
    /// failed, in core's words, with Retry, which reads them again.
    pub(crate) fn stale_el(&self, p: &next_theme::Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.loaded() {
            return None;
        }
        let next_board::ListLoad::Failed { why, offline } = self.board.borrow().pins_load() else { return None };
        let retry = cx.listener(|v: &mut PinnedView, _: &gpui::ClickEvent, _, cx| {
            v.board.borrow_mut().reload_pins();
            v.reload(cx);
        });
        Some(next_ui::stale_banner("pinned-stale", &why, offline, p, retry).into_any_element())
    }
}
