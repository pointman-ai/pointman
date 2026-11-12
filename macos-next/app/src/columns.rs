//! The sidebar and the middle column as views of their own (VEL-56 round 5). Root drew them again on every frame it
//! was dirty (a hover, a key in the reply box, a channel switch): that was the 6.8 ms floor. Each is a cached view now,
//! drawn again only when its `sig` (what it shows, hashed by Root each frame) changes or its own list scrolls.

use gpui::{AnyElement, ClickEvent, Context, ElementId, Entity, IntoElement, Render, SharedString, WeakEntity, Window, div, prelude::*};
use next_theme::Palette;
use next_theme::tokens::{Fill, Parts, Radius, Shell, Space, TypeStyle, Typed, alpha, pt};

use crate::root::Root;

/// what a toolbar's title starts from over its words' own width (see `toolbar_measured`)
const TITLE_SLACK: f32 = 8.;

/// A column's part of the window's toolbar, over the theme's sky (MainWindow.swift: the title bar is see-through, 52 pt):
/// the column's title and subtitle (its `navigationTitle` and `navigationSubtitle`), then its buttons at the end. A
/// double-click on it zooms the window, as a title bar's does. `lights`: it's the leftmost column, so it leaves the
/// traffic lights room and has the sidebar's switch after them, where the Mac app's split view keeps it.
pub fn toolbar(
    id: impl Into<ElementId>,
    p: &Palette,
    title: Option<SharedString>,
    subtitle: Option<SharedString>,
    trailing: Vec<AnyElement>,
    lights: bool,
) -> AnyElement {
    toolbar_measured(id, p, title, subtitle, trailing, lights, None)
}

/// `toolbar`, keeping where its title's words end in `rects` at `title_at` (the words' own width, not the room they're
/// given): a screen's band keeps the ⌘K bar clear of them (search::bar_room).
pub fn toolbar_measured(
    id: impl Into<ElementId>,
    p: &Palette,
    title: Option<SharedString>,
    subtitle: Option<SharedString>,
    trailing: Vec<AnyElement>,
    lights: bool,
    title_at: Option<(&next_ui::Rects, u64)>,
) -> AnyElement {
    let title_at = title_at.map(|(r, id)| next_ui::track(r, id));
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
        .when(lights, |d| d.child(sidebar_switch(p)))
        .child(
            // as wide as its words where there's room (flex_auto: they're its size to start from), so a trailing item
            // that gives way first (the call's pill) does before the title is cut; the column's other items keep theirs
            div()
                .relative()
                .flex_auto()
                .min_w_0()
                .flex()
                .flex_col()
                .when_some(title, |d, t| {
                    let d = d.child(div().typed(TypeStyle::Title3, p).text_color(p.text).truncate().child(t.clone()));
                    // unseen and 0 high, the words and TITLE_SLACK more: the width the title starts from, so where a
                    // trailing item gives way first the words keep room for gpui's truncate_line, which adds up the
                    // letters unkerned, a little over the width they're laid out at
                    let d = d.child(
                        div()
                            .h(gpui::px(0.))
                            .overflow_hidden()
                            .pr(pt(TITLE_SLACK))
                            .typed(TypeStyle::Title3, p)
                            .whitespace_nowrap()
                            .text_color(gpui::transparent_black())
                            .child(t.clone()),
                    );
                    // where the words end is measured on an unseen copy as wide as they are, down to the column's
                    // width: the words themselves stay as wide as the column. Sized to their own width they'd be cut,
                    // as gpui's truncate_line adds up the letters unkerned, a few px over the kerned width the words
                    // are laid out at ("Workflo…" at 200%)
                    d.when_some(title_at, |d, at| {
                        d.child(
                            div()
                                .absolute()
                                .top_0()
                                .left_0()
                                .max_w_full()
                                .typed(TypeStyle::Title3, p)
                                .whitespace_nowrap()
                                .text_color(gpui::transparent_black())
                                .child(t)
                                .child(at),
                        )
                    })
                })
                .when_some(subtitle, |d, s| d.child(div().typed(TypeStyle::Caption, p).text_color(p.dim).truncate().child(s))),
        )
        .children(trailing)
        .into_any_element()
}

/// The sidebar's own part of the toolbar, in its card (from the card's left edge): room for the traffic lights, then
/// its buttons at its right end and the sidebar's switch last, as macOS 26 lays out a shown sidebar's (the Mac app's
/// stills: New's + and its menu's chevron, then the switch). Folded away, the switch moves beside the lights, on the
/// list's part (`toolbar`'s `lights`).
pub fn sidebar_toolbar(id: impl Into<ElementId>, p: &Palette, trailing: Vec<AnyElement>) -> AnyElement {
    div()
        .id(id)
        .relative()
        .flex_none()
        .h(pt(Shell::TOOLBAR))
        .w_full()
        .flex()
        .items_center()
        .justify_end()
        .gap(pt(Space::S))
        .pl(pt(Shell::LIGHTS_ROOM - Shell::SIDEBAR_INSET))
        .pr(pt(Space::M))
        .on_click(|e: &ClickEvent, window, _| {
            if e.click_count() == 2 {
                window.titlebar_double_click();
            }
        })
        .children(trailing)
        .child(sidebar_switch(p))
        .into_any_element()
}

/// A toolbar item's glass (macOS 26: a capsule of the window's own fill, a hairline round it and a soft shadow by day),
/// round a button or a group of them: the thread's More, the list's New Thread and Mark All Read. Its shadow drops
/// `GLASS_SHADOW_Y` and blurs `GLASS_SHADOW_BLUR` (mac-main-light.png).
pub fn glass(p: &Palette, items: Vec<AnyElement>) -> gpui::Div {
    let grey = Fill::GLASS.of(p);
    let shadow = Fill::GLASS_SHADOW.of(p);
    div()
        .flex_none()
        .flex()
        .items_center()
        .rounded_full()
        .bg(gpui::Rgba { r: grey, g: grey, b: grey, a: 1. })
        .border_1()
        .border_color(alpha(p.text, Fill::GLASS_EDGE.of(p)))
        .when(shadow > 0., |d| {
            d.shadow(vec![gpui::BoxShadow {
                color: gpui::hsla(0., 0., 0., shadow),
                offset: gpui::point(gpui::px(0.), gpui::px(GLASS_SHADOW_Y)),
                blur_radius: gpui::px(GLASS_SHADOW_BLUR),
                spread_radius: gpui::px(0.),
            }])
        })
        .children(items)
}

/// the glass's shadow: how far it drops and how wide it blurs, in points
const GLASS_SHADOW_Y: f32 = 1.;
const GLASS_SHADOW_BLUR: f32 = 6.;

/// The sidebar's switch (⌃⌘S, View › Show Sidebar)
fn sidebar_switch(p: &Palette) -> gpui::Stateful<gpui::Div> {
    button("toolbar-sidebar", "sidebar.left", p, |window, cx| {
        window.dispatch_action(Box::new(crate::menus::Run { id: "view.sidebar".into() }), cx)
    })
}

/// A toolbar's icon button: its SF Symbol, at least 24 pt, a soft fill under the pointer and the hand (Tokens.swift
/// HoverTarget).
pub fn button(
    id: impl Into<ElementId>,
    symbol: &'static str,
    p: &Palette,
    click: impl Fn(&mut Window, &mut gpui::App) + 'static,
) -> gpui::Stateful<gpui::Div> {
    let hover = alpha(p.text, Fill::HOVER_TARGET);
    div()
        .id(id)
        .flex_none()
        .size(pt(Parts::HOVER_TARGET))
        .flex()
        .items_center()
        .justify_center()
        .rounded(pt(Radius::CHIP))
        .cursor_pointer()
        .hover(move |d| d.bg(hover))
        .child(next_theme::icon(symbol).color(p.text))
        .on_click(move |_, window, cx| {
            cx.stop_propagation();
            click(window, cx)
        })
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
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        gpui::frame_stats::count(match self.which {
            Which::Side => "Column: sidebar rebuilt",
            Which::Middle => "Column: middle rebuilt",
        });
        let which = self.which;
        match self.root.upgrade() {
            Some(root) => root.update(cx, |r, cx| -> AnyElement {
                match which {
                    Which::Side => r.sidebar_element(window.is_window_active(), cx),
                    Which::Middle => r.middle_element(cx),
                }
            }),
            None => div().into_any_element(),
        }
    }
}
