//! VEL-105 step 7 (dd-machines): the rows' right-click menus, as the Swift apps'. A failed run's problem has what it
//! names (MachineHealth.swift's `refs`, MacView.swift's `RefMenuItems`): Open <agent>'s run · failed, Open @<agent>. A
//! machine has Keep Awake Settings… (ThreadListView.swift's MachinesListView). Right-clicked, or VoiceOver's Show Menu
//! on the row: a Menu of MenuItems in the accessibility tree, the first with the focus; a click outside, or Esc,
//! closes it. Built as Pinned's row menu (next-pinned's menu.rs).

use gpui::{AnyElement, Context, Pixels, Point, div, point, prelude::*, px};
use next_theme::palette;
use next_theme::tokens::{self, Fill, Radius, Space, pt};
use next_ui::accesskit::{Action as A11yAction, Node, NodeId, Role};
use next_ui::{arect, track};

use crate::model::AWAKE_ITEM;
use crate::{A_ROOT, MachinesEvent, MachinesView, Stop};

/// the menu's node ids: the menu, then its items
pub const A_MENU: u64 = 230_500;
const A_MENU_END: u64 = 230_520;

/// What one of its items does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Item {
    /// a link the window opens (a run, a member): its words and the link
    Link(String, String),
    /// the machine's page in Settings › Machines
    KeepAwake,
}

impl Item {
    pub fn words(&self) -> String {
        match self {
            Item::Link(words, _) => words.clone(),
            Item::KeepAwake => "Keep Awake Settings…".into(),
        }
    }
}

/// Whether `id` is the menu's or one of its items.
pub(crate) fn owns(id: u64) -> bool {
    (A_MENU..A_MENU_END).contains(&id)
}

impl MachinesView {
    /// A row's menu: a problem's links, a machine's Keep Awake Settings…; none for the rest.
    pub fn menu_items(&self, stop: &Stop) -> Vec<Item> {
        match stop {
            Stop::Problem(id) => self
                .shown
                .problems
                .iter()
                .find(|p| &p.id == id)
                .map(|p| p.refs.iter().map(|(w, l)| Item::Link(w.clone(), l.clone())).collect())
                .unwrap_or_default(),
            Stop::Machine(_) => vec![Item::KeepAwake],
            _ => vec![],
        }
    }

    /// A row right-clicked at `at` (the window's): its menu there, the row picked. Nothing for a row with no menu.
    pub fn open_menu(&mut self, stop: Stop, at: Point<Pixels>, cx: &mut Context<Self>) {
        if self.menu_items(&stop).is_empty() {
            return;
        }
        // the menu is drawn in the panel, so it's placed from the panel's corner
        let o = self.rects.borrow().get(&A_ROOT).map(|b| b.origin).unwrap_or_default();
        self.at = Some(stop.clone());
        self.menu = Some((stop, point(at.x - o.x, at.y - o.y)));
        cx.notify();
    }

    /// VoiceOver's Show Menu on a row's node: its menu over the row.
    pub(crate) fn show_menu(&mut self, id: u64, cx: &mut Context<Self>) -> bool {
        let Some(stop) = self.stops().into_iter().find(|s| self.node_of(s) == Some(id)) else { return false };
        let Some(b) = self.rects.borrow().get(&id).copied() else { return false };
        self.open_menu(stop, point(b.origin.x + px(60.), b.origin.y + b.size.height / 2.), cx);
        self.menu.is_some()
    }

    /// Item `i` of the open menu: its link (the window opens it), or the machine's keep-awake settings; the menu closes.
    pub(crate) fn menu_run(&mut self, i: usize, cx: &mut Context<Self>) {
        let Some((stop, _)) = self.menu.take() else { return };
        match self.menu_items(&stop).get(i) {
            Some(Item::Link(_, link)) => cx.emit(MachinesEvent::OpenLink { link: link.clone() }),
            Some(Item::KeepAwake) => cx.emit(MachinesEvent::OpenSettings { item: AWAKE_ITEM.into() }),
            None => {}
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
        let (stop, _) = self.menu.as_ref()?;
        let rects = self.rects.borrow();
        let mut its = vec![];
        for (i, item) in self.menu_items(stop).into_iter().enumerate() {
            let id = A_MENU + 1 + i as u64;
            let mut n = Node::new(Role::MenuItem);
            n.set_label(item.words());
            n.add_action(A11yAction::Click);
            if let Some(b) = rects.get(&id) {
                n.set_bounds(arect(*b));
            }
            nodes.push((NodeId(id), n));
            its.push(NodeId(id));
        }
        let first = its.first().copied();
        let mut m = Node::new(Role::Menu);
        m.set_label(match stop {
            Stop::Machine(name) => name.clone(),
            _ => "Problem".into(),
        });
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
        let (stop, at) = self.menu.clone()?;
        let p = palette(cx).clone();
        let mut rows = vec![];
        for (i, item) in self.menu_items(&stop).into_iter().enumerate() {
            rows.push(
                div()
                    .id(("machines-menu-item", i))
                    .relative()
                    .child(track(&self.rects, A_MENU + 1 + i as u64))
                    .px(pt(Space::S))
                    .py(pt(Space::XS))
                    .rounded(pt(Radius::CHIP))
                    .cursor_pointer()
                    .whitespace_nowrap()
                    .hover(|d| d.bg(tokens::alpha(p.accent, Fill::CHIP)))
                    .child(item.words())
                    .on_click(cx.listener(move |v, _, _, cx| v.menu_run(i, cx)))
                    .into_any_element(),
            );
        }
        Some(
            div()
                .id("machines-menu-away")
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
                        .id("machines-menu")
                        .occlude()
                        .absolute()
                        .child(track(&self.rects, A_MENU))
                        .left(at.x)
                        .top(at.y)
                        .min_w(pt(180.))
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
