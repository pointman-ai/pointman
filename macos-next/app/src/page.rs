//! A web page in a panel (VEL-85): Swift's PagePane in a Tiles panel (ios/MessageBoard/Support/Docs.swift), for a page
//! an agent opens beside the thread (`open_pane(page=…)`, a layout's `{kind: "page", url, thread}`). Its bar: the
//! page's title (else its host) and, while it loads, Loading… (not while the middle says "Opening <host>…"); then the
//! page before (when there is one), Reload, and Open in Browser. Under it the page itself, a WKWebView (next-panes'
//! web.rs), placed in the panel each frame, hidden with it and under GPUI's menus. The page takes the keys with its
//! panel's focus, and a click in it gives its panel the focus (`PageEvent::Clicked`).

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use gpui::{AnyView, App, Bounds, Context, Corner, Edges, EventEmitter, FocusHandle, Focusable, IntoElement, Pixels, Render, SharedString, Task, Window, anchored, canvas, deferred, div, point, prelude::*, px};
use next_ui::a11y::{Fragment, Screen};
use next_ui::accesskit::{self, Action as A11yAction, Node, NodeId, Role};
use next_ui::{Rects, arect, track};
use next_panes::web::{self, Page, Shown};
use next_theme::tokens::{Fill, Parts, Radius, Space, TypeStyle, Typed, alpha, pt};
use next_theme::{icon, palette};
use serde_json::{Map, Value, json};

/// how often the bar reads the page's title, loading and history, and whether it was clicked
const POLL: Duration = Duration::from_millis(250);

/// The page panel's nodes in the window's tree (in its panel's scope): the panel, then its bar's buttons.
pub const A_PAGE: u64 = 146_000;
pub const A_PAGE_BACK: u64 = 146_001;
pub const A_PAGE_RELOAD: u64 = 146_002;
pub const A_PAGE_BROWSER: u64 = 146_003;
/// a held page's Load Page (`web::loads`)
pub const A_PAGE_LOAD: u64 = 146_004;
/// Reload under "Couldn't open …", when a page's first load failed (`web::failed_why`)
pub const A_PAGE_RETRY: u64 = 146_005;
pub const A_PAGE_END: u64 = 146_010;

/// The bar's buttons, their names in the tree and their help: Back (⌘[), Reload (⌘R), Open in Browser.
pub const BACK: &str = "Back";
pub const RELOAD: &str = "Reload";
pub const BROWSER: &str = "Open in Browser";
/// Back's and Reload's names on hover, with their keys (Open in Browser's is its name: it has no key)
pub const BACK_TIP: &str = "The page before this one (⌘[)";
pub const RELOAD_TIP: &str = "Reload (⌘R)";
/// A held page's button, and why it waits (Swift's HeldPage).
pub const LOAD: &str = "Load Page";
pub const HELD_WHY: &str = "Not loaded yet: last time the app stopped responding while pages loaded.";

/// What a page panel says when its page couldn't open: its host, else where it was asked to go.
pub fn couldnt_open(url: &str) -> String {
    format!("Couldn't open {}.", host(url).unwrap_or_else(|| url.to_string()))
}

/// What a page panel says while its page opens, before anything's drawn: its host, else where it was asked to go.
pub fn opening(url: &str) -> String {
    format!("Opening {}…", host(url).unwrap_or_else(|| url.to_string()))
}

/// What a page panel tells the window.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PageEvent {
    /// the person clicked in the page: its panel takes the focus
    Clicked,
    /// Add to Chat, from the page's right-click menu: the element picked, and the page it's on, for the reply of the
    /// thread the page was opened from (Swift's PageAddition)
    AddToChat { pick: web::Pick, page: String },
}

pub struct PagePanel {
    page: Rc<Page>,
    /// where it opened
    url: String,
    /// the thread it was opened from (`ch_…`), as the layout said
    thread: Option<String>,
    /// its name, if the layout gave one
    named: Option<String>,
    /// what the bar shows of it, as last read
    shown: Shown,
    focus: FocusHandle,
    had_focus: Rc<Cell<bool>>,
    /// the part of it that shows, as last placed: what a menu over it is checked against
    visible: Rc<Cell<Option<Bounds<Pixels>>>>,
    /// where its tracked parts (the panel, its buttons) were drawn
    rects: Rects,
    /// its panel's edge (points), as the panels last drew it: the page sits inside it (`set_edge`)
    edge: f32,
    _poll: Task<()>,
}

impl EventEmitter<PageEvent> for PagePanel {}

impl Focusable for PagePanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

/// Whether web pages open in a panel at all, unless `POINTMAN_NEXT_PAGE_PANES` says (`1`/`on`: yes; `0`/`off`: no). Off,
/// an agent's page opens in your browser and a kept page panel stays as it came. Off until VEL-92: the web view isn't
/// in the window's accessibility tree (GPUI's host owns its view's children), so neither VoiceOver nor an agent can
/// read a page, and it wasn't seen on screen.
pub const PAGE_PANES: bool = false;

thread_local! {
    /// a test's own choice, whatever the launch's (`force_panes`)
    static FORCED: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
    /// a test's own choice of whether pages wait for Load (`force_held`)
    static HELD: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
}

/// Pages opened on this thread wait for Load, or don't, whatever the last launch left (tests of the held page).
pub fn force_held(on: Option<bool>) {
    HELD.with(|h| h.set(on));
}

/// Whether a page opened now waits for Load: after a launch that stopped responding while its pages loaded
/// (`web::loads`, Swift's PageLoads). Never in a test, unless it says (`force_held`): the Mac's own mark isn't a test's.
fn held_now() -> bool {
    if let Some(on) = HELD.with(|h| h.get()) {
        return on;
    }
    !cfg!(test) && !web::loads::automatic()
}

/// Page panels on or off on this thread, whatever the switch says (tests of the panel, and of the fallback).
pub fn force_panes(on: Option<bool>) {
    FORCED.with(|f| f.set(on));
}

/// `PAGE_PANES`, unless the variable's value says otherwise.
pub fn panes_on_from(value: Option<&str>) -> bool {
    match value.map(|v| v.trim().to_ascii_lowercase()) {
        Some(v) if ["0", "off", "false", "no"].contains(&v.as_str()) => false,
        Some(v) if ["1", "on", "true", "yes"].contains(&v.as_str()) => true,
        _ => PAGE_PANES,
    }
}

/// Whether this launch opens web pages in panels (read once).
pub fn panes_on() -> bool {
    if let Some(on) = FORCED.with(|f| f.get()) {
        return on;
    }
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| panes_on_from(std::env::var("POINTMAN_NEXT_PAGE_PANES").ok().as_deref()))
}

/// A web link a page panel may open: http or https only (Swift's `URL(string:)` and the page kind's check in core).
pub fn web_link(url: &str) -> Option<String> {
    let u = url.trim();
    let lower = u.to_ascii_lowercase();
    let rest = lower.strip_prefix("https://").or_else(|| lower.strip_prefix("http://"))?;
    (!rest.is_empty() && !rest.starts_with('/') && !u.chars().any(char::is_whitespace)).then(|| u.to_string())
}

/// the console's host: its links open in the browser, where its sign-in is (Swift's `AccountsConfig.browserOnly`)
const BROWSER_ONLY: &str = "console.pointman.ai";

/// A link clicked in a post that may open in a page panel (VEL-103), as the Mac app's `Navigator.handle` lets one:
/// https only (an http page goes to the browser) and never the console's.
pub fn panel_link(url: &str) -> Option<String> {
    let u = web_link(url)?;
    let https = u.get(..8).is_some_and(|s| s.eq_ignore_ascii_case("https://"));
    let console = host(&u).is_some_and(|h| h.eq_ignore_ascii_case(BROWSER_ONLY));
    (https && !console).then_some(u)
}

/// A link's host, for a bar before its page has a title: `github.com` of `https://github.com/pointman-ai/…`.
pub fn host(url: &str) -> Option<String> {
    let rest = url.split_once("://")?.1;
    let host = rest.split(['/', '?', '#']).next()?.rsplit('@').next()?;
    let host = host.split(':').next()?;
    (!host.is_empty()).then(|| host.to_string())
}

/// The channel a spec names: `ch_28818`, from a layout's `channel` or a kept panel's number (its `thread`, kept.rs).
fn thread_of(spec: &Map<String, Value>) -> Option<String> {
    match spec.get("channel").or_else(|| spec.get("thread")) {
        Some(Value::String(t)) if !t.is_empty() => Some(if t.starts_with("ch_") { t.clone() } else { format!("ch_{t}") }),
        Some(Value::Number(n)) => n.as_i64().map(|n| format!("ch_{n}")),
        _ => None,
    }
}

/// What a page panel opens, from a layout's or a kept panel's spec (`{kind: "page", url, thread?, title?}`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PageSpec {
    pub url: String,
    pub thread: Option<String>,
    pub named: Option<String>,
}

impl PageSpec {
    /// None when its url isn't a web link.
    pub fn of(spec: &Map<String, Value>) -> Option<PageSpec> {
        Some(PageSpec {
            url: web_link(spec.get("url").and_then(Value::as_str)?)?,
            thread: thread_of(spec),
            named: spec.get("title").and_then(Value::as_str).filter(|t| !t.is_empty()).map(str::to_string),
        })
    }
}

impl PagePanel {
    pub fn new(spec: PageSpec, cx: &mut Context<Self>) -> PagePanel {
        let PageSpec { url, thread, named } = spec;
        let poll = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(POLL).await;
                if this.update(cx, |v, cx| v.poll(cx)).is_err() {
                    break;
                }
            }
        });
        PagePanel {
            page: Page::new(&url, held_now()),
            url,
            thread,
            named,
            shown: Shown::default(),
            focus: cx.focus_handle(),
            had_focus: Rc::new(Cell::new(false)),
            visible: Rc::new(Cell::new(None)),
            edge: 1.,
            rects: Rects::default(),
            _poll: poll,
        }
    }

    fn poll(&mut self, cx: &mut Context<Self>) {
        let now = self.page.shown();
        if now != self.shown {
            self.shown = now;
            cx.notify();
        }
        if self.page.take_clicked() {
            cx.emit(PageEvent::Clicked);
        }
        for (pick, page) in self.page.take_added() {
            cx.emit(PageEvent::AddToChat { pick, page });
        }
    }

    /// where it opened
    pub fn url(&self) -> &str {
        &self.url
    }

    /// the thread it was opened from
    pub fn thread(&self) -> Option<&str> {
        self.thread.as_deref()
    }

    /// Its strip's title, as Swift's PanelsView names a page panel: the layout's name, else the page's title, else its
    /// host, else Page.
    pub fn title(&self) -> String {
        if let Some(n) = &self.named {
            return n.clone();
        }
        if !self.shown.title.trim().is_empty() {
            return self.shown.title.trim().to_string();
        }
        let now = if self.shown.url.is_empty() { &self.url } else { &self.shown.url };
        host(now).unwrap_or_else(|| "Page".into())
    }

    /// What the window keeps of it, as Swift's PanelContent keeps a page: its kind, where it opened, its thread (a
    /// number, as Swift keeps a thread), its name if it has one.
    pub fn content(&self) -> Map<String, Value> {
        let mut c = json!({"kind": "page", "url": self.url});
        if let Some(n) = self.thread.as_deref().and_then(crate::kept::thread_number) {
            c["thread"] = json!(n);
        }
        if let Some(t) = &self.named {
            c["title"] = json!(t);
        }
        c.as_object().cloned().unwrap_or_default()
    }

    /// The keys to the page (its panel took the focus).
    pub fn take_keys(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus);
        cx.notify();
    }

    /// Another page in this panel (Swift's OpenPage.show): a link clicked in its thread while it's open. What it was
    /// named goes with the page it was on, and the bar shows the new one's host until it has a title.
    pub fn show(&mut self, url: &str, cx: &mut Context<Self>) {
        self.url = url.to_string();
        self.named = None;
        self.shown = Shown::default();
        self.page.navigate(url);
        cx.notify();
    }

    /// The page its view was last asked for: where it opened, or the link `show` sent it to.
    pub fn asked(&self) -> String {
        self.page.asked()
    }

    /// The page again; a held one, loaded (Swift's bar: Reload is Load while the page waits).
    pub fn reload(&mut self) {
        // asked again: "Opening…" until it paints, not "Couldn't open" (the page clears its own as the load starts)
        self.shown.failed = None;
        self.page.reload();
    }

    /// why its first load failed (`web::failed_why`: "" when the panel says only that it couldn't open), while it says so
    pub fn failed(&self) -> Option<&'static str> {
        self.shown.failed
    }

    /// The width of its panel's edge (points: thicker while the panel has the keys). The web view covers whatever GPUI
    /// draws under it, so the page sits inside that edge, its bottom corners rounded to the edge's inside, as Swift's
    /// page has the panel's corners (PageHost.round) with its edge drawn over it.
    pub fn set_edge(&mut self, points: f32) {
        self.edge = points;
    }

    /// its panel's edge, as last set
    pub fn edge(&self) -> f32 {
        self.edge
    }

    /// Whether the middle says "Opening <host>…": its page hasn't drawn, isn't held and hasn't failed.
    pub fn opening(&self) -> bool {
        !self.shown.painted && self.shown.failed.is_none() && !self.page.is_held()
    }

    /// its first load failed, as WebKit would say (for the window's tests, which have no web view)
    #[cfg(test)]
    pub(crate) fn fail_for_test(&mut self, why: &'static str) {
        self.shown.failed = Some(why);
    }

    /// waiting for Load (`web::loads`)
    pub fn is_held(&self) -> bool {
        self.page.is_held()
    }

    /// A held page, asked for (Load Page, Return, the bar's Reload): it loads as it's next drawn.
    pub fn load_now(&mut self, cx: &mut Context<Self>) {
        self.page.load_now();
        cx.notify();
    }

    pub fn back(&mut self) {
        self.page.back();
    }

    pub fn open_in_browser(&self) {
        self.page.open_in_browser();
    }

    /// One of the bar's icon buttons, with its name on hover (Swift's `.help`), and its key when it has one.
    fn button(&self, id: &'static str, node: u64, symbol: &'static str, tip: &'static str, cx: &mut Context<Self>, f: impl Fn(&mut Self, &mut Context<Self>) + 'static) -> impl IntoElement {
        let p = palette(cx).clone();
        div()
            .id(id)
            .relative()
            .child(track(&self.rects, node))
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .min_w(pt(Parts::HOVER_TARGET))
            .h(pt(Parts::HOVER_TARGET))
            .rounded(pt(Radius::CHIP))
            .cursor_pointer()
            .hover(|d| d.bg(alpha(p.text, Fill::HOVER_TARGET)))
            .child(icon(symbol).color(p.dim))
            .tooltip(tip_above(tip))
            .on_click(cx.listener(move |v, _, _, cx| f(v, cx)))
    }
}

/// A bar button's help tag (the app's one look, next_ui's), above the pointer: below it is the page, a web view GPUI
/// can't draw over, which would hide most of a tag in GPUI's place under the pointer. Kept in the window by its edges.
struct TipAbove(AnyView);

impl Render for TipAbove {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        anchored().anchor(Corner::BottomLeft).offset(point(px(0.), px(-4.))).snap_to_window_with_margin(Edges::all(px(4.))).child(self.0.clone())
    }
}

fn tip_above(text: &'static str) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let tip = next_ui::tip(text);
    move |window, cx| {
        let words = tip(window, cx);
        cx.new(|_| TipAbove(words)).into()
    }
}

impl Render for PagePanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx).clone();
        let title: SharedString = if self.shown.title.trim().is_empty() {
            host(if self.shown.url.is_empty() { &self.url } else { &self.shown.url }).unwrap_or_else(|| "Page".into()).into()
        } else {
            self.shown.title.trim().to_string().into()
        };
        // the bar, as PagePane's: the page's icon and its title (all of it secondary, as Swift's bar), Loading… while it
        // loads, then its buttons
        let bar = div()
            .flex()
            .flex_row()
            .flex_none()
            .items_center()
            .gap(pt(Space::XS))
            .h(pt(Parts::PANEL_STRIP))
            .px(pt(Space::M))
            .bg(p.top)
            .border_b_1()
            .border_color(p.edge)
            .typed(TypeStyle::Callout, &p)
            .child(icon("doc.richtext").color(p.dim))
            .child(div().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().font_weight(gpui::FontWeight::SEMIBOLD).text_color(p.dim).child(title))
            // one word for one state: while the middle says "Opening <host>…", the bar shows only the host
            .children((self.shown.loading && !self.opening()).then(|| div().flex_none().text_color(p.dim).child("Loading…")))
            .child(div().flex_1().min_w(pt(Space::S)))
            .children(self.shown.back.then(|| self.button("page-back", A_PAGE_BACK, "chevron.backward", BACK_TIP, cx, |v, _| v.back())))
            .child(self.button("page-reload", A_PAGE_RELOAD, "arrow.clockwise", if self.page.is_held() { "Load" } else { RELOAD_TIP }, cx, |v, _| v.reload()))
            .child(self.button("page-browser", A_PAGE_BROWSER, "safari", BROWSER, cx, |v, _| v.open_in_browser()));
        let focused = self.focus.is_focused(window);
        // inside its panel's edge, its bottom corners concentric with the edge's: the panel's radius less the edge
        let edge = self.edge;
        let radius = (f32::from(pt(Radius::CARD).to_pixels(window.rem_size())) - edge).max(0.);
        let (page, had, visible) = (self.page.clone(), self.had_focus.clone(), self.visible.clone());
        let (page2, visible2) = (self.page.clone(), self.visible.clone());
        // what the page says before it's drawn (a test window has no page at all): over the slot, not in its flow, and the
        // page's canvas with explicit insets, as next-terminal's: after a full-height line in the flow, an absolute child
        // with none starts where that line ends, a slot's height down, and none of the page shows (VEL-92)
        let under = if self.page.is_held() {
            // Swift's HeldPage: where it is, why it waits, and Load Page (Return, while the panel has the keys)
            let name = self.named.clone().unwrap_or_else(|| host(&self.url).unwrap_or_else(|| self.url.clone()));
            div()
                .absolute()
                .inset_0()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(pt(Space::S))
                .px(pt(Space::L))
                .child(icon("pause.circle").size(TypeStyle::Title2.size()).color(p.dim))
                .child(div().typed(TypeStyle::Headline, &p).child(name))
                .child(div().typed(TypeStyle::Callout, &p).text_color(p.dim).text_center().child(HELD_WHY))
                .child(
                    div()
                        .id("page-load")
                        .relative()
                        .child(track(&self.rects, A_PAGE_LOAD))
                        .px(pt(Space::M))
                        .py(pt(Space::XS))
                        .rounded(pt(Radius::CHIP))
                        .bg(p.top)
                        .border_1()
                        .border_color(p.edge)
                        .typed(TypeStyle::Callout, &p)
                        .text_color(p.text)
                        .hover(|d| d.bg(alpha(p.text, Fill::HOVER_TARGET)))
                        .cursor_pointer()
                        .child(LOAD)
                        .on_click(cx.listener(|v, _, _, cx| v.load_now(cx))),
                )
        } else if let Some(why) = self.shown.failed {
            // it couldn't open: that, why in plain words when WebKit gave a reason worth saying, and Reload (⌘R too)
            div()
                .absolute()
                .inset_0()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(pt(Space::S))
                .px(pt(Space::L))
                .child(div().typed(TypeStyle::Headline, &p).text_center().child(couldnt_open(&self.page.asked())))
                .children((!why.is_empty()).then(|| div().typed(TypeStyle::Callout, &p).text_color(p.dim).text_center().child(why)))
                .child(
                    div()
                        .id("page-retry")
                        .relative()
                        .child(track(&self.rects, A_PAGE_RETRY))
                        .px(pt(Space::M))
                        .py(pt(Space::XS))
                        .rounded(pt(Radius::CHIP))
                        .bg(p.top)
                        .border_1()
                        .border_color(p.edge)
                        .typed(TypeStyle::Callout, &p)
                        .text_color(p.text)
                        .hover(|d| d.bg(alpha(p.text, Fill::HOVER_TARGET)))
                        .cursor_pointer()
                        .child(RELOAD)
                        .on_click(cx.listener(|v, _, _, cx| {
                            v.reload();
                            cx.notify();
                        })),
                )
        } else {
            // wrapped in the panel's width, as the failed page's lines are, not cut off at both sides
            div()
                .absolute()
                .inset_0()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .px(pt(Space::L))
                .text_color(p.dim)
                .typed(TypeStyle::Callout, &p)
                .child(div().max_w_full().text_center().child(opening(&self.url)))
        };
        let slot = div()
            .id("page-slot")
            .relative()
            .flex_1()
            .min_h_0()
            .w_full()
            .rounded_b(pt(Radius::CARD))
            .overflow_hidden()
            .child(under)
            .child(
                canvas(
                    |_, window, _| next_terminal::clear_covers(window.window_handle().window_id()),
                    move |bounds, _, window, _| {
                        // what of it shows: kept in a test window too, which has no page
                        let bounds = web::inside_edge(bounds, edge);
                        let clip = window.content_mask().bounds;
                        visible.set(Some(bounds.intersect(&clip)));
                        #[cfg(target_os = "macos")]
                        if let Some(gv) = web::gpui_view(window) {
                            let was_hidden = page.is_hidden();
                            page.place(gv, bounds, clip, radius, false);
                            // GPUI's focus came to the panel: the page takes AppKit's keys; it left: GPUI's view has them.
                            // Shown again with the focus (hiding gave the keys back): it takes them again.
                            if focused != had.get() || (focused && was_hidden) {
                                had.set(focused);
                                if focused {
                                    page.take_keys();
                                } else {
                                    page.give_back();
                                }
                            }
                        }
                        #[cfg(not(target_os = "macos"))]
                        let _ = (&page, &had, focused, radius);
                    },
                )
                .absolute()
                .inset_0(),
            )
            // last of the frame: a menu GPUI drew over the page hides it while it's there
            .child(
                deferred(
                    canvas(
                        |_, _, _| (),
                        move |_, _, window, _| {
                            let covers = next_terminal::covers(window.window_handle().window_id());
                            let on = visible2.get().is_some_and(|v| web::covered(v, &covers));
                            page2.set_covered(on);
                        },
                    )
                    .absolute()
                    .inset_0(),
                )
                .with_priority(usize::MAX - 1),
            );
        div()
            .id("page-panel")
            .track_focus(&self.focus)
            .key_context("Page")
            .on_key_down(cx.listener(|v, e: &gpui::KeyDownEvent, _, cx| {
                if v.page.is_held() && e.keystroke.key == "enter" && e.keystroke.modifiers.number_of_modifiers() == 0 {
                    v.load_now(cx);
                    cx.stop_propagation();
                }
            }))
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(track(&self.rects, A_PAGE))
            .child(bar)
            .child(slot)
    }
}

/// The page panel in the window's tree: a group named for its page, with its bar's buttons, each clickable. The page
/// itself is the web view's own tree (WebKit's), beside it.
impl Screen for PagePanel {
    fn rects(&self) -> Rects {
        self.rects.clone()
    }

    fn focus(&self, window: &Window, _cx: &App) -> Option<NodeId> {
        self.focus.is_focused(window).then_some(NodeId(A_PAGE))
    }

    fn fragment(&self, _cx: &App) -> Fragment {
        let rects = self.rects.borrow();
        let mut nodes: Vec<(NodeId, Node)> = vec![];
        let mut kids = vec![];
        let held = self.page.is_held();
        // under "Couldn't open …": its words, and why when there's a reason worth saying
        let failed = self.shown.failed.map(|why| {
            let line = couldnt_open(&self.page.asked());
            if why.is_empty() { line } else { format!("{line} {why}") }
        });
        let buttons: [(u64, &str, &str, bool); 5] = [
            (A_PAGE_BACK, BACK, BACK_TIP, self.shown.back),
            (A_PAGE_RELOAD, if held { "Load" } else { RELOAD }, if held { "Load this page" } else { "Load this page again (⌘R)" }, true),
            (A_PAGE_BROWSER, BROWSER, "Open this page in your browser", true),
            (A_PAGE_LOAD, LOAD, HELD_WHY, held),
            (A_PAGE_RETRY, RELOAD, failed.as_deref().unwrap_or_default(), failed.is_some()),
        ];
        for (id, name, help, shown) in buttons {
            let Some(b) = rects.get(&id).filter(|_| shown) else { continue };
            let mut n = Node::new(Role::Button);
            n.set_label(name);
            n.set_description(help);
            n.add_action(A11yAction::Click);
            n.set_bounds(arect(*b));
            nodes.push((NodeId(id), n));
            kids.push(NodeId(id));
        }
        let mut root = Node::new(Role::Group);
        root.set_label(format!("Page: {}", self.title()));
        root.set_author_id("page-panel");
        root.set_children(kids);
        if let Some(b) = rects.get(&A_PAGE) {
            root.set_bounds(arect(*b));
        }
        nodes.push((NodeId(A_PAGE), root));
        Fragment { root: NodeId(A_PAGE), nodes, focus: None }
    }

    fn act(&mut self, req: &accesskit::ActionRequest, cx: &mut Context<Self>) -> bool {
        if req.action != A11yAction::Click {
            return (A_PAGE..A_PAGE_END).contains(&req.target_node.0) && req.action == A11yAction::Focus;
        }
        match req.target_node.0 {
            A_PAGE_BACK => self.back(),
            A_PAGE_RELOAD => self.reload(),
            A_PAGE_BROWSER => self.open_in_browser(),
            A_PAGE_LOAD if self.page.is_held() => self.load_now(cx),
            A_PAGE_RETRY if self.shown.failed.is_some() => self.reload(),
            _ => return false,
        }
        cx.notify();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_web_links_open_in_a_page_panel() {
        assert_eq!(web_link(" https://github.com/pointman-ai/pointman/pull/42 ").as_deref(), Some("https://github.com/pointman-ai/pointman/pull/42"));
        assert_eq!(web_link("http://localhost:8080/x").as_deref(), Some("http://localhost:8080/x"));
        assert_eq!(web_link("HTTPS://Example.com").as_deref(), Some("HTTPS://Example.com"));
        for no in ["file:///etc/passwd", "javascript:alert(1)", "pointman://asset/2610", "https://", "https:///x", "ftp://a.test", "https://a b.test", ""] {
            assert_eq!(web_link(no), None, "{no:?}");
        }
    }

    /// The bar's help tags sit above the pointer, where GPUI draws: below it the page would hide them.
    #[gpui::test]
    fn the_bars_help_tags_sit_above_the_pointer(cx: &mut gpui::TestAppContext) {
        let window = cx.add_empty_window();
        window.update(|window, cx| {
            for words in [BACK_TIP, RELOAD_TIP, BROWSER] {
                let view = tip_above(words)(window, cx);
                assert!(view.downcast::<TipAbove>().is_ok(), "{words}: above the pointer");
            }
        });
    }

    /// The bar in the window's tree: the panel named for its page, Reload and Open in Browser as labelled buttons (Back
    /// only once there's a page before), each a click.
    #[gpui::test]
    fn the_page_bar_is_in_the_tree_with_labelled_buttons(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| next_theme::install(cx, "day"));
        let s = PageSpec::of(json!({"kind": "page", "url": "https://example.com/"}).as_object().unwrap()).unwrap();
        let (v, cx) = cx.add_window_view(|_, cx| PagePanel::new(s, cx));
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear());
        let f = v.read_with(cx, |v, cx| v.fragment(cx));
        let node = |id: u64| f.nodes.iter().find(|(n, _)| n.0 == id).map(|(_, n)| n.clone());
        let root = node(A_PAGE).expect("the panel");
        assert_eq!(root.label(), Some("Page: example.com"));
        let labels: Vec<String> = root.children().iter().filter_map(|c| node(c.0)).filter_map(|n| n.label().map(str::to_string)).collect();
        assert_eq!(labels, [RELOAD, BROWSER], "no Back with no page before");
        assert!(node(A_PAGE_RELOAD).is_some_and(|n| n.role() == Role::Button && n.supports_action(A11yAction::Click)));
        let click = |id: u64| accesskit::ActionRequest { action: A11yAction::Click, target_tree: accesskit::TreeId::ROOT, target_node: NodeId(id), data: None };
        assert!(v.update(cx, |v, cx| v.act(&click(A_PAGE_RELOAD), cx)));
        assert!(!v.update(cx, |v, cx| v.act(&click(A_PAGE_END + 1), cx)), "not its node");
    }

    /// After a launch that froze loading pages, a page waits: why, and Load Page in the window's tree; pressing it (or the
    /// bar's Reload, or Return) loads it, and the button goes.
    #[gpui::test]
    fn a_held_page_waits_for_load_page(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| next_theme::install(cx, "day"));
        force_held(Some(true));
        let s = PageSpec::of(json!({"kind": "page", "url": "https://example.com/"}).as_object().unwrap()).unwrap();
        let (v, cx) = cx.add_window_view(|_, cx| PagePanel::new(s, cx));
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear());
        assert!(v.read_with(cx, |v, _| v.is_held()));
        let labels = |v: &gpui::Entity<PagePanel>, cx: &mut gpui::VisualTestContext| {
            let f = v.read_with(cx, |v, cx| v.fragment(cx));
            let root = f.nodes.iter().find(|(n, _)| n.0 == A_PAGE).map(|(_, n)| n.clone()).expect("the panel");
            root.children().iter().filter_map(|c| f.nodes.iter().find(|(n, _)| n == c)).filter_map(|(_, n)| n.label().map(str::to_string)).collect::<Vec<_>>()
        };
        assert_eq!(labels(&v, cx), ["Load", BROWSER, LOAD], "Reload is Load while it waits, and Load Page is there");
        let click = |id: u64| accesskit::ActionRequest { action: A11yAction::Click, target_tree: accesskit::TreeId::ROOT, target_node: NodeId(id), data: None };
        assert!(v.update(cx, |v, cx| v.act(&click(A_PAGE_LOAD), cx)));
        cx.update(|window, cx| window.draw(cx).clear());
        assert!(!v.read_with(cx, |v, _| v.is_held()), "asked for: it loads");
        assert_eq!(labels(&v, cx), [RELOAD, BROWSER]);
        assert!(!v.update(cx, |v, cx| v.act(&click(A_PAGE_LOAD), cx)), "no Load Page once it's loading");
        // the bar's Reload loads a held page too
        let s = PageSpec::of(json!({"kind": "page", "url": "https://example.com/b"}).as_object().unwrap()).unwrap();
        let w = cx.new(|cx| PagePanel::new(s, cx));
        assert!(w.read_with(cx, |w, _| w.is_held()));
        w.update(cx, |w, _| w.reload());
        assert!(!w.read_with(cx, |w, _| w.is_held()));
        force_held(None);
        let s = PageSpec::of(json!({"kind": "page", "url": "https://example.com/c"}).as_object().unwrap()).unwrap();
        let n = cx.new(|cx| PagePanel::new(s, cx));
        assert!(!n.read_with(cx, |n, _| n.is_held()), "a test's pages never wait on the Mac's own mark");
    }

    /// A page whose first load failed says it couldn't open, why in plain words, and Reload, in the window's tree too;
    /// Reload asks for it again and the line goes; with no reason worth saying, the line alone.
    #[gpui::test]
    fn a_page_that_couldnt_open_says_so_and_reloads(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| next_theme::install(cx, "day"));
        let s = PageSpec::of(json!({"kind": "page", "url": "https://example.com/a"}).as_object().unwrap()).unwrap();
        let (v, cx) = cx.add_window_view(|_, cx| PagePanel::new(s, cx));
        cx.run_until_parked();
        let node = |v: &gpui::Entity<PagePanel>, cx: &mut gpui::VisualTestContext, id: u64| {
            let f = v.read_with(cx, |v, cx| v.fragment(cx));
            f.nodes.iter().find(|(n, _)| n.0 == id).map(|(_, n)| n.clone())
        };
        cx.update(|window, cx| window.draw(cx).clear());
        assert!(node(&v, cx, A_PAGE_RETRY).is_none(), "loading: no Reload under the line");
        // one word for opening: the middle's line, and the bar shows the host without Loading… beside it
        assert_eq!(opening("https://example.com/a"), "Opening example.com…");
        v.update(cx, |v, _| v.shown.loading = true);
        assert!(v.read_with(cx, |v, _| v.opening()), "nothing drawn, not failed, not held");
        v.update(cx, |v, _| v.shown.painted = true);
        assert!(!v.read_with(cx, |v, _| v.opening()), "drawn: a later load's Loading… is the bar's again");
        v.update(cx, |v, _| {
            v.shown.painted = false;
            v.shown.loading = false;
        });
        v.update(cx, |v, cx| {
            v.shown.failed = web::failed_why("NSURLErrorDomain", -1003);
            cx.notify();
        });
        cx.update(|window, cx| window.draw(cx).clear());
        let retry = node(&v, cx, A_PAGE_RETRY).expect("Reload under the line");
        assert_eq!(retry.label(), Some(RELOAD));
        assert_eq!(retry.description(), Some("Couldn't open example.com. The address wasn't found."));
        assert!(retry.supports_action(A11yAction::Click));
        let click = |id: u64| accesskit::ActionRequest { action: A11yAction::Click, target_tree: accesskit::TreeId::ROOT, target_node: NodeId(id), data: None };
        assert!(v.update(cx, |v, cx| v.act(&click(A_PAGE_RETRY), cx)));
        cx.update(|window, cx| window.draw(cx).clear());
        assert_eq!(v.read_with(cx, |v, _| v.failed()), None, "asked again: Opening… until it paints");
        assert!(node(&v, cx, A_PAGE_RETRY).is_none());
        assert!(!v.update(cx, |v, cx| v.act(&click(A_PAGE_RETRY), cx)), "no Reload there once it's asked again");
        // a reason not worth saying: the line alone
        v.update(cx, |v, cx| {
            v.shown.failed = Some("");
            cx.notify();
        });
        cx.update(|window, cx| window.draw(cx).clear());
        assert_eq!(node(&v, cx, A_PAGE_RETRY).and_then(|n| n.description().map(str::to_string)).as_deref(), Some("Couldn't open example.com."));
        assert_eq!(couldnt_open("not a link"), "Couldn't open not a link.", "no host: where it was asked to go");
    }

    #[test]
    fn page_panels_turn_off_by_their_switch() {
        assert_eq!(panes_on_from(None), PAGE_PANES);
        assert!(!panes_on_from(Some("0")) && !panes_on_from(Some(" Off ")) && !panes_on_from(Some("false")));
        assert!(panes_on_from(Some("1")) && panes_on_from(Some("on")));
        assert_eq!(panes_on_from(Some("maybe")), PAGE_PANES, "not a word it knows: the default");
    }

    #[test]
    fn a_clicked_link_opens_in_a_panel_when_swifts_would() {
        assert_eq!(panel_link("https://github.com/pointman-ai/pointman/pull/42").as_deref(), Some("https://github.com/pointman-ai/pointman/pull/42"));
        assert_eq!(panel_link("HTTPS://Example.com/a").as_deref(), Some("HTTPS://Example.com/a"));
        assert_eq!(panel_link("http://example.com/"), None, "http: the browser");
        assert_eq!(panel_link("https://console.pointman.ai/keys"), None, "the console: the browser, where its sign-in is");
        assert_eq!(panel_link("https://Console.Pointman.ai"), None);
        assert_eq!(panel_link("pointman://channel/1"), None);
    }

    #[test]
    fn a_links_host_is_its_name_before_it_has_a_title() {
        assert_eq!(host("https://github.com/pointman-ai/pointman/pull/42").as_deref(), Some("github.com"));
        assert_eq!(host("https://me:pw@spacesheep.dev:8443/@james/x?y#z").as_deref(), Some("spacesheep.dev"));
        assert_eq!(host("https://a.test#top").as_deref(), Some("a.test"));
        assert_eq!(host("nothing"), None);
    }

    #[test]
    fn its_thread_reads_from_a_layout_or_a_kept_panel() {
        let m = |v: Value| v.as_object().cloned().unwrap();
        assert_eq!(thread_of(&m(json!({"channel": "ch_28818"}))).as_deref(), Some("ch_28818"), "a layout's");
        assert_eq!(thread_of(&m(json!({"thread": 28818}))).as_deref(), Some("ch_28818"), "a kept panel's (Swift's number)");
        assert_eq!(thread_of(&m(json!({"thread": "28818"}))).as_deref(), Some("ch_28818"));
        assert_eq!(thread_of(&m(json!({}))), None);
    }

    #[gpui::test]
    fn a_page_panel_keeps_what_swift_keeps_and_names_itself_by_its_host(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| next_theme::install(cx, "day"));
        let spec = json!({"kind": "page", "url": "https://github.com/pointman-ai/pointman/pull/42", "channel": "ch_28818", "opened_by": "velocity", "state": {"anchor": "files"}});
        let s = PageSpec::of(spec.as_object().unwrap()).expect("a web link");
        let v = cx.new(|cx| PagePanel::new(s, cx));
        v.read_with(cx, |v, _| {
            assert_eq!(v.title(), "github.com", "no title yet: its host");
            assert_eq!(v.thread(), Some("ch_28818"));
            assert_eq!(v.content(), json!({"kind": "page", "url": "https://github.com/pointman-ai/pointman/pull/42", "thread": 28818}).as_object().cloned().unwrap());
        });
        let named = json!({"kind": "page", "url": "https://spacesheep.dev/@james/x", "title": "VEL-85 · Panes"});
        let s = PageSpec::of(named.as_object().unwrap()).unwrap();
        let n = cx.new(|cx| PagePanel::new(s, cx));
        n.read_with(cx, |v, _| assert_eq!(v.title(), "VEL-85 · Panes"));
        assert_eq!(PageSpec::of(json!({"kind": "page", "url": "file:///etc/hosts"}).as_object().unwrap()), None, "not a web link: no panel");
    }

    /// The page is drawn in its slot, under the bar, so some of it shows (VEL-92: placed after the Opening line, it sat
    /// a slot's height down, below its clip, and none of it showed)
    #[gpui::test]
    fn the_page_is_drawn_in_its_slot_not_below_it(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| next_theme::install(cx, "day"));
        let s = PageSpec::of(json!({"kind": "page", "url": "https://example.com/"}).as_object().unwrap()).unwrap();
        let (v, cx) = cx.add_window_view(|_, cx| PagePanel::new(s, cx));
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear());
        let shows = v.read_with(cx, |v, _| v.visible.get()).expect("its slot drawn");
        assert!(shows.size.height > gpui::px(0.) && shows.size.width > gpui::px(0.), "some of it shows: {shows:?}");
    }
}
