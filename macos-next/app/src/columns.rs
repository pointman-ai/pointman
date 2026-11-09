//! The sidebar and the middle column as views of their own (VEL-56 round 5). Root drew them again on every frame it
//! was dirty (a hover, a key in the reply box, a channel switch): that was the 6.8 ms floor. Each is a cached view now,
//! drawn again only when its `sig` (what it shows, hashed by Root each frame) changes or its own list scrolls.

use gpui::{AnyElement, ClickEvent, Context, ElementId, Entity, IntoElement, Render, SharedString, WeakEntity, Window, div, prelude::*};
use next_theme::Palette;
use next_theme::tokens::{Shell, Space, TypeStyle, Typed, pt};

use crate::root::Root;

/// A column's part of the window's toolbar, over the theme's sky (MainWindow.swift: the title bar is see-through, 52 pt):
/// the column's title and subtitle (its `navigationTitle` and `navigationSubtitle`), then its buttons at the end. A
/// double-click on it zooms the window, as a title bar's does. `lights`: the traffic lights are over its start (the
/// leftmost column), so it leaves them room.
pub fn toolbar(
    id: impl Into<ElementId>,
    p: &Palette,
    title: Option<SharedString>,
    subtitle: Option<SharedString>,
    trailing: Vec<AnyElement>,
    lights: bool,
) -> AnyElement {
    div()
        .id(id)
        .relative()
        .flex_none()
        .h(pt(Shell::TOOLBAR))
        .w_full()
        .flex()
        .items_center()
        .gap(pt(Space::S))
        .pl(pt(if lights { Shell::LIGHTS_ROOM } else { Space::L }))
        .pr(pt(Space::M))
        .on_click(|e: &ClickEvent, window, _| {
            if e.click_count() == 2 {
                window.titlebar_double_click();
            }
        })
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .when_some(title, |d, t| d.child(div().typed(TypeStyle::Title3, p).text_color(p.text).truncate().child(t)))
                .when_some(subtitle, |d, s| d.child(div().typed(TypeStyle::Caption, p).text_color(p.dim).truncate().child(s))),
        )
        .children(trailing)
        .into_any_element()
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Which {
    Side,
    Middle,
}

pub struct Column {
    root: WeakEntity<Root>,
    which: Which,
    sig: u64,
}

impl Column {
    pub fn new(root: WeakEntity<Root>, which: Which) -> Column {
        Column { root, which, sig: 0 }
    }

    /// Tells the column what Root would show it now. Returns whether that changed: then the column is drawn fresh this
    /// frame (a cached view is only marked dirty for the next frame by a notify), and cached again once it holds still.
    pub fn show(this: &Entity<Column>, sig: u64, cx: &mut gpui::App) -> bool {
        this.update(cx, |c, _| std::mem::replace(&mut c.sig, sig) != sig)
    }
}

impl Render for Column {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        gpui::frame_stats::count(match self.which {
            Which::Side => "Column: sidebar rebuilt",
            Which::Middle => "Column: middle rebuilt",
        });
        let which = self.which;
        match self.root.upgrade() {
            Some(root) => root.update(cx, |r, cx| -> AnyElement {
                match which {
                    Which::Side => r.sidebar_element(cx),
                    Which::Middle => r.middle_element(cx),
                }
            }),
            None => div().into_any_element(),
        }
    }
}
