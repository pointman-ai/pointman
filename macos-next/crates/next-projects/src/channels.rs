//! A project's channels on its screen (MB-825; loupe: "one list on the project's screen, with the sidebar's channel
//! row; nothing new to design"): the view picker's Channels, every open channel linked to it or to its work, newest
//! activity first, yours or not (next-board's project_channels.rs). ↑ ↓ point at one; ↩ or a click opens it.

use gpui::{AnyElement, Context, FontWeight, IntoElement, ScrollStrategy, div, prelude::*, uniform_list};
use next_board::{Channel, ListLoad, title};
use next_posts::ctx::PostEvent;
use next_theme::tokens::{self, Fill, Parts, Radius, Shell, Space, TypeStyle, Typed, pt};
use next_theme::{Palette, icon};
use next_ui::accesskit::Role;

use crate::ProjectsView;
use crate::comments::CommentEvent;

/// its rows' node ids (+ their place); a project with more lists them all, the tree the first thousand
pub(crate) const A_CHAN0: u64 = 127_000;
const MOST_NODES: usize = 1000;

pub(crate) const NONE: &str = "No channels yet";
pub(crate) const NONE_WHY: &str = "A channel linked to this project or its tasks shows here.";

pub(crate) fn clicks(id: u64) -> bool {
    (A_CHAN0..A_CHAN0 + MOST_NODES as u64).contains(&id)
}

impl ProjectsView {
    /// The open project's channels, as the board has them now; None until core has answered.
    fn its_channels(&self) -> Option<Vec<Channel>> {
        self.board.borrow().project_channels(&self.key)
    }

    /// The channel the keys are on (its id), while it's still listed.
    pub fn picked_channel(&self) -> Option<String> {
        let at = self.channel.as_ref()?;
        self.its_channels()?.into_iter().find(|c| &c.id == at).map(|c| c.id)
    }

    pub(crate) fn step_channel(&mut self, by: isize, cx: &mut Context<Self>) {
        let list = self.its_channels().unwrap_or_default();
        if list.is_empty() {
            return;
        }
        let at = self.channel.as_ref().and_then(|id| list.iter().position(|c| &c.id == id));
        let next = at.map_or(0, |i| i.saturating_add_signed(by).min(list.len() - 1));
        self.channel = Some(list[next].id.clone());
        self.channels_scroll.scroll_to_item(next, ScrollStrategy::Top);
        cx.notify();
    }

    pub(crate) fn open_picked_channel(&mut self, cx: &mut Context<Self>) {
        if let Some(id) = self.picked_channel() {
            self.open_channel(&id, cx);
        }
    }

    /// Opens it as any link to it does (the window's `open_link`).
    fn open_channel(&mut self, id: &str, cx: &mut Context<Self>) {
        self.channel = Some(id.to_string());
        cx.emit(CommentEvent::Post(PostEvent::Open(format!("pm:channel:{id}"))));
        cx.notify();
    }

    pub(crate) fn channel_click(&mut self, id: u64, cx: &mut Context<Self>) -> bool {
        let Some(c) = self.its_channels().and_then(|l| l.get((id - A_CHAN0) as usize).map(|c| c.id.clone())) else { return false };
        self.open_channel(&c, cx);
        true
    }

    pub(crate) fn channels_el(&mut self, p: &Palette, keys: bool, cx: &mut Context<Self>) -> AnyElement {
        let list = self.its_channels();
        let load = self.board.borrow().project_channels_load(&self.key);
        let n = list.as_ref().map_or(0, Vec::len);
        if n == 0 {
            let state = match (&list, load) {
                (_, ListLoad::Failed { why, offline }) => self.load_failed(&why, offline, p, cx),
                (None, _) | (_, ListLoad::Loading) => self.loading(p),
                _ => div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(pt(Space::M))
                    .p(pt(Space::XL))
                    .max_w(pt(420.))
                    .child(icon("text.bubble").size(44.).color(p.dim))
                    .child(div().typed(TypeStyle::Title2, p).font_weight(FontWeight::BOLD).child(NONE))
                    .child(div().typed(TypeStyle::Callout, p).text_color(p.dim).text_center().child(NONE_WHY))
                    .into_any_element(),
            };
            return div().size_full().flex().items_center().justify_center().child(state).into_any_element();
        }
        let p = p.clone();
        uniform_list(
            "projects-channels",
            n,
            cx.processor(move |v: &mut ProjectsView, range: std::ops::Range<usize>, _, cx| {
                let list = v.its_channels().unwrap_or_default();
                let mut rows = vec![];
                for ix in range {
                    if let Some(c) = list.get(ix) {
                        rows.push(v.channel_row(c, ix, keys, &p, cx));
                    }
                }
                rows
            }),
        )
        .track_scroll(self.channels_scroll.clone())
        .size_full()
        .into_any_element()
    }

    /// The sidebar's channel row (the app's `side_item`): its bubble, its name semibold while it has something new and
    /// quiet otherwise, its badge ("@N" in red for mentions of you).
    fn channel_row(&mut self, c: &Channel, ix: usize, keys: bool, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let name = title(c);
        let (unread, mentions) = (c.unread.max(0), c.mentions.max(0));
        let picked = self.channel.as_deref() == Some(c.id.as_str());
        let label = if unread > 0 { format!("{name}, {unread}") } else { name.clone() };
        let tag = (ix < MOST_NODES).then(|| self.node(A_CHAN0 + ix as u64, Role::ListItem, label, picked, true).into_any_element());
        let id = c.id.clone();
        let tint = if keys { p.accent } else { p.highlight };
        let (weight, color) = if unread > 0 { (FontWeight::SEMIBOLD, p.text) } else { (FontWeight::NORMAL, p.dim) };
        let (bg, fg) = if mentions > 0 { (p.alert, p.alert_ink) } else { (p.accent, p.ink) };
        let badge = if mentions > 0 { format!("@{mentions}") } else { format!("{unread}") };
        let row = div()
            .id(("project-channel", ix))
            .relative()
            .flex()
            .items_center()
            .h(pt(Shell::SIDEBAR_ROW))
            .mx(pt(Shell::ROW_INSET))
            .pl(pt(Shell::CHANNEL_LEAD))
            .pr(pt(Shell::ROW_TRAIL))
            .gap(pt(Shell::SIDEBAR_GAP))
            .rounded(pt(Radius::CONTROL))
            .cursor_pointer()
            .when(picked, |d| d.bg(tokens::alpha(tint, Fill::CHIP)))
            .children(tag)
            .child(div().flex_none().w(pt(Shell::SIDEBAR_ICON)).flex().items_center().justify_center().child(icon("text.bubble").color(p.dim)))
            .child(div().flex_1().min_w_0().truncate().typed(TypeStyle::Body, p).font_weight(weight).text_color(color).child(name))
            .when(unread > 0 || mentions > 0, |d| {
                d.child(
                    div()
                        .flex_none()
                        .px(pt(Parts::BADGE_X))
                        .py(pt(Parts::BADGE_Y))
                        .rounded_full()
                        .bg(bg)
                        .text_color(fg)
                        .mono(TypeStyle::Caption2)
                        .font_weight(FontWeight::BOLD)
                        .child(badge),
                )
            })
            .on_click(cx.listener(move |v, _, _, cx| v.open_channel(&id, cx)));
        // a list's rows fill it from edge to edge: the row keeps its inset inside one
        div().w_full().child(row).into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{Entity, Render, TestAppContext, Window};
    use next_ui::a11y::Screen;
    use next_ui::accesskit::{self, Action as A11yAction, NodeId};

    use crate::Tab;

    struct Host(Entity<ProjectsView>);
    impl Render for Host {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().size_full().child(self.0.clone())
        }
    }

    /// Channels lists VEL's, newest first; ↓ points at the first, ↩ opens it, a click (here the tree's) opens its own; a
    /// project with none says so.
    #[gpui::test]
    fn a_projects_channels_are_listed_and_open(cx: &mut TestAppContext) {
        cx.update(|cx| next_theme::install(cx, "day"));
        let (host, cx) = cx.add_window_view(|_, cx| Host(crate::view(next_board::fixture(), cx)));
        let v = host.read_with(cx, |h, _| h.0.clone());
        let opened = std::rc::Rc::new(std::cell::RefCell::new(vec![]));
        let o = opened.clone();
        cx.update(|_, cx| {
            cx.subscribe(&v, move |_, e: &CommentEvent, _| {
                if let CommentEvent::Post(PostEvent::Open(l)) = e {
                    o.borrow_mut().push(l.clone());
                }
            })
            .detach()
        });
        cx.update(|window, cx| window.focus(&v.read(cx).focus));
        v.update(cx, |v, cx| {
            v.open_project("VEL", cx);
            v.set_tab(Tab::Channels, cx);
        });
        cx.update(|window, cx| window.draw(cx).clear());
        let list = v.read_with(cx, |v, _| v.its_channels().expect("the fixture's"));
        assert!(list.iter().any(|c| c.id == "ch_28818"));
        v.read_with(cx, |v, _| {
            assert_eq!(v.page_title(), "VEL · Channels");
            assert!(v.meta[&A_CHAN0].label.starts_with(&title(&list[0])), "{}", v.meta[&A_CHAN0].label);
            assert_eq!(v.picked_channel(), None, "nothing's picked until the keys are");
        });

        cx.simulate_keystrokes("down enter");
        assert_eq!(*opened.borrow(), [format!("pm:channel:{}", list[0].id)]);
        cx.simulate_keystrokes("down");
        v.read_with(cx, |v, _| assert_eq!(v.picked_channel().as_deref(), Some(list[1].id.as_str())));
        cx.simulate_keystrokes("up up");
        v.read_with(cx, |v, _| assert_eq!(v.picked_channel().as_deref(), Some(list[0].id.as_str()), "it stops at the top"));

        let press = accesskit::ActionRequest { action: A11yAction::Click, target_tree: accesskit::TreeId::ROOT, target_node: NodeId(A_CHAN0 + 1), data: None };
        v.update(cx, |v, cx| assert!(v.act(&press, cx)));
        assert_eq!(opened.borrow().last(), Some(&format!("pm:channel:{}", list[1].id)));

        v.update(cx, |v, cx| {
            v.open_project("GTM", cx);
            v.set_tab(Tab::Channels, cx);
        });
        cx.update(|window, cx| window.draw(cx).clear());
        v.read_with(cx, |v, _| assert!(!v.meta.contains_key(&A_CHAN0), "GTM has none"));
    }
}
