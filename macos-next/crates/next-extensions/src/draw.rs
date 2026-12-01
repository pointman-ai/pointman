//! The extensions manager, drawn: the header, the filters (a rail, or chips), the grid of cards and a page (lib.rs has
//! what they say and do).

use std::path::PathBuf;

use gpui::{AnyElement, Context, Div, FontWeight, IntoElement, Render, SharedString, Stateful, Window, canvas, div, img, point, prelude::*, px};
use next_board::Extension;
use next_board::extensions::{self as words, Badge, Step};
use next_theme::tokens::{Fill, Parts, Radius, Space, TypeStyle, Typed, alpha, over, pt};
use next_theme::{Palette, icon, palette};
use next_ui::{a11y, forget, stale_banner, track};

use crate::page::{Button, Line, Stop};
use crate::*;

/// the rail's width; a page's beside the grid; a page's words, at most
const RAIL: f32 = 180.;
const PAGE_BESIDE: f32 = 520.;
const PAGE_WIDTH: f32 = 720.;
/// a card's icon, with its ring; a page's
const ICON: f32 = 44.;
const PAGE_ICON: f32 = 64.;
/// the hairlines between cards: the text's colour this faint
const SEPARATOR: f32 = 0.1;

/// The letters in place of an icon: its name's first letters, two at most (Marketplace.monogram).
pub fn monogram(name: &str, id: &str) -> String {
    let letters: String = name.split(|c: char| !c.is_alphanumeric()).filter_map(|w| w.chars().next()).take(2).collect();
    let letters = if letters.is_empty() { id.chars().take(1).collect() } else { letters };
    letters.to_uppercase()
}

/// A squircle's corner, as a share of its side: an app icon's (VEL-216).
const SQUIRCLE: f32 = 0.225;

/// Its icon: the marketplace's, shrunk to the slot's own pixels (`px` a point's, VEL-221) and clipped to the squircle
/// (each icon.png is meant to be its own on see-through corners: VEL-216), else its letters on a squircle with a thin
/// ring, the same shape.
fn face(e: &Extension, icon: Option<PathBuf>, size: f32, px: f32, p: &Palette) -> Div {
    let slot = div().flex_none().size(pt(size));
    match icon.and_then(|path| crate::sharp::icon(&path, (size * px).round() as u32)) {
        Some(drawn) => slot.child(img(drawn).size_full().rounded(pt(size * SQUIRCLE))),
        None => slot
            .rounded(pt(size * SQUIRCLE))
            .border_1()
            .border_color(p.edge)
            .bg(p.quaternary)
            .flex()
            .items_center()
            .justify_center()
            .typed(if size > ICON { TypeStyle::Title2 } else { TypeStyle::Headline }, p)
            .text_color(p.dim)
            .child(monogram(&e.name, &e.id)),
    }
}

/// A small capsule of words: the one every pill uses (VEL-210).
use next_ui::tag;

/// How a button looks.
#[derive(Clone, Copy, PartialEq)]
enum Look {
    Plain,
    Main,
    Alert,
}

/// A button: bordered, or filled in the accent or the alert; `on`, the keys' outline round it. Under the pointer its fill
/// takes a little of its words' colour, as Next's other buttons' do.
fn press_el(id: (&'static str, usize), words: String, look: Look, on: bool, p: &Palette) -> Stateful<Div> {
    let (bg, fg, edge) = match look {
        Look::Plain => (None, p.text, p.edge),
        Look::Main => (Some(p.accent), p.ink, p.accent),
        Look::Alert => (Some(p.alert), p.alert_ink, p.alert),
    };
    let hover = bg.map_or(alpha(fg, Fill::HOVER_TARGET), |c| over(c, fg, Fill::HOVER_TARGET));
    div()
        .id(id)
        .relative()
        .flex_none()
        // words wider than there's room for go on in it
        .max_w_full()
        .px(pt(Space::S + 2.))
        .py(pt(3.))
        .rounded(pt(Radius::CHIP))
        .border_1()
        .border_color(edge)
        .when_some(bg, |d, c| d.bg(c))
        .hover(move |d| d.bg(hover))
        // off the button, so it's seen round one of its own colour
        .when(on, |d| d.child(outline(p, Radius::CHIP + 3., -4.)))
        .cursor_pointer()
        .typed(TypeStyle::Callout, p)
        .text_color(fg)
        .child(words)
}

/// The keys' outline (the theme's chrome: white by night), `out` from its parent's edge.
fn outline(p: &Palette, radius: f32, out: f32) -> Div {
    div().absolute().top(px(out)).left(px(out)).right(px(out)).bottom(px(out)).rounded(pt(radius)).border(px(Parts::KEYS_EDGE)).border_color(p.chrome)
}

impl ManagerView {
    /// Extensions, the search and Installed.
    fn header(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let installed = self.filter == Filter::Installed;
        div()
            .flex_none()
            .flex()
            .items_center()
            .gap(pt(Space::M))
            .px(pt(Space::L))
            .py(pt(Space::M))
            .border_b_1()
            .border_color(p.edge)
            .when(self.width.get() >= TWO, |d| d.child(div().flex_none().typed(TypeStyle::Title2, p).font_weight(FontWeight::SEMIBOLD).text_color(p.text).child("Extensions")))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(pt(Space::S))
                    .px(pt(Space::S))
                    .py(pt(Space::XS))
                    .rounded(pt(Radius::CHIP))
                    .bg(alpha(p.text, 0.05))
                    .child(track(&self.rects, A_FIELD))
                    .child(icon("magnifyingglass").size(TypeStyle::Callout.size()).color(p.faint))
                    .child(div().flex_1().min_w_0().child(self.field.clone())),
            )
            .child(
                press_el(("extensions-installed", 0), Filter::Installed.words().into(), if installed { Look::Main } else { Look::Plain }, false, p)
                    .child(track(&self.rects, A_INSTALLED))
                    .on_click(cx.listener(|v, _, window, cx| {
                        window.focus(&v.focus);
                        v.toggle_installed(cx);
                    })),
            )
    }

    /// The filters: a rail when wide, else a line of chips.
    fn filters_el(&self, keys_here: bool, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let wide = self.wide();
        let mut items: Vec<AnyElement> = vec![];
        for (i, f) in self.filters().into_iter().enumerate() {
            if wide && i == 4 {
                items.push(div().my(pt(Space::S)).h(px(1.)).bg(p.edge).into_any_element());
                items.push(div().px(pt(Space::S)).pb(pt(Space::XS)).typed(TypeStyle::Callout, p).font_weight(FontWeight::SEMIBOLD).text_color(p.text).child("Kinds").into_any_element());
            }
            let on = f == self.filter;
            let keyed = on && keys_here && self.zone == Zone::Filters;
            let row = div()
                .id(("extensions-filter", i))
                .relative()
                .flex_none()
                .flex()
                .items_center()
                .gap(pt(Space::S))
                .px(pt(Space::S))
                .py(pt(Space::XS))
                .rounded(pt(Radius::CONTROL))
                .cursor_pointer()
                .typed(TypeStyle::Callout, p)
                .text_color(if on { p.text } else { p.dim })
                .when(on, |d| d.bg(p.quaternary))
                .hover(|d| d.bg(alpha(p.text, Fill::HOVER_TARGET)))
                .when(keyed, |d| d.child(outline(p, Radius::CONTROL, 0.)))
                .child(track(&self.rects, A_FILTER0 + i as u64))
                .child(icon(f.icon()).size(TypeStyle::Callout.size()).color(if on { p.text } else { p.dim }))
                .child(f.words())
                .on_click(cx.listener(move |v, _, window, cx| {
                    window.focus(&v.focus);
                    v.leave_page();
                    v.zone = Zone::Filters;
                    v.set_filter(f, cx);
                }));
            items.push(row.into_any_element());
        }
        if wide {
            div().id("extensions-rail").flex_none().w(pt(RAIL)).h_full().overflow_y_scroll().flex().flex_col().py(pt(Space::M)).pl(pt(Space::L)).children(items).into_any_element()
        } else {
            div().id("extensions-chips").flex_none().flex().flex_wrap().gap(pt(Space::XS)).px(pt(Space::L)).pt(pt(Space::S)).children(items).into_any_element()
        }
    }

    /// A card: its tag (its state once installed, else its kind), its icon and name in the middle, the name and the summary
    /// two lines each at most (a page has them whole, and a card's label).
    fn card(&self, ix: usize, e: &Extension, on: bool, p: &Palette, cx: &mut Context<Self>) -> Stateful<Div> {
        let (id, kind) = (e.id.clone(), self.card_of(&e.id).map_or_else(|| words::kind_word(e), |c| c.kind_word()));
        let badge = words::badge(e, &self.shown.online, self.working(&e.id));
        let top = match badge {
            None => tag(kind, None, p),
            Some(b) => tag(
                b.words(),
                match b {
                    Badge::NeedsYou => Some(p.alert),
                    Badge::Update | Badge::Working => Some(p.accent),
                    Badge::Installed => Some(p.done),
                    Badge::Offline => None,
                },
                p,
            ),
        };
        div()
            .id(SharedString::from(format!("extension-{id}")))
            .relative()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(pt(Space::S))
            .p(pt(Space::L))
            .cursor_pointer()
            .hover(|d| d.bg(alpha(p.text, 0.04)))
            .child(track(&self.rects, A_CARD0 + ix as u64))
            .child(div().flex().child(top))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(pt(Space::S))
                    .child(face(e, self.icon_of(e), ICON, self.px, p))
                    .child(div().max_w_full().line_clamp(2).text_center().typed(TypeStyle::Headline, p).font_weight(FontWeight::MEDIUM).text_color(p.text).child(e.name.clone())),
            )
            .child(div().typed(TypeStyle::Callout, p).text_color(p.dim).line_clamp(2).child(e.summary.clone().unwrap_or_default()))
            .when(on, |d| d.child(outline(p, 0., 0.)))
            .on_click(cx.listener(move |v, _, window, cx| {
                window.focus(&v.focus);
                v.open(&id, cx);
            }))
    }

    /// The grid: one outline, hairlines between the cards, each row as high as its tallest.
    fn grid(&self, keys_here: bool, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let cards = self.cards(cx);
        if cards.is_empty() {
            return self.state_el(p, cx);
        }
        let cols = self.columns();
        let at = self.at.as_ref().and_then(|id| cards.iter().position(|e| &e.id == id)).unwrap_or(0);
        // the keys' outline while they're in the grid; beside an open page, round its card
        let lit = (keys_here && self.zone == Zone::Grid) || self.zone == Zone::Page;
        let line = alpha(p.text, SEPARATOR);
        let rows: Vec<Div> = cards
            .chunks(cols)
            .enumerate()
            .map(|(r, chunk)| {
                let mut row = div().flex().when(r > 0, |d| d.border_t_1().border_color(line));
                for (c, e) in chunk.iter().enumerate() {
                    let ix = r * cols + c;
                    row = row.child(self.card(ix, e, lit && ix == at, p, cx).when(c > 0, |d| d.border_l_1().border_color(line)));
                }
                // a short last row keeps the columns' widths
                for _ in chunk.len()..cols {
                    row = row.child(div().flex_1().min_w_0().border_l_1().border_color(line));
                }
                row
            })
            .collect();
        div()
            .relative()
            .size_full()
            .child(track(&self.rects, A_GRID))
            .child(
                div()
                    .id("extensions-grid")
                    .size_full()
                    .overflow_y_scroll()
                    .track_scroll(&self.grid_scroll)
                    .p(pt(Space::L))
                    .child(div().flex().flex_col().rounded(pt(Radius::CARD)).border_1().border_color(line).overflow_hidden().children(rows))
                    .children(self.market_el(p, cx)),
            )
            .into_any_element()
    }

    /// The marketplace's line under the grid: searching, why it couldn't be, Show More.
    fn market_el(&self, p: &Palette, cx: &mut Context<Self>) -> Option<Div> {
        let (line, press) = self.market_line();
        if line.is_empty() && press.is_none() {
            return None;
        }
        let words = (!line.is_empty()).then(|| div().relative().typed(TypeStyle::Callout, p).text_color(p.dim).child(track(&self.rects, A_MARKET)).child(line));
        let button = press.map(|w| {
            press_el(("extensions-more", 0), w.to_string(), Look::Plain, false, p).child(track(&self.rects, A_MORE)).on_click(cx.listener(|v, _, window, cx| {
                window.focus(&v.focus);
                v.market_press(cx);
            }))
        });
        Some(div().flex().flex_wrap().justify_center().items_center().gap_x(pt(Space::M)).gap_y(pt(Space::XS)).pt(pt(Space::L)).children(words).children(button))
    }

    fn button_el(&self, ix: usize, b: &Button, keys_here: bool, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let on = keys_here && self.zone == Zone::Page && !self.question() && self.button == ix;
        let stop = b.stop.clone();
        let menu = match &b.stop {
            Stop::Menu(items) if self.menu == Some(ix) => Some(self.menu_el(ix, items, p, cx)),
            _ => None,
        };
        let el = press_el(("extension-button", ix), b.words.clone(), if b.main { Look::Main } else { Look::Plain }, on, p)
            .relative()
            .child(track(&self.rects, A_BUTTON0 + ix as u64))
            .when(matches!(b.stop, Stop::Menu(_)), |d| d.flex().items_center().gap(pt(Space::XS)).child(icon("chevron.down").size(9.).weight(FontWeight::SEMIBOLD).color(p.text)))
            .children(menu);
        el.on_click(cx.listener(move |v, _, window, cx| {
            window.focus(&v.focus);
            v.button = ix;
            v.press(&stop, cx);
        }))
        .into_any_element()
    }

    /// VEL-209: a Stop::Menu button's menu, under it (as Settings' pop-up draws one): each item does its own stop.
    fn menu_el(&self, ix: usize, items: &[Button], p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let rows = items.iter().enumerate().map(|(k, item)| {
            let stop = item.stop.clone();
            div()
                .id(("extension-menu-item", k))
                .px(pt(Space::S))
                .py(pt(3.))
                .rounded(pt(Radius::CHIP))
                .cursor_pointer()
                .hover(|d| d.bg(alpha(p.accent, Fill::CHIP)))
                .child(item.words.clone())
                .on_click(cx.listener(move |v, _, window, cx| {
                    cx.stop_propagation();
                    window.focus(&v.focus);
                    v.menu = None;
                    v.press(&stop, cx);
                }))
        });
        div()
            .absolute()
            .left_0()
            .top(gpui::relative(1.))
            .child(
                gpui::deferred(
                    gpui::anchored().anchor(gpui::Corner::TopLeft).child(
                        div()
                            .id(("extension-menu", ix))
                            .occlude()
                            .child(next_ui::cover())
                            .mt(pt(Space::XS))
                            .min_w(pt(200.))
                            .p(pt(Space::XS))
                            .rounded(pt(Radius::CONTROL))
                            .bg(p.top)
                            .border_1()
                            .border_color(p.edge)
                            .shadow_lg()
                            .text_color(p.text)
                            .font_family(p.font.family())
                            .text_size(TypeStyle::Callout.rems())
                            .on_mouse_down_out(cx.listener(|v, _, _, cx| {
                                v.menu = None;
                                cx.notify();
                            }))
                            .children(rows),
                    ),
                )
                .with_priority(1),
            )
            .into_any_element()
    }

    fn back_el(&self, p: &Palette, cx: &mut Context<Self>) -> Stateful<Div> {
        div()
            .id("extension-back")
            .relative()
            .flex()
            .items_center()
            .gap(pt(Space::XS))
            // its words where the page's start, the fill out past them
            .px(pt(Space::XS))
            .ml(pt(-Space::XS))
            .rounded(pt(Radius::CHIP))
            .hover(|d| d.bg(alpha(p.text, Fill::HOVER_TARGET)))
            .cursor_pointer()
            .typed(TypeStyle::Callout, p)
            .text_color(p.accent)
            .child(track(&self.rects, A_BACK))
            .child(icon("chevron.left").size(TypeStyle::Caption.size()).color(p.accent))
            .child("Extensions")
            .on_click(cx.listener(|v, _, _, cx| {
                v.leave_page();
                cx.notify();
            }))
    }

    /// A page that isn't here yet: that it's loading, or why not.
    fn missing_el(&self, why: String, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        div()
            .relative()
            .size_full()
            .p(pt(Space::L))
            .flex()
            .flex_col()
            .gap(pt(Space::M))
            .child(track(&self.rects, A_PAGE))
            .child(div().flex().child(self.back_el(p, cx)))
            .child(div().typed(TypeStyle::Callout, p).text_color(p.dim).child(why))
            .into_any_element()
    }

    /// The page of `e`: its name, its change's line, Remove's question, then its lines.
    fn page_el(&self, e: &Extension, keys_here: bool, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let step = self.step_of(&e.id).map(|s| match s {
            Step::Working(w) => (w, p.dim),
            Step::Done(w) => (w, p.done),
            Step::Failed(w) => (w, p.alert),
        });
        let dim = |w: String| div().typed(TypeStyle::Caption, p).text_color(p.dim).child(w);
        let back = self.back_el(p, cx);
        let name = div()
            .relative()
            .flex()
            .items_start()
            .gap(pt(Space::M))
            .child(track(&self.rects, A_NAME))
            .child(face(e, self.icon_of(e), PAGE_ICON, self.px, p))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(pt(Space::XS))
                    .child(div().typed(TypeStyle::Title2, p).font_weight(FontWeight::BOLD).text_color(p.text).child(e.name.clone()))
                    .child(dim(self.under_name(e)))
                    .children(e.summary.clone().filter(|s| !s.is_empty()).map(|s| div().typed(TypeStyle::Body, p).text_color(p.text).child(s)))
                    .children(words::adds(e).map(dim))
                    .children(words::problem(e).map(|w| div().typed(TypeStyle::Callout, p).font_weight(FontWeight::MEDIUM).text_color(p.alert).child(w))),
            );
        let mut body = div().flex().flex_col().gap(pt(Space::S)).max_w(pt(PAGE_WIDTH)).p(pt(Space::L)).child(div().flex().child(back)).child(name);
        body = body.children(step.map(|(w, c)| div().relative().typed(TypeStyle::Callout, p).text_color(c).child(track(&self.rects, A_STEP)).child(w)));
        if let Some((ask, why, yes)) = self.ask_words(e) {
            body = body.child(self.ask_el(ask, why, yes, p, cx));
        }
        let mut ix = 0;
        for (i, l) in self.lines(cx).iter().enumerate() {
            let row = div().relative().child(track(&self.rects, A_LINE0 + i as u64));
            let mut buttons = |list: &[Button]| -> Vec<AnyElement> {
                list.iter()
                    .map(|b| {
                        ix += 1;
                        self.button_el(ix - 1, b, keys_here, p, cx)
                    })
                    .collect()
            };
            body = body.child(match l {
                Line::Heading(t) => row.pt(pt(Space::M)).typed(TypeStyle::Headline, p).font_weight(FontWeight::SEMIBOLD).text_color(p.text).child(*t),
                Line::Note(t) => row.typed(TypeStyle::Caption, p).text_color(p.dim).child(t.clone()),
                Line::Actions(list) => row.flex().flex_wrap().gap(pt(Space::S)).children(buttons(list)),
                // its buttons beside its words, or under them where they don't fit beside them
                Line::Row { title, detail, alert, buttons: list } => row
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_x(pt(Space::M))
                    .gap_y(pt(Space::XS))
                    .py(pt(Space::XS))
                    .border_b_1()
                    .border_color(alpha(p.text, SEPARATOR))
                    .child(
                        div()
                            .flex_auto()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(div().typed(TypeStyle::Body, p).text_color(p.text).child(title.clone()))
                            .when(!detail.is_empty(), |d| d.child(div().typed(TypeStyle::Caption, p).text_color(if *alert { p.alert } else { p.dim }).child(detail.clone()))),
                    )
                    .when(!list.is_empty(), |d| d.child(div().flex().flex_wrap().flex_none().max_w_full().gap(pt(Space::S)).children(buttons(list)))),
            });
        }
        div()
            .relative()
            .size_full()
            .child(track(&self.rects, A_PAGE))
            .child(div().id("extension-page").size_full().overflow_y_scroll().track_scroll(&self.page_scroll).child(body))
            .into_any_element()
    }

    /// A question on the page (Remove's, an unverified publisher's): what it does, its yes (↩) and no (Esc).
    fn ask_el(&self, ask: String, why: String, yes: &str, p: &Palette, cx: &mut Context<Self>) -> Div {
        let yes = press_el(("extension-ask", 0), format!("{yes} \u{21a9}"), Look::Alert, false, p).child(track(&self.rects, A_YES));
        let no = press_el(("extension-ask", 1), "Cancel \u{238b}".to_string(), Look::Plain, false, p).child(track(&self.rects, A_NO));
        div()
            .relative()
            .flex()
            .flex_col()
            .gap(pt(Space::S))
            .p(pt(Space::M))
            .rounded(pt(Radius::CARD))
            .bg(alpha(p.alert, Fill::CARD))
            .border_1()
            .border_color(alpha(p.alert, Fill::EDGE))
            .child(track(&self.rects, A_ASK))
            .child(div().typed(TypeStyle::Body, p).font_weight(FontWeight::SEMIBOLD).text_color(p.text).child(ask))
            .child(div().typed(TypeStyle::Callout, p).text_color(p.dim).child(why))
            .child(
                div()
                    .flex()
                    .gap(pt(Space::S))
                    .child(yes.on_click(cx.listener(|v, _, _, cx| v.confirm(cx))))
                    .child(no.on_click(cx.listener(|v, _, _, cx| v.cancel(cx)))),
            )
    }

    fn state_el(&self, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let (symbol, title, note) = self.state_words();
        let loading = title == LOADING || title == SEARCHING;
        let retry = (self.shown.failed.is_some() && self.shown.all.is_empty()) || self.market_line().1 == Some("Retry");
        div()
            .relative()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .child(track(&self.rects, A_STATE))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(pt(Space::M))
                    .p(pt(Space::XL))
                    .max_w(pt(420.))
                    .children(symbol.map(|s| icon(s).size(44.).color(p.dim)))
                    .child(
                        div()
                            .typed(if loading { TypeStyle::Callout } else { TypeStyle::Title2 }, p)
                            .when(!loading, |d| d.font_weight(FontWeight::BOLD))
                            .text_color(if loading { p.dim } else { p.text })
                            .text_center()
                            .child(title),
                    )
                    .when(!note.is_empty(), |d| d.child(div().typed(TypeStyle::Callout, p).text_color(p.dim).text_center().child(note)))
                    .when(retry, |d| {
                        d.child(
                            press_el(("extensions-retry", 0), "Retry".to_string(), Look::Plain, false, p)
                                .child(track(&self.rects, A_RETRY))
                                .on_click(cx.listener(|v, _, _, cx| v.ask_again(cx))),
                        )
                    }),
            )
            .into_any_element()
    }

    /// Scrolls what the keys moved to into view, from where it was drawn last.
    fn scroll_to_keys(&self, cx: &gpui::App) {
        let (id, scroll) = match self.zone {
            Zone::Page if self.button == 0 => return self.page_scroll.set_offset(point(px(0.), px(0.))),
            Zone::Page => (A_BUTTON0 + self.button as u64, &self.page_scroll),
            _ => {
                let at = self.at.as_ref().and_then(|id| self.cards(cx).iter().position(|e| &e.id == id)).unwrap_or(0);
                (A_CARD0 + at as u64, &self.grid_scroll)
            }
        };
        let Some(r) = self.rects.borrow().get(&id).copied() else { return };
        let (b, mut off, pad) = (scroll.bounds(), scroll.offset(), px(Space::L));
        if r.bottom() + pad > b.bottom() {
            off.y -= r.bottom() + pad - b.bottom();
        }
        if r.top() - pad < b.top() {
            off.y += b.top() - (r.top() - pad);
        }
        off.y = off.y.min(px(0.)).max(-scroll.max_offset().height);
        scroll.set_offset(off);
    }
}

impl Render for ManagerView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if std::mem::take(&mut self.keys_back) && self.field.focus_handle(cx).is_focused(window) {
            window.focus(&self.focus);
        }
        if std::mem::take(&mut self.reveal) {
            self.scroll_to_keys(cx);
        }
        forget(&self.rects, A_ROOT..A_END);
        self.px = f32::from(window.rem_size()) / 16. * window.scale_factor();
        a11y::request(window, cx);
        self.tick(cx);
        let p = palette(cx).clone();
        let keys_here = self.focus.is_focused(window);
        let beside = self.width.get() >= BESIDE;
        let page = self.picked(cx).filter(|_| self.zone == Zone::Page).map(|e| self.page_el(&e, keys_here, &p, cx))
            .or_else(|| self.missing().map(|why| self.missing_el(why, &p, cx)));
        let body = match page {
            Some(page) if !beside => div().flex_1().min_h_0().child(page),
            page => div()
                .flex_1()
                .min_h_0()
                .flex()
                .when(!self.wide(), |d| d.flex_col())
                .child(self.filters_el(keys_here, &p, cx))
                .child(div().flex_1().min_w_0().min_h_0().child(self.grid(keys_here, &p, cx)))
                .children(page.map(|page| div().flex_none().w(pt(PAGE_BESIDE)).h_full().border_l_1().border_color(p.edge).child(page))),
        };
        // the grid stays under the banner when it couldn't be read again
        let stale = self.shown.failed.clone().filter(|_| !self.shown.all.is_empty()).map(|(why, offline)| {
            stale_banner("extensions-stale", &why, offline, &p, cx.listener(|v, _, _, cx| v.ask_again(cx))).relative().child(track(&self.rects, A_RETRY))
        });
        let (cell, me, pt1) = (self.width.clone(), cx.entity().downgrade(), f32::from(window.rem_size()) / 16.);
        div()
            .id("extensions")
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            .child(track(&self.rects, A_ROOT))
            // its width decides how it's laid out: drawn again when that changes
            .child(
                canvas(
                    move |b, _, cx| {
                        let w = f32::from(b.size.width) / pt1;
                        if cell.replace(w) != w {
                            cx.defer(move |cx| {
                                let _ = me.update(cx, |_, cx| cx.notify());
                            });
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            )
            .children(stale)
            .child(self.header(&p, cx))
            .child(body)
    }
}
