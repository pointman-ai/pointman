//! A pane's own trace blocks (VEL-103; PaneBlocksView.swift:37-60): a `waterfall` (a trace) and a `traces` list (the
//! trace navigator's), drawn by next-trace's views, which PanesView holds and gives their blocks (lib.rs). This file is
//! what doesn't need a view: which layout a pane's blocks take (`whole`), a compact trace's line and bars (`compact`),
//! the blocks to make views for (`held`), and the time a `more` says (`iso_ms`).
//!
//! As Swift's pane does: a pane that's one trace (not compact) is that trace, filling the pane, its rows scrolling under
//! its header; a pane with a traces list is the navigator, its running lines drawing their agents' bars from the pane's
//! compact traces; a pane of compact traces only is the Live pane, one under another. Anything else is the pane's
//! blocks one under another, each trace or list in its own box among them.

use std::collections::HashMap;

use gpui::{AnyElement, AnyView, App, Context, Entity, FocusHandle, Focusable, FontWeight, IntoElement, Window, div, prelude::*};
use next_board::{Pane, PaneInput, pb};
use next_theme::Palette;
use next_theme::tokens::{Radius, Space, TypeStyle, Typed, alpha, pt};
use next_trace::model::{self, Trace, Tree};
use next_trace::navigator::{NavigatorEvent, NavigatorView};
use next_trace::trace::{TraceEvent, TraceView};
use next_ui::a11y::{Fragment, Screen};
use next_ui::accesskit::{ActionRequest, NodeId};
use serde_json::{Map, Value, json};

use crate::content::{self, Body, Line};
use crate::tiles::{self, Content};
use crate::{PanesEvent, PanesView, one};

/// A pane whose blocks are one of its trace layouts.
#[derive(Debug, PartialEq)]
pub enum Whole<'a> {
    /// one trace, not compact, and its block's name: it fills the pane
    Trace(&'a pb::WaterfallView, &'a str),
    /// the navigator: the list and its block's name, and the pane's compact traces (for the running lines' bars)
    Navigator { list: &'a pb::TracesView, name: &'a str, live: Vec<&'a pb::WaterfallView> },
    /// the Live pane: compact traces only, with their blocks' names, one under another
    Live(Vec<(&'a pb::WaterfallView, &'a str)>),
}

/// Which trace layout a pane's top-level lines take, if any (PaneBlocksView.swift:39, :43, :51).
pub fn whole(lines: &[Line]) -> Option<Whole<'_>> {
    let compact: Vec<(&pb::WaterfallView, &str)> = lines
        .iter()
        .filter_map(|l| match l {
            Line::Waterfall(w, name) if w.compact => Some((&**w, name.as_str())),
            _ => None,
        })
        .collect();
    if let [Line::Waterfall(w, name)] = lines
        && !w.compact
    {
        return Some(Whole::Trace(w, name));
    }
    if let Some((list, name)) = lines.iter().find_map(|l| match l {
        Line::Traces(t, name) => Some((&**t, name.as_str())),
        _ => None,
    }) {
        return Some(Whole::Navigator { list, name, live: compact.iter().map(|(w, _)| *w).collect() });
    }
    if !lines.is_empty() && compact.len() == lines.len() {
        return Some(Whole::Live(compact));
    }
    None
}

/// The trace blocks among a pane's lines that are drawn by a view of their own, inside its stacks and tabs too: every
/// list, and every trace that isn't compact (a compact one is a line and bars, `compact`).
pub fn held(lines: &[Line]) -> Vec<&Line> {
    let mut out = vec![];
    fn walk<'a>(lines: &'a [Line], out: &mut Vec<&'a Line>) {
        for l in lines {
            match l {
                Line::Waterfall(w, _) if !w.compact => out.push(l),
                Line::Traces(..) => out.push(l),
                Line::Stack { children, .. } => walk(children, out),
                Line::Tabs { tabs, .. } => tabs.iter().for_each(|t| walk(&t.lines, out)),
                _ => {}
            }
        }
    }
    walk(lines, &mut out);
    out
}

/// A unix time in ms as a `more` says it: ISO 8601 in UTC with milliseconds (PaneSession.swift's PaneTime.text).
pub fn iso_ms(ms: i64) -> String {
    let secs = next_board::iso(ms.div_euclid(1000));
    format!("{}.{:03}Z", secs.trim_end_matches('Z'), ms.rem_euclid(1000))
}

/// What a compact trace says on its line: its agents, how long, what it cost (PaneTraceView.swift's TraceCompact).
pub fn compact_meta(t: &Trace, now: f64) -> String {
    let agents = t.spans.iter().filter(|s| s.kind == model::Kind::Agent && s.parent.is_none()).count();
    let first = t.spans.iter().map(|s| s.start).fold(f64::INFINITY, f64::min);
    let first = if first.is_finite() { first } else { 0. };
    let took = if t.live { now - first } else { t.totals.ms.unwrap_or(t.last() - first) };
    [format!("{agents} agent{}", if agents == 1 { "" } else { "s" }), model::duration(took), model::money(t.totals.cost)].join(" · ")
}

/// A compact trace (EXT-55's Live pane): its title, Live or Done, what it says (`compact_meta`), and its agents' bars.
pub fn compact(p: &Palette, w: &pb::WaterfallView) -> AnyElement {
    let tree = Tree::new(Trace::from_pb(w));
    let t = &tree.trace;
    let now = t.now(unix_ms());
    let title = if t.title.is_empty() { "A trace".to_string() } else { t.title.clone() };
    div()
        .flex()
        .flex_col()
        .gap(pt(3.))
        .p(pt(Space::S))
        .rounded(pt(Radius::CARD))
        .bg(alpha(p.text, 0.04))
        .child(
            div()
                .flex()
                .items_center()
                .gap(pt(Space::S))
                .child(div().flex_1().min_w_0().truncate().font_weight(FontWeight::SEMIBOLD).child(title))
                .child(if t.live {
                    div()
                        .flex()
                        .items_center()
                        .gap(pt(Space::XS))
                        .typed(TypeStyle::Caption, p)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(p.accent)
                        .child(div().size(pt(6.)).rounded_full().bg(p.accent))
                        .child("Live")
                } else {
                    div().typed(TypeStyle::Caption, p).text_color(p.dim).child("Done")
                }),
        )
        .child(div().typed(TypeStyle::Caption, p).text_color(p.dim).truncate().child(compact_meta(t, now)))
        .child(next_trace::navigator::agent_bars(p, &tree))
        .into_any_element()
}

/// now, in unix ms
fn unix_ms() -> f64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs_f64() * 1000.).unwrap_or(0.)
}

/// A compact trace's thread as a number (`ch_17979` or `17979`): ↩ or a click on it runs `/trace channel <n>` there.
pub fn thread_number(w: &pb::WaterfallView) -> Option<i64> {
    let t = w.channel.as_option()?.id.as_str();
    t.strip_prefix("ch_").unwrap_or(t).parse().ok()
}

/// a held view's nodes go in the panes' tree at this + its place × `EMBED_SPAN` (its own ids, 160000–164999, under it)
pub const EMBED0: u64 = 200_000_000;
pub const EMBED_SPAN: u64 = 1_000_000;

/// A view PanesView holds for a pane's trace block.
#[derive(Clone)]
pub(crate) enum HeldView {
    Trace(Entity<TraceView>),
    Nav(Entity<NavigatorView>),
}

impl HeldView {
    fn handle(&self, cx: &App) -> FocusHandle {
        match self {
            HeldView::Trace(v) => Focusable::focus_handle(v.read(cx), cx),
            HeldView::Nav(v) => Focusable::focus_handle(v.read(cx), cx),
        }
    }

    /// its nodes, if it was drawn this frame: its top node's bounds are in (`forget_top` took them before the frame)
    fn fragment(&self, cx: &App) -> Option<Fragment> {
        match self {
            HeldView::Trace(v) => {
                let v = v.read(cx);
                Screen::rects(v).borrow().contains_key(&next_trace::trace::A_ROOT).then(|| Screen::fragment(v, cx))
            }
            HeldView::Nav(v) => {
                let v = v.read(cx);
                Screen::rects(v).borrow().contains_key(&next_trace::navigator::A_ROOT).then(|| Screen::fragment(v, cx))
            }
        }
    }

    fn forget_top(&self, cx: &App) {
        match self {
            HeldView::Trace(v) => Screen::rects(v.read(cx)).borrow_mut().remove(&next_trace::trace::A_ROOT),
            HeldView::Nav(v) => Screen::rects(v.read(cx)).borrow_mut().remove(&next_trace::navigator::A_ROOT),
        };
    }

    fn focus(&self, window: &Window, cx: &App) -> Option<NodeId> {
        match self {
            HeldView::Trace(v) => Screen::focus(v.read(cx), window, cx),
            HeldView::Nav(v) => Screen::focus(v.read(cx), window, cx),
        }
    }

    fn focus_handles(&self, cx: &App) -> Vec<(NodeId, FocusHandle)> {
        match self {
            HeldView::Trace(v) => Screen::focus_handles(v.read(cx), cx),
            HeldView::Nav(v) => Screen::focus_handles(v.read(cx), cx),
        }
    }
}

/// The trace pane a pane's navigator opened for its picked thread (Swift's `hub.open(r, in: slot)`): its spec, the
/// panes listed before it was asked for, and its key once the board lists it (one::newly_opened).
pub(crate) struct Opened {
    spec: Map<String, Value>,
    before: Vec<String>,
    key: Option<String>,
}

pub(crate) struct Held {
    pub(crate) view: HeldView,
    /// its place in the panes' tree (EMBED0 + embed × EMBED_SPAN)
    pub(crate) embed: u64,
    /// a navigator's picked trace's pane
    opened: Option<Opened>,
}

/// The spec of an extension's `trace` pane for a thread (`ch_28818` or `28818`): Swift's TraceNavigator.request.
pub fn trace_spec(ext: &str, thread: &str) -> Option<Map<String, Value>> {
    let n: i64 = thread.strip_prefix("ch_").unwrap_or(thread).parse().ok()?;
    let mut s = Map::new();
    s.insert("extension".into(), json!(ext));
    s.insert("open".into(), json!("trace"));
    s.insert("target".into(), json!({"channel": n}));
    Some(s)
}

/// A fragment's ids moved up by `by`: its nodes, their children, its top node and its focus.
fn shifted(f: Fragment, by: u64) -> Fragment {
    let nodes = f
        .nodes
        .into_iter()
        .map(|(id, mut n)| {
            let kids: Vec<NodeId> = n.children().iter().map(|c| NodeId(c.0 + by)).collect();
            if !kids.is_empty() {
                n.set_children(kids);
            }
            (NodeId(id.0 + by), n)
        })
        .collect();
    Fragment { root: NodeId(f.root.0 + by), nodes, focus: f.focus.map(|id| NodeId(id.0 + by)) }
}

// ---- the views PanesView holds for a pane's trace blocks (VEL-103)
impl PanesView {
    /// The views of a pane's trace blocks (`key`, the pane's), by their blocks' names: each made the first time and
    /// given its block now (an unchanged block changes nothing); a navigator's list gets `live`, the pane's compact
    /// traces, and its picked trace's pane, once listed. Drawn by the tile (whole) or among the blocks (blocks.rs).
    pub(crate) fn trace_views(&self, key: &str, lines: &[Line], live: &[&pb::WaterfallView], cx: &mut Context<Self>) -> HashMap<String, AnyView> {
        let mut out = HashMap::new();
        for l in held(lines) {
            match l {
                Line::Waterfall(w, name) => {
                    let v = self.held_trace(key, name, cx);
                    v.update(cx, |t, cx| t.given(name, w, cx));
                    out.insert(name.clone(), v.into());
                }
                Line::Traces(t, name) => {
                    let v = self.held_nav(key, name, cx);
                    v.update(cx, |n, cx| n.given(t, live, cx));
                    self.feed_opened(key, name, &v, cx);
                    out.insert(name.clone(), v.into());
                }
                _ => {}
            }
        }
        out
    }

    fn embed_slot(&self) -> u64 {
        let n = self.next_embed.get();
        self.next_embed.set(n + 1);
        n
    }

    fn held_trace(&self, key: &str, name: &str, cx: &mut Context<Self>) -> Entity<TraceView> {
        let k = (key.to_string(), name.to_string());
        if let Some(Held { view: HeldView::Trace(v), .. }) = self.held.borrow().get(&k) {
            return v.clone();
        }
        let v = next_trace::trace::new(self.board.clone(), None, cx);
        let (pane, block) = k.clone();
        cx.subscribe(&v, move |me: &mut PanesView, _, e: &TraceEvent, cx| match e {
            TraceEvent::OpenSpan(span) => me.send_to(&pane, PaneInput::OpenSpan { block: block.clone(), span: span.clone() }, cx),
            TraceEvent::Leave => {
                me.keys_back = true;
                cx.notify();
            }
        })
        .detach();
        let embed = self.embed_slot();
        self.held.borrow_mut().insert(k, Held { view: HeldView::Trace(v.clone()), embed, opened: None });
        v
    }

    fn held_nav(&self, key: &str, name: &str, cx: &mut Context<Self>) -> Entity<NavigatorView> {
        let k = (key.to_string(), name.to_string());
        if let Some(Held { view: HeldView::Nav(v), .. }) = self.held.borrow().get(&k) {
            return v.clone();
        }
        let v = next_trace::navigator::new(self.board.clone(), cx);
        let (pane, block) = k.clone();
        cx.subscribe(&v, move |me: &mut PanesView, nav, e: &NavigatorEvent, cx| match e {
            NavigatorEvent::More(before) => me.send_to(&pane, PaneInput::More { block: block.clone(), before: iso_ms(*before) }, cx),
            NavigatorEvent::Open(thread) => me.open_trace_pane(&pane, &block, thread),
            NavigatorEvent::Close => {
                if let Some(h) = me.held.borrow_mut().get_mut(&(pane.clone(), block.clone())) {
                    h.opened = None;
                }
            }
            // the picked trace's span card: its own pane is asked, as its block says
            NavigatorEvent::OpenSpan(span) => {
                let opened = me.held.borrow().get(&(pane.clone(), block.clone())).and_then(|h| h.opened.as_ref().and_then(|o| o.key.clone()));
                let fall = nav.read(cx).trace().read(cx).block().map(str::to_string);
                if let (Some(key), Some(fall)) = (opened, fall) {
                    me.send_to(&key, PaneInput::OpenSpan { block: fall, span: span.clone() }, cx);
                }
            }
            NavigatorEvent::PopOut(thread) => {
                let ext = me.pane_by_key(&pane).map(|p| p.extension.as_option().map(|e| e.id.clone()).unwrap_or_default()).unwrap_or_default();
                if let Some(spec) = trace_spec(if ext.is_empty() { "trace" } else { ext.as_str() }, thread) {
                    cx.emit(PanesEvent::Panel(spec));
                }
            }
        })
        .detach();
        let embed = self.embed_slot();
        self.held.borrow_mut().insert(k, Held { view: HeldView::Nav(v.clone()), embed, opened: None });
        v
    }

    /// A pane by its key: a tile's, else one the board lists (a navigator's picked trace's pane isn't in a tile).
    fn pane_by_key(&self, key: &str) -> Option<Pane> {
        self.tiles
            .leaves()
            .iter()
            .find_map(|t| match &t.content {
                Content::Extension(p) if tiles::pane_key(p) == key => Some(p.clone()),
                _ => None,
            })
            .or_else(|| self.board.borrow().panes().into_iter().find(|p| tiles::pane_key(p) == key))
    }

    /// Sends a pane's input to its extension by the pane's key (a held view's ask).
    fn send_to(&mut self, key: &str, input: PaneInput, cx: &mut Context<Self>) {
        if let Some(pane) = self.pane_by_key(key) {
            self.send(key, &pane, input, cx);
        }
    }

    /// A pane's navigator picked a thread: the board is asked to open its extension's `trace` pane for it, and the
    /// pane that comes after is the one (one::newly_opened), given to the navigator's trace by `feed_opened`.
    fn open_trace_pane(&mut self, pane: &str, block: &str, thread: &str) {
        let ext = self.pane_by_key(pane).and_then(|p| p.extension.as_option().map(|e| e.id.clone())).filter(|e| !e.is_empty());
        let Some(spec) = trace_spec(ext.as_deref().unwrap_or("trace"), thread) else { return };
        let before: Vec<String> = self.board.borrow().panes().iter().filter_map(|p| p.id.clone()).collect();
        let asked = self.board.borrow_mut().open_pane(&spec);
        if let Some(h) = self.held.borrow_mut().get_mut(&(pane.to_string(), block.to_string())) {
            h.opened = asked.is_ok().then_some(Opened { spec, before, key: None });
        }
    }

    /// A navigator's picked trace's pane, once the board lists it: its trace (its first `waterfall` block) to the right.
    fn feed_opened(&self, pane: &str, block: &str, nav: &Entity<NavigatorView>, cx: &mut Context<Self>) {
        let k = (pane.to_string(), block.to_string());
        let panes = self.board.borrow().panes();
        let found = {
            let mut held = self.held.borrow_mut();
            let Some(o) = held.get_mut(&k).and_then(|h| h.opened.as_mut()) else { return };
            if o.key.is_none() {
                o.key = one::newly_opened(&o.spec, &panes, &o.before).map(tiles::pane_key);
            }
            o.key.clone()
        };
        let Some(found) = found else { return };
        let Some(p) = panes.iter().find(|p| tiles::pane_key(p) == found) else { return };
        let Body::Blocks(lines) = content::body(p) else { return };
        let Some((w, name)) = lines.iter().find_map(|l| match l {
            Line::Waterfall(w, name) => Some((w.clone(), name.clone())),
            _ => None,
        }) else {
            return;
        };
        let t = nav.read(cx).trace().clone();
        t.update(cx, |t, cx| t.given(&name, &w, cx));
    }

    /// Forgets the views of panes the board no longer lists, and each held view's top node (a view drawn this frame
    /// puts it back: only those go in the tree). Before each frame.
    pub(crate) fn held_frame(&self, cx: &mut Context<Self>) {
        let listed: std::collections::HashSet<String> = self.board.borrow().panes().iter().map(tiles::pane_key).collect();
        self.held.borrow_mut().retain(|(pane, _), _| listed.contains(pane));
        for h in self.held.borrow().values() {
            h.view.forget_top(cx);
        }
    }

    /// The held views of a pane drawn now, as nodes for the tree: each one's fragment at its place.
    pub(crate) fn held_nodes(&self, key: &str, cx: &App) -> Vec<Fragment> {
        self.held
            .borrow()
            .iter()
            .filter(|((pane, _), _)| pane == key)
            .filter_map(|(_, h)| h.view.fragment(cx).map(|f| shifted(f, EMBED0 + h.embed * EMBED_SPAN)))
            .collect()
    }

    /// A click, a focus or a set-value from outside on a held view's node: that view's, at its own ids. None: not one.
    pub(crate) fn held_act(&mut self, req: &ActionRequest, cx: &mut Context<Self>) -> Option<bool> {
        let id = req.target_node.0;
        if id < EMBED0 {
            return None;
        }
        let slot = (id - EMBED0) / EMBED_SPAN;
        let mut own = req.clone();
        own.target_node = NodeId(id - EMBED0 - slot * EMBED_SPAN);
        let view = self.held.borrow().values().find(|h| h.embed == slot).map(|h| h.view.clone())?;
        Some(match view {
            HeldView::Trace(v) => v.update(cx, |v, cx| Screen::act(v, &own, cx)),
            HeldView::Nav(v) => v.update(cx, |v, cx| Screen::act(v, &own, cx)),
        })
    }

    /// The node with the keys when a held view has them (its own answer, at its place); None: none has.
    pub(crate) fn held_focus(&self, window: &Window, cx: &App) -> Option<NodeId> {
        self.held.borrow().values().find_map(|h| {
            if !h.view.handle(cx).contains_focused(window, cx) {
                return None;
            }
            h.view.focus(window, cx).map(|n| NodeId(n.0 + EMBED0 + h.embed * EMBED_SPAN))
        })
    }

    /// The held views' inputs (their filters and searches), at their places, for a focus from outside.
    pub(crate) fn held_handles(&self, cx: &App) -> Vec<(NodeId, FocusHandle)> {
        self.held
            .borrow()
            .values()
            .flat_map(|h| {
                let by = EMBED0 + h.embed * EMBED_SPAN;
                h.view.focus_handles(cx).into_iter().map(move |(n, f)| (NodeId(n.0 + by), f))
            })
            .collect()
    }

    /// Whether a held view has the keys (its own keys come first; what it lets through isn't the panes').
    pub(crate) fn held_has_keys(&self, window: &Window, cx: &App) -> bool {
        self.held.borrow().values().any(|h| h.view.handle(cx).contains_focused(window, cx))
    }

    /// The keys of the trace or navigator that has them (MB-1254).
    pub(crate) fn held_hints<'k>(&self, keys: &'k next_actions::Keys, window: &Window, cx: &App) -> Option<next_actions::hints::Hints<'k>> {
        self.held.borrow().values().find(|h| h.view.handle(cx).contains_focused(window, cx)).map(|h| match &h.view {
            HeldView::Trace(v) => v.read(cx).key_hints(keys, window, cx),
            HeldView::Nav(v) => v.read(cx).key_hints(keys, window, cx),
        })
    }

    /// A held view's focus (a pane that's one trace or the navigator: ↩ on its tile gives it the keys).
    pub(crate) fn held_handle(&self, key: &str, name: &str, cx: &App) -> Option<FocusHandle> {
        self.held.borrow().get(&(key.to_string(), name.to_string())).map(|h| h.view.handle(cx))
    }

    /// The focused tile's view, when its pane is one trace or the navigator (↩ there gives it the keys).
    pub(crate) fn focused_whole(&self, cx: &App) -> Option<FocusHandle> {
        let t = self.tiles.tile(self.tiles.focused)?;
        let Content::Extension(p) = &t.content else { return None };
        let Body::Blocks(lines) = content::body(p) else { return None };
        let name = match whole(&lines)? {
            Whole::Trace(_, name) | Whole::Navigator { name, .. } => name.to_string(),
            Whole::Live(_) => return None,
        };
        self.held_handle(&tiles::pane_key(p), &name, cx)
    }

    /// A compact trace's ↩ or click (the Live pane): `/trace channel <n>`, run in that channel, whose answer opens the
    /// whole trace (PaneTraceView.openWhole).
    pub(crate) fn open_whole(&mut self, w: &pb::WaterfallView) {
        let Some(n) = thread_number(w) else { return };
        let _ = self.board.borrow_mut().run_command("trace", &format!("channel {n}"), Some(&format!("ch_{n}")));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fall(compact: bool, name: &str) -> Line {
        let mut w = pb::WaterfallView::default();
        w.title = name.to_string();
        w.compact = compact;
        Line::Waterfall(Box::new(w), name.to_string())
    }

    fn list(name: &str) -> Line {
        Line::Traces(Box::new(pb::TracesView::default()), name.to_string())
    }

    #[test]
    fn one_trace_fills_the_pane_a_list_is_the_navigator_and_compact_ones_the_live_pane() {
        let one = [fall(false, "fall")];
        assert!(matches!(whole(&one), Some(Whole::Trace(_, "fall"))), "one trace, not compact: the pane is it");
        assert!(matches!(whole(&[fall(true, "a")]), Some(Whole::Live(v)) if v.len() == 1 && v[0].1 == "a"), "one compact trace: the Live pane");
        let nav = [fall(true, "a"), list("traces"), fall(true, "b")];
        let Some(Whole::Navigator { name, live, .. }) = whole(&nav) else { panic!("the navigator") };
        assert_eq!(name, "traces");
        assert_eq!(live.iter().map(|w| w.title.as_str()).collect::<Vec<_>>(), ["a", "b"], "its running lines' bars");
        let live_pane = [fall(true, "a"), fall(true, "b")];
        assert!(matches!(whole(&live_pane), Some(Whole::Live(v)) if v.len() == 2));
        assert_eq!(whole(&[fall(false, "x"), fall(false, "y")]), None, "two traces: blocks, each in its own box");
        assert_eq!(whole(&[fall(true, "a"), Line::Text("hi".into())]), None, "a compact trace among other blocks");
        assert_eq!(whole(&[]), None);
    }

    #[test]
    fn views_are_held_for_lists_and_full_traces_inside_stacks_and_tabs_too() {
        let lines = [
            fall(true, "c"),
            Line::Stack { horizontal: false, gap: None, children: vec![fall(false, "inner"), Line::Text("x".into())] },
            Line::Tabs { tabs: vec![crate::content::Tab { id: "t".into(), title: "T".into(), lines: vec![list("nav")] }], selected: None, name: "tabs".into() },
        ];
        let names: Vec<&str> = held(&lines)
            .into_iter()
            .map(|l| match l {
                Line::Waterfall(_, n) | Line::Traces(_, n) => n.as_str(),
                _ => unreachable!(),
            })
            .collect();
        assert_eq!(names, ["inner", "nav"], "a compact trace is a line and bars, not a view");
    }

    #[test]
    fn more_says_its_time_in_iso_8601_with_milliseconds() {
        assert_eq!(iso_ms(1_763_064_000_123), "2025-11-13T20:00:00.123Z");
        assert_eq!(iso_ms(0), "1970-01-01T00:00:00.000Z");
    }

    #[test]
    fn a_compact_traces_channel_is_a_number() {
        let mut w = pb::WaterfallView::default();
        assert_eq!(thread_number(&w), None);
        w.channel = next_board::pb::ChannelRef { id: "ch_17979".into(), ..Default::default() }.into();
        assert_eq!(thread_number(&w), Some(17979));
    }
}
