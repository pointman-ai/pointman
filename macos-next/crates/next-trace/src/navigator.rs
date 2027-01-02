//! The trace navigator (TraceNavigator.swift, ported): the traces running now, then the last 7 days by day, each a
//! line; a search (a thread's title, an agent) and chips (agent, machine) narrow it. Picking one opens its trace on the
//! right, as a side thread opens beside its thread; picking another replaces it, Esc closes it, and ⌥↩ (or the button)
//! pops it out into a panel of its own (`NavigatorEvent::PopOut`: whoever holds the navigator opens the panel). A
//! running line draws its agents' bars under it.
//!
//! Keys: keys.toml's `trace.*`. j/k and gg/G move, ↩ opens on the right and gives it the keys, ⌥↩ pops it out, /
//! searches, and Esc gives the keys back from the trace, then closes it, then clears the search.
//!
//! In an extension's pane (a `traces` block, VEL-103) its holder gives the list (`given`), with the running traces'
//! compact waterfalls for their bars, and nothing is asked of the board: a picked trace is the extension's `trace` pane
//! for its thread (`NavigatorEvent::Open`), which the holder opens and gives to the trace on the right
//! (`trace().given`), and its span cards' asks go to that pane (`NavigatorEvent::OpenSpan`). At the list's end, while
//! the extension says there are more, "Older traces" asks for those that ended before the oldest listed
//! (`NavigatorEvent::More`), once for each (TraceNavigator.swift's older()).

use next_actions::hints::Hints;
use std::collections::HashSet;
use std::time::Instant;

use gpui::{
    AnyElement, App, Context, Entity, EventEmitter, FocusHandle, Focusable, FontWeight, IntoElement, KeyDownEvent, ListAlignment,
    ListState, Render, Window, div, list, prelude::*, px, rems,
};
use next_actions::{Keys, Outcome, Stroke};
use next_board::SharedBoard;
use next_theme::tokens::{Radius, Space, TypeStyle, Typed, alpha, label, pt};
use next_theme::{Palette, icon, palette};
use next_ui::a11y::{self, Fragment, Screen};
use next_ui::accesskit::{self, Action as A11yAction, Node, NodeId, Role};
use next_ui::{Rects, Submitted, TextInput, arect, forget, track};

use crate::model::{Item, Trace, Tree};
use crate::summaries::{Section, Summaries, ago};
use crate::trace::{self as tr, TraceEvent, TraceView};
use crate::tint;

/// this screen's node ids: 160000–160999
pub const A_ROOT: u64 = 160_000;
const A_SEARCH: u64 = 160_001;
const A_CHIP_AGENT: u64 = 160_002;
const A_CHIP_MACHINE: u64 = 160_003;
const A_CLOSE: u64 = 160_004;
const A_LIST: u64 = 160_005;
const A_POP_OUT: u64 = 160_006;
/// a pane's "Older traces", at the list's end
const A_OLDER: u64 = 160_007;
const A_OPTION0: u64 = 160_010;
const A_ITEM0: u64 = 160_100;
const A_END: u64 = 161_000;

/// which line of the list a list position is: a day's heading or a trace, or (in a pane) "Older traces" at its end
#[derive(Clone, Debug, PartialEq)]
enum Line {
    Heading(String),
    Trace(usize),
    Older,
}

/// What the navigator tells whoever holds it.
#[derive(Clone, Debug, PartialEq)]
pub enum NavigatorEvent {
    /// this thread's trace, into a panel of its own (TraceNavigator.swift's popOut): it's gone from the right
    PopOut(String),
    /// VEL-103, a pane's navigator (`given`): this thread was picked; its holder opens the extension's `trace` pane for
    /// it and gives its trace to `trace()` (until then the right says "Loading…")
    Open(String),
    /// a pane's navigator: the trace on the right was closed (Esc, its ×, a pop-out)
    Close,
    /// a pane's navigator: the trace on the right opened this span's card; its pane is asked for the span's input and
    /// output (`open {block, span}`, with the block `trace().block()` says)
    OpenSpan(String),
    /// a pane's navigator, at the list's end: the traces that ended before then (unix ms), from every machine
    /// (`more {block, before}`)
    More(i64),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Chip {
    Agent,
    Machine,
}

pub struct NavigatorView {
    board: SharedBoard,
    summaries: Summaries,
    search: Entity<TextInput>,
    query: String,
    agent: Option<String>,
    machine: Option<String>,
    /// the chip whose choices show under the chips
    choosing: Option<Chip>,
    /// MB-1007: only the traces running now or ended in the last 2 h (Traces' Live view), else every one (All)
    live_only: bool,
    /// what the search and chips leave, by section
    lines: Vec<Line>,
    shown: Vec<usize>,
    /// the item picked (its id)
    selected: Option<String>,
    /// the thread whose trace is open on the right
    opened: Option<String>,
    /// the trace on the right; the same view, given each picked thread
    trace: Entity<TraceView>,
    /// the live rows' traces, for their agents' bars
    live: Vec<(String, std::rc::Rc<Tree>)>,
    list: ListState,
    rects: Rects,
    focus: FocusHandle,
    keys: Keys,
    want_focus: Option<FocusHandle>,
    /// `want_focus` is the list's after a pop-out: only while the keys are still in the navigator (or nowhere), as
    /// whoever opened the panel may have given them to it
    focus_if_kept: bool,
    /// VEL-103: a pane's navigator: its list is given (`given`), not the board's
    pane: bool,
    /// the time the last "Older traces" asked for those before (unix ms): it's asked once for each
    asked_before: Option<i64>,
}

impl EventEmitter<NavigatorEvent> for NavigatorView {}

pub fn new(board: SharedBoard, cx: &mut App) -> Entity<NavigatorView> {
    cx.new(|cx| {
        let search = cx.new(|cx| TextInput::new(cx, "Search traces   /").plain());
        cx.observe(&search, |v: &mut NavigatorView, s, cx| {
            let text = s.read(cx).value().to_string();
            if text != v.query {
                v.query = text;
                v.relist(cx);
            }
        })
        .detach();
        cx.subscribe(&search, |v: &mut NavigatorView, s, e: &Submitted, cx| {
            let text = e.0.clone();
            s.update(cx, |s, cx| s.set_text(&text, cx));
            v.query = text;
            v.relist(cx);
            v.want_focus = Some(v.focus.clone());
            cx.notify();
        })
        .detach();
        // Esc in the search (the input takes the key itself and says so): clear it, then the keys back to the list
        cx.subscribe(&search, |v: &mut NavigatorView, _, _: &next_ui::text_input::Escaped, cx| {
            // the first Esc clears and keeps the keys here; Esc on an empty field gives them back
            if v.query.is_empty() {
                v.want_focus = Some(v.focus.clone());
            } else {
                v.set_query("", cx);
            }
            cx.notify();
        })
        .detach();
        let trace = tr::new(board.clone(), None, cx);
        cx.subscribe(&trace, |v: &mut NavigatorView, _, e: &TraceEvent, cx| match e {
            TraceEvent::Leave => {
                v.want_focus = Some(v.focus.clone());
                cx.notify();
            }
            // a pane's trace on the right: its holder asks that pane
            TraceEvent::OpenSpan(span) => cx.emit(NavigatorEvent::OpenSpan(span.clone())),
        })
        .detach();
        let keys = crate::keys(&board);
        let mut v = NavigatorView {
            board,
            summaries: Summaries::default(),
            search,
            query: String::new(),
            agent: None,
            machine: None,
            choosing: None,
            live_only: false,
            lines: vec![],
            shown: vec![],
            selected: None,
            opened: None,
            trace,
            live: vec![],
            list: ListState::new(0, ListAlignment::Top, px(400.)),
            rects: Rects::default(),
            focus: cx.focus_handle(),
            keys,
            want_focus: None,
            focus_if_kept: false,
            pane: false,
            asked_before: None,
        };
        v.reload(cx);
        v
    })
}

impl NavigatorView {
    /// Asks the board for the list again, and your keys (a pane's navigator: only your keys; its list is given).
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        self.keys.adopt(&self.board.borrow().your_keys());
        if self.pane {
            return;
        }
        self.summaries = Summaries::from_pb(&self.board.borrow().traces(7));
        self.live = self
            .summaries
            .items
            .iter()
            .filter(|i| i.live)
            .filter_map(|i| {
                let t = i.thread.clone()?;
                let v = self.board.borrow().trace(&t)?;
                Some((t, std::rc::Rc::new(Tree::new(Trace::from_pb(&v)))))
            })
            .collect();
        self.relist(cx);
    }

    /// VEL-103: the list an extension's pane has (its `traces` block), and the compact waterfalls beside it whose
    /// threads' running lines draw their agents' bars; nothing more is asked of the board for the list. Given again (the
    /// pane's content changed, more came), it's listed again, keeping what's picked, searched and open.
    pub fn given(&mut self, list: &next_board::pb::TracesView, live: &[&next_board::pb::WaterfallView], cx: &mut Context<Self>) {
        self.pane = true;
        let summaries = Summaries::from_pb(list);
        let live: Vec<(String, std::rc::Rc<Tree>)> = live
            .iter()
            .filter_map(|v| {
                let t = Trace::from_pb(v);
                Some((t.thread.clone()?, std::rc::Rc::new(Tree::new(t))))
            })
            .collect();
        let same_live = live.len() == self.live.len() && live.iter().zip(&self.live).all(|(a, b)| a.0 == b.0 && a.1.trace == b.1.trace);
        if summaries == self.summaries && same_live {
            return;
        }
        self.summaries = summaries;
        self.live = live;
        self.relist(cx);
    }

    /// whether its list is a pane's (`given`)
    pub fn is_pane(&self) -> bool {
        self.pane
    }

    /// The oldest end of the traces listed that ended (unix ms): "Older traces" asks for those before it.
    pub fn oldest_end(&self) -> Option<i64> {
        self.summaries.items.iter().filter(|i| !i.live).filter_map(|i| i.end).reduce(f64::min).map(|e| (e * 1000.) as i64)
    }

    /// A pane's navigator at its list's end: asks for the traces that ended before the oldest listed, once for each
    /// (TraceNavigator.swift's older()). False: nothing to ask, or asked already.
    pub fn older(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.pane || !self.summaries.more {
            return false;
        }
        let Some(before) = self.oldest_end() else { return false };
        if self.asked_before == Some(before) {
            return false;
        }
        self.asked_before = Some(before);
        cx.emit(NavigatorEvent::More(before));
        true
    }

    fn relist(&mut self, cx: &mut Context<Self>) {
        self.shown = self.summaries.filtered(&self.query, self.agent.as_deref(), self.machine.as_deref());
        let now = crate::unix_ms() / 1000.;
        // Live: what runs now and what finished in the last 2 h (the extension's Live)
        if self.live_only {
            self.shown.retain(|i| {
                let it = &self.summaries.items[*i];
                it.live || it.end.is_some_and(|e| now - e < 2. * 3600.)
            });
        }
        let sections: Vec<Section> = self.summaries.sections(&self.shown, now, crate::tz_offset(now as i64));
        self.lines = sections
            .into_iter()
            .flat_map(|s| std::iter::once(Line::Heading(s.title)).chain(s.items.into_iter().map(Line::Trace)))
            .collect();
        if self.pane && self.summaries.more {
            self.lines.push(Line::Older);
        }
        let old = self.list.item_count();
        self.list.splice(0..old, self.lines.len());
        cx.notify();
    }

    /// MB-1007: whether it lists only Traces' Live (running now or ended in the last 2 h).
    pub fn live_only(&self) -> bool {
        self.live_only
    }

    /// MB-1007: only Traces' Live (running now or ended in the last 2 h), or every one (All).
    pub fn set_live_only(&mut self, on: bool, cx: &mut Context<Self>) {
        if self.live_only != on {
            self.live_only = on;
            self.relist(cx);
        }
    }

    pub fn summaries(&self) -> &Summaries {
        &self.summaries
    }

    /// the items listed, in order
    pub fn listed(&self) -> Vec<&str> {
        self.lines
            .iter()
            .filter_map(|l| match l {
                Line::Trace(i) => Some(self.summaries.items[*i].id.as_str()),
                Line::Heading(_) | Line::Older => None,
            })
            .collect()
    }

    /// the headings shown
    pub fn headings(&self) -> Vec<&str> {
        self.lines
            .iter()
            .filter_map(|l| match l {
                Line::Heading(h) => Some(h.as_str()),
                Line::Trace(_) | Line::Older => None,
            })
            .collect()
    }

    /// The item picked: the one asked for while it's listed, else the first.
    pub fn selected(&self) -> Option<String> {
        let listed = self.listed();
        self.selected.clone().filter(|s| listed.contains(&s.as_str())).or_else(|| listed.first().map(|s| s.to_string()))
    }

    pub fn opened(&self) -> Option<&str> {
        self.opened.as_deref()
    }

    pub fn trace(&self) -> &Entity<TraceView> {
        &self.trace
    }

    pub fn set_query(&mut self, text: &str, cx: &mut Context<Self>) {
        self.search.update(cx, |s, cx| s.set_text(text, cx));
        self.query = text.to_string();
        self.relist(cx);
    }

    pub fn set_agent(&mut self, agent: Option<String>, cx: &mut Context<Self>) {
        self.agent = agent;
        self.choosing = None;
        self.relist(cx);
    }

    pub fn set_machine(&mut self, machine: Option<String>, cx: &mut Context<Self>) {
        self.machine = machine;
        self.choosing = None;
        self.relist(cx);
    }

    fn pick(&mut self, by: isize, cx: &mut Context<Self>) {
        let listed: Vec<String> = self.listed().into_iter().map(String::from).collect();
        if listed.is_empty() {
            return;
        }
        let at = self.selected().and_then(|s| listed.iter().position(|x| *x == s)).unwrap_or(0);
        let next = (at as isize + by).clamp(0, listed.len() as isize - 1) as usize;
        self.selected = Some(listed[next].clone());
        if let Some(line) = self.lines.iter().position(|l| matches!(l, Line::Trace(i) if self.summaries.items[*i].id == listed[next])) {
            self.list.scroll_to_reveal_item(line);
        }
        cx.notify();
    }

    /// Opens the picked item's trace on the right (`keys`: and gives it the keys).
    pub fn open_selected(&mut self, keys: bool, cx: &mut Context<Self>) {
        let Some(id) = self.selected() else { return };
        let Some(thread) = self.summaries.items.iter().find(|i| i.id == id).and_then(|i| i.thread.clone()) else { return };
        self.open(&thread, keys, cx);
    }

    pub fn open(&mut self, thread: &str, keys: bool, cx: &mut Context<Self>) {
        if self.opened.as_deref() != Some(thread) {
            if self.pane {
                // a pane's: the extension's `trace` pane for it, which its holder opens and gives the trace
                self.trace.update(cx, |t, cx| t.opening(cx));
                cx.emit(NavigatorEvent::Open(thread.to_string()));
            } else {
                self.trace.update(cx, |t, cx| t.show(thread, cx));
            }
            self.opened = Some(thread.to_string());
        }
        if keys {
            self.want_focus = Some(self.trace.read(cx).focus_handle().clone());
        }
        cx.notify();
    }

    pub fn close(&mut self, cx: &mut Context<Self>) {
        if self.pane && self.opened.is_some() {
            cx.emit(NavigatorEvent::Close);
        }
        self.opened = None;
        self.want_focus = Some(self.focus.clone());
        cx.notify();
    }

    /// A thread's trace into a panel of its own, and gone from the right (the list keeps the keys). False: no thread.
    pub fn pop_out(&mut self, thread: Option<String>, cx: &mut Context<Self>) -> bool {
        let Some(thread) = thread else { return false };
        cx.emit(NavigatorEvent::PopOut(thread));
        self.close(cx);
        self.focus_if_kept = true;
        true
    }

    /// keys.toml's trace.pop_out (⌥↩)
    fn is_pop_out(&self, s: &Stroke) -> bool {
        self.keys.keys("trace.pop_out").iter().any(|t| t.single() == Some(s))
    }

    /// the picked line's thread
    fn selected_thread(&self) -> Option<String> {
        let id = self.selected()?;
        self.summaries.items.iter().find(|i| i.id == id).and_then(|i| i.thread.clone())
    }

    /// Does a keys.toml action of the list's. False: nothing here to do.
    pub fn run(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        match id {
            "trace.next" => self.pick(1, cx),
            "trace.previous" => self.pick(-1, cx),
            "trace.first" => self.pick(-(self.lines.len() as isize), cx),
            "trace.last" => self.pick(self.lines.len() as isize, cx),
            "trace.card" | "trace.unfold" => self.open_selected(true, cx),
            "trace.pop_out" => return self.pop_out(self.selected_thread(), cx),
            "trace.filter" => window.focus(&self.search.focus_handle(cx)),
            "trace.close" => {
                if self.opened.is_some() {
                    self.close(cx);
                } else if !self.query.is_empty() || self.agent.is_some() || self.machine.is_some() || self.choosing.is_some() {
                    self.agent = None;
                    self.machine = None;
                    self.choosing = None;
                    self.set_query("", cx);
                } else {
                    return false;
                }
            }
            _ => return false,
        }
        true
    }

    /// The keys that work here now, for the window's hints bar (MB-1254).
    pub fn key_hints<'k>(&self, keys: &'k Keys, window: &Window, cx: &App) -> Hints<'k> {
        let trace = self.trace.read(cx);
        if trace.focus_handle().contains_focused(window, cx) {
            return trace.key_hints(keys, window, cx).act(&["trace.pop_out"], "Own panel");
        }
        let h = Hints::new("Traces", keys);
        if self.search.focus_handle(cx).is_focused(window) {
            return h.key(&["enter"], "Results").key(&["escape"], if self.query.is_empty() { "Back" } else { "Clear" });
        }
        let filtered = !self.query.is_empty() || self.agent.is_some() || self.machine.is_some() || self.choosing.is_some();
        h.act(&["trace.next", "trace.previous"], "Move")
            .when(self.selected.is_some(), |h| h.act(&["trace.card"], "Open").act(&["trace.pop_out"], "Own panel"))
            .act(&["trace.filter"], "Search")
            .when(self.opened.is_some() || filtered, |h| h.act(&["trace.close"], if self.opened.is_some() { "Close trace" } else { "Clear filters" }))
    }

    fn on_key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let k = &e.keystroke;
        let in_trace = self.trace.read(cx).focus_handle().contains_focused(window, cx);
        if in_trace {
            // the trace's own keys came first; what it let through: Esc gives the keys back to the list, ⌥↩ pops it out
            if k.key == "escape" {
                window.focus(&self.focus);
                cx.stop_propagation();
            } else if Stroke::from_gpui(k).is_some_and(|s| self.is_pop_out(&s)) {
                self.pop_out(self.opened.clone(), cx);
                cx.stop_propagation();
            }
            return;
        }
        if self.search.focus_handle(cx).is_focused(window) {
            match k.key.as_str() {
                "escape" => {
                    if !self.query.is_empty() {
                        self.set_query("", cx);
                    }
                    window.focus(&self.focus);
                    cx.stop_propagation();
                }
                "down" => {
                    window.focus(&self.focus);
                    cx.stop_propagation();
                }
                _ => {}
            }
            return;
        }
        let Some(stroke) = Stroke::from_gpui(k) else { return };
        // ⌥↩ is the list's though it has a modifier: the window's own keys are the rest of those
        if self.is_pop_out(&stroke) {
            if self.run("trace.pop_out", window, cx) {
                cx.stop_propagation();
            }
            return;
        }
        if stroke.is_command() {
            return;
        }
        match self.keys.feed(&stroke, "trace", false, false, Instant::now()) {
            Outcome::Act(id) => {
                if self.run(&id, window, cx) {
                    cx.stop_propagation();
                }
            }
            Outcome::Hold => cx.stop_propagation(),
            Outcome::Pass => {}
        }
    }

    // MARK: drawing

    fn controls(&self, p: &Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let chip = |id: &'static str, node: u64, name: &str, value: Option<String>, which: Chip, cx: &mut Context<Self>| {
            let on = value.is_some();
            let open = self.choosing == Some(which);
            div()
                .id(id)
                .relative()
                .flex()
                // a chip (TraceNavigator.swift:320-336): caption medium, 8 across and 4 up and down, chevron.down
                .items_center()
                .gap(pt(Space::XS))
                .px(pt(Space::S))
                .py(pt(Space::XS))
                .rounded(pt(Radius::CHIP))
                .typed(TypeStyle::Caption, p)
                .cursor_pointer()
                .text_color(if on { p.accent } else { p.dim })
                .bg(if on { tint(p.accent, 0.15) } else { tint(p.text, 0.06) })
                .when(open, |d| d.border_1().border_color(p.accent))
                .child(track(&self.rects, node))
                .child(value.unwrap_or_else(|| name.to_string()))
                .child(icon("chevron.down").size(TypeStyle::Caption2.size()).weight(FontWeight::SEMIBOLD).color(if on { p.accent } else { p.dim }))
                .on_click(cx.listener(move |v, _, _, cx| {
                    v.choosing = if v.choosing == Some(which) { None } else { Some(which) };
                    cx.notify();
                }))
        };
        let options: Vec<(String, String)> = match self.choosing {
            Some(Chip::Agent) => self.summaries.agents().into_iter().map(|a| (a.clone(), format!("@{a}"))).collect(),
            Some(Chip::Machine) => self.summaries.machines().into_iter().map(|m| (m.clone(), m)).collect(),
            None => vec![],
        };
        let which = self.choosing;
        // the search (TraceNavigator.swift:270-313): callout, 8 across and 6 up and down on the track, radius 8
        div()
            .flex()
            .flex_col()
            .gap(pt(Space::S))
            .p(pt(Space::M))
            .typed(TypeStyle::Callout, p)
            .font_weight(FontWeight::NORMAL)
            .child(
                div()
                    .relative()
                    .flex()
                    .items_center()
                    .gap(pt(Space::XS))
                    .px(pt(Space::S))
                    .py(pt(6.))
                    .rounded(pt(Radius::CONTROL))
                    .bg(alpha(p.track, 0.4))
                    .child(track(&self.rects, A_SEARCH))
                    .child(icon("magnifyingglass").size(TypeStyle::Callout.size()).color(p.dim))
                    .child(div().flex_1().child(self.search.clone())),
            )
            .child(
                div()
                    .flex()
                    .gap(pt(6.))
                    .child(chip("chip-agent", A_CHIP_AGENT, "Agent", self.agent.as_ref().map(|a| format!("@{a}")), Chip::Agent, cx))
                    .child(chip("chip-machine", A_CHIP_MACHINE, "Machine", self.machine.clone(), Chip::Machine, cx)),
            )
            .when(which.is_some(), |d| {
                d.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_1()
                        .child(self.option(p, 0, None, "Any".into(), which.unwrap(), cx))
                        .children(options.into_iter().enumerate().map(|(k, (value, title))| self.option(p, k + 1, Some(value), title, which.unwrap(), cx))),
                )
            })
    }

    fn option(&self, p: &Palette, k: usize, value: Option<String>, title: String, which: Chip, cx: &mut Context<Self>) -> AnyElement {
        let current = match which {
            Chip::Agent => &self.agent,
            Chip::Machine => &self.machine,
        };
        let on = *current == value;
        div()
            .id(("chip-option", k))
            .relative()
            .px(pt(Space::S))
            .py(pt(2.))
            .rounded(pt(Radius::CHIP))
            .typed(TypeStyle::Caption, p)
            .cursor_pointer()
            .border_1()
            .border_color(if on { p.accent } else { p.edge })
            .text_color(if on { p.accent } else { p.text })
            .child(track(&self.rects, A_OPTION0 + k as u64))
            .child(title)
            .on_click(cx.listener(move |v, _, _, cx| match which {
                Chip::Agent => v.set_agent(value.clone(), cx),
                Chip::Machine => v.set_machine(value.clone(), cx),
            }))
            .into_any_element()
    }

    fn line(&self, ix: usize, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx).clone();
        match self.lines.get(ix).cloned() {
            // a section's label (TraceNavigator.swift:237): Geist Mono 10.5 medium in capitals, in the secondary
            Some(Line::Heading(h)) => div()
                .px(pt(Space::M))
                .pt(pt(Space::M))
                .pb(pt(Space::XS))
                .typed(TypeStyle::Label, &p)
                .text_color(p.dim)
                .child(label(&h))
                .into_any_element(),
            Some(Line::Trace(i)) => self.item(&p, ix, i, cx),
            // drawn: the list reached its end, so the next page is asked for (Swift's onAppear), after this frame
            Some(Line::Older) => {
                let me = cx.weak_entity();
                cx.defer(move |cx| {
                    let _ = me.update(cx, |v, cx| v.older(cx));
                });
                div()
                    .id("trace-older")
                    .relative()
                    .w_full()
                    .flex()
                    .justify_center()
                    .p(pt(Space::M))
                    .child(
                        div()
                            .relative()
                            .px(pt(Space::S))
                            .py(pt(2.))
                            .rounded(pt(Radius::CHIP))
                            .border_1()
                            .border_color(p.edge)
                            .typed(TypeStyle::Caption, &p)
                            .cursor_pointer()
                            .child(track(&self.rects, A_OLDER))
                            .child("Older traces"),
                    )
                    .on_click(cx.listener(|v, _, _, cx| {
                        v.asked_before = None;
                        v.older(cx);
                    }))
                    .into_any_element()
            }
            None => div().into_any_element(),
        }
    }

    fn item(&self, p: &Palette, line: usize, i: usize, cx: &mut Context<Self>) -> AnyElement {
        let item = &self.summaries.items[i];
        let now = crate::unix_ms() / 1000.;
        let picked = self.selected().as_deref() == Some(item.id.as_str());
        let opened = self.opened.is_some() && self.opened == item.thread;
        let id = item.id.clone();
        let bars = if item.live { item.thread.as_ref().and_then(|t| self.live.iter().find(|(x, _)| x == t)).map(|x| x.1.clone()) } else { None };
        let pos = self.shown.iter().position(|x| *x == i).unwrap_or(0);
        div()
            .id(("trace-item", line))
            .relative()
            .w_full()
            .flex()
            .flex_col()
            .gap(pt(3.))
            .px(pt(Space::M))
            .py(pt(Space::S))
            .cursor_pointer()
            .when(picked, |d| d.bg(tint(p.accent, 0.15)))
            .child(track(&self.rects, A_ITEM0 + pos as u64))
            .when(opened, |d| d.child(div().absolute().left_0().top_0().bottom_0().w(px(3.)).bg(p.accent)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().flex_1().min_w_0().truncate().font_weight(FontWeight::SEMIBOLD).child(item.title_or_thread()))
                    .child(if item.live {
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
                        // times in Geist Mono caption (TraceNavigator.swift:358)
                        div().mono(TypeStyle::Caption).text_color(p.dim).child(item.end.map(|e| ago(e, now)).unwrap_or_default())
                    }),
            )
            .child(div().typed(TypeStyle::Caption, p).text_color(p.dim).truncate().child(item.meta(now)))
            .when(bars.is_none() && !item.agents.is_empty(), |d| {
                // its agents in caption medium, in the text's colour (TraceNavigator.swift's row)
                d.child(div().typed(TypeStyle::Caption, p).truncate().child(item.agents.iter().map(|a| format!("@{a}")).collect::<Vec<_>>().join(" ")))
            })
            .children(bars.map(|tree| agent_bars(p, &tree)))
            .on_click(cx.listener(move |v, _, window, cx| {
                window.focus(&v.focus);
                v.selected = Some(id.clone());
                v.open_selected(false, cx);
            }))
            .into_any_element()
    }
}

/// A running trace's agents, each folded to one bar on one time axis (TraceAgentBars).
pub fn agent_bars(p: &Palette, tree: &Tree) -> AnyElement {
    let now = tree.trace.now(crate::unix_ms());
    let axis = tree.axis(None, now);
    let open = HashSet::new();
    let rows = tree.rows(&open, "");
    div().flex().flex_col().gap(rems(0.15)).pt_1().children(rows.into_iter().take(8).map(|row| {
        let mut l = tr::look(tree, &row, &axis, now, false);
        if let Item::Span(i) = row.item
            && tree.spans()[i].state == crate::model::State::Error
        {
            l.tint = tr::Tint::Error;
        }
        l.slowest = false;
        l.tick_width = 300.;
        div()
            .flex()
            .items_center()
            .gap_2()
            .h(rems(1.))
            .child(div().w(rems(7.)).flex_none().truncate().typed(TypeStyle::Caption, p).child(l.name.clone()))
            .child(div().flex_1().h_full().flex().child(tr::lane(p, l)))
    }))
    .into_any_element()
}

impl Focusable for NavigatorView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for NavigatorView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        forget(&self.rects, A_ROOT..A_END);
        a11y::request(window, cx);
        if let Some(f) = self.want_focus.take() {
            let kept = window.focused(cx).is_none_or(|_| self.focus.contains_focused(window, cx));
            if !std::mem::take(&mut self.focus_if_kept) || kept {
                window.focus(&f);
            }
        }
        let p = palette(cx).clone();
        let me = cx.entity();
        let opened = self.opened.is_some();
        let empty = self.lines.is_empty();
        let words = if self.summaries.loading {
            "Reading this week's traces…"
        } else if self.query.is_empty() && self.agent.is_none() && self.machine.is_none() && self.live_only {
            "Nothing in the last 2 hours. ⇧⌘] shows Channel, then All."
        } else if self.query.is_empty() && self.agent.is_none() && self.machine.is_none() {
            "No traces this week."
        } else {
            "No trace matches. Esc clears the search."
        };
        // TraceNavigator.swift:171-204: the list and the trace side by side once the pane is 760 wide, the list
        // min(380, max(300, a third of it)); narrower, the trace takes the pane under ‹ Traces
        let pts = 16. / f32::from(window.rem_size());
        let width = self.rects.borrow().get(&A_ROOT).map(|b| f32::from(b.size.width) * pts).unwrap_or(1000.);
        let wide = width >= 760.;
        let list_w = (width * 0.32).clamp(300., 380.);
        let left = div()
            .relative()
            .flex()
            .flex_col()
            .h_full()
            .when(opened, |d| d.w(pt(list_w)).flex_none().border_r_1().border_color(p.edge))
            .when(!opened, |d| d.flex_1())
            .child(track(&self.rects, A_LIST))
            .child(self.controls(&p, cx))
            .child(div().h(px(1.)).w_full().bg(p.edge))
            .child(list(self.list.clone(), move |ix, _, cx| me.update(cx, |v, cx| v.line(ix, cx))).flex_1().w_full())
            // nothing to list: callout in the secondary, centred, 16 round (TraceNavigator.swift:249-252)
            .when(empty, |d| {
                d.child(div().p(pt(Space::L)).text_center().typed(TypeStyle::Callout, &p).font_weight(FontWeight::NORMAL).text_color(p.dim).child(words))
            });
        div()
            .id("trace-navigator")
            .key_context("TraceNavigator")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            .relative()
            .flex()
            .size_full()
            .child(track(&self.rects, A_ROOT))
            .when(wide || !opened, |d| d.child(left))
            .when(opened, |d| {
                let top = if wide {
                    // Open in a Panel and Close, in the secondary (TraceNavigator.swift:405-418)
                    div()
                        .flex()
                        .justify_end()
                        .gap(pt(Space::S))
                        .px(pt(Space::M))
                        .pt(pt(Space::S))
                        .child(
                            div()
                                .id("trace-pop-out")
                                .relative()
                                .cursor_pointer()
                                .child(track(&self.rects, A_POP_OUT))
                                .child(icon("rectangle.portrait.and.arrow.right").color(p.dim))
                                .on_click(cx.listener(|v, _, _, cx| {
                                    v.pop_out(v.opened.clone(), cx);
                                })),
                        )
                        .child(
                            div()
                                .id("trace-close")
                                .relative()
                                .cursor_pointer()
                                .child(track(&self.rects, A_CLOSE))
                                .child(icon("xmark").color(p.dim))
                                .on_click(cx.listener(|v, _, _, cx| v.close(cx))),
                        )
                } else {
                    // ‹ Traces, in the accent, 8 round it
                    div().flex().p(pt(Space::S)).child(
                        div()
                            .id("trace-close")
                            .relative()
                            .flex()
                            .items_center()
                            .gap(pt(Space::XS))
                            .cursor_pointer()
                            .text_color(p.accent)
                            .child(track(&self.rects, A_CLOSE))
                            .child(icon("chevron.backward").color(p.accent))
                            .child("Traces")
                            .on_click(cx.listener(|v, _, _, cx| v.close(cx))),
                    )
                };
                d.child(
                    div()
                        .relative()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .h_full()
                        .min_w_0()
                        .child(top)
                        .child(div().flex_1().min_h_0().child(self.trace.clone())),
                )
            })
    }
}

impl Screen for NavigatorView {
    fn rects(&self) -> Rects {
        self.rects.clone()
    }

    fn focus(&self, window: &Window, cx: &App) -> Option<NodeId> {
        if self.search.focus_handle(cx).is_focused(window) {
            return Some(NodeId(A_SEARCH));
        }
        if self.focus.is_focused(window) {
            let at = self.selected().and_then(|s| self.shown.iter().position(|i| self.summaries.items[*i].id == s));
            return Some(NodeId(at.map_or(A_LIST, |p| A_ITEM0 + p as u64)));
        }
        // the open trace has the keys: its own answer (its filter, or its selected row)
        if self.opened.is_some() {
            return self.trace.read(cx).focus(window, cx);
        }
        None
    }

    fn focus_handles(&self, cx: &App) -> Vec<(NodeId, gpui::FocusHandle)> {
        let mut v = vec![(NodeId(A_SEARCH), self.search.focus_handle(cx))];
        if self.opened.is_some() {
            v.extend(self.trace.read(cx).focus_handles(cx));
        }
        v
    }

    fn fragment(&self, cx: &App) -> Fragment {
        let rects = self.rects.borrow();
        let mut nodes: Vec<(NodeId, Node)> = vec![];
        let mut kids = vec![];
        let node = |id: u64, mut n: Node, nodes: &mut Vec<(NodeId, Node)>| -> Option<NodeId> {
            let b = rects.get(&id)?;
            n.set_bounds(arect(*b));
            nodes.push((NodeId(id), n));
            Some(NodeId(id))
        };
        let mut s = Node::new(Role::SearchInput);
        s.set_label("Search traces");
        s.set_value(self.query.clone());
        s.add_action(A11yAction::SetValue);
        kids.extend(node(A_SEARCH, s, &mut nodes));
        for (id, name, v) in [(A_CHIP_AGENT, "Agent", self.agent.as_ref().map(|a| format!("@{a}"))), (A_CHIP_MACHINE, "Machine", self.machine.clone())] {
            let mut c = Node::new(Role::Button);
            c.set_label(format!("{name}: {}", v.unwrap_or_else(|| "any".into())));
            c.add_action(A11yAction::Click);
            kids.extend(node(id, c, &mut nodes));
        }
        let options: Vec<String> = match self.choosing {
            Some(Chip::Agent) => std::iter::once("Any agent".to_string()).chain(self.summaries.agents().into_iter().map(|a| format!("@{a}"))).collect(),
            Some(Chip::Machine) => std::iter::once("Any machine".to_string()).chain(self.summaries.machines()).collect(),
            None => vec![],
        };
        for (k, title) in options.into_iter().enumerate() {
            let mut o = Node::new(Role::Button);
            o.set_label(title);
            o.add_action(A11yAction::Click);
            kids.extend(node(A_OPTION0 + k as u64, o, &mut nodes));
        }
        let now = crate::unix_ms() / 1000.;
        let sel = self.selected();
        let mut items = vec![];
        for (pos, i) in self.shown.iter().enumerate() {
            let it = &self.summaries.items[*i];
            let mut n = Node::new(Role::ListItem);
            let state = if it.live { "live".to_string() } else { it.end.map(|e| ago(e, now)).unwrap_or_default() };
            n.set_label(format!("{}: {}, {}", it.title_or_thread(), it.meta(now), state));
            // the row's own name, as the Mac app's (TraceNavigator.swift: trace-item-<id>): its words tick with the
            // clock (a live trace's duration and cost, "4m ago"), so a check that a row is the same row reads this
            n.set_author_id(format!("trace-item-{}", it.id));
            n.set_selected(sel.as_deref() == Some(it.id.as_str()));
            n.add_action(A11yAction::Click);
            items.extend(node(A_ITEM0 + pos as u64, n, &mut nodes));
        }
        // a pane's "Older traces", at the list's end (drawn: it asked already)
        if self.lines.last() == Some(&Line::Older) {
            let mut o = Node::new(Role::Button);
            o.set_label("Older traces");
            o.set_author_id("trace-older");
            o.add_action(A11yAction::Click);
            items.extend(node(A_OLDER, o, &mut nodes));
        }
        let mut l = Node::new(Role::List);
        l.set_label(format!("Traces: {} listed", self.shown.len()));
        l.set_children(items);
        kids.extend(node(A_LIST, l, &mut nodes));
        if self.opened.is_some() {
            let mut o = Node::new(Role::Button);
            o.set_label("Open in a Panel");
            o.add_action(A11yAction::Click);
            kids.extend(node(A_POP_OUT, o, &mut nodes));
            let mut c = Node::new(Role::Button);
            c.set_label("Close the trace");
            c.add_action(A11yAction::Click);
            kids.extend(node(A_CLOSE, c, &mut nodes));
            let f = self.trace.read(cx).fragment(cx);
            kids.push(f.root);
            nodes.extend(f.nodes);
        }
        let mut root = Node::new(Role::Group);
        root.set_label("Trace navigator");
        root.set_children(kids);
        if let Some(b) = rects.get(&A_ROOT) {
            root.set_bounds(arect(*b));
        }
        nodes.push((NodeId(A_ROOT), root));
        Fragment { root: NodeId(A_ROOT), nodes, focus: None }
    }

    fn act(&mut self, req: &accesskit::ActionRequest, cx: &mut Context<Self>) -> bool {
        let id = req.target_node.0;
        if (tr::A_ROOT..tr::A_END).contains(&id) {
            return self.trace.update(cx, |t, cx| t.act(req, cx));
        }
        if !(A_ROOT..A_END).contains(&id) {
            return false;
        }
        match (id, req.action) {
            (A_SEARCH, A11yAction::SetValue) => {
                if let Some(accesskit::ActionData::Value(v)) = &req.data {
                    let v = v.to_string();
                    self.set_query(&v, cx);
                }
            }
            (A_CHIP_AGENT, A11yAction::Click) => {
                self.choosing = if self.choosing == Some(Chip::Agent) { None } else { Some(Chip::Agent) };
                cx.notify();
            }
            (A_CHIP_MACHINE, A11yAction::Click) => {
                self.choosing = if self.choosing == Some(Chip::Machine) { None } else { Some(Chip::Machine) };
                cx.notify();
            }
            (A_CLOSE, A11yAction::Click) => self.close(cx),
            (A_OLDER, A11yAction::Click) => {
                self.asked_before = None;
                return self.older(cx);
            }
            (A_POP_OUT, A11yAction::Click) => {
                self.pop_out(self.opened.clone(), cx);
            }
            _ if (A_OPTION0..A_ITEM0).contains(&id) => {
                let k = (id - A_OPTION0) as usize;
                match self.choosing {
                    Some(Chip::Agent) => {
                        let v = if k == 0 { None } else { self.summaries.agents().get(k - 1).cloned() };
                        self.set_agent(v, cx);
                    }
                    Some(Chip::Machine) => {
                        let v = if k == 0 { None } else { self.summaries.machines().get(k - 1).cloned() };
                        self.set_machine(v, cx);
                    }
                    None => return false,
                }
            }
            _ if (A_ITEM0..A_END).contains(&id) => {
                let Some(i) = self.shown.get((id - A_ITEM0) as usize) else { return false };
                self.selected = Some(self.summaries.items[*i].id.clone());
                self.open_selected(false, cx);
            }
            _ => return false,
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::TestAppContext;

    fn nav(cx: &mut TestAppContext) -> Entity<NavigatorView> {
        cx.update(|cx| next_theme::install(cx, "night"));
        cx.update(|cx| new(next_board::fixture(), cx))
    }

    #[gpui::test]
    fn it_lists_running_first(cx: &mut TestAppContext) {
        let v = nav(cx);
        v.read_with(cx, |v, _| {
            assert_eq!(v.listed().len(), 14);
            assert_eq!(v.headings()[0], "Running");
            assert_eq!(v.selected().as_deref(), Some("28818"));
            assert_eq!(v.live.len(), 1, "the live row's trace, for its bars");
        });
    }

    #[gpui::test]
    fn search_chips_and_opening(cx: &mut TestAppContext) {
        let v = nav(cx);
        v.update(cx, |v, cx| v.set_query("openrouter", cx));
        v.read_with(cx, |v, _| assert_eq!(v.listed(), ["38611"]));
        v.update(cx, |v, cx| v.open_selected(false, cx));
        v.read_with(cx, |v, cx| {
            assert_eq!(v.opened(), Some("ch_38611"));
            let t = v.trace().read(cx);
            assert_eq!(t.thread(), Some("ch_38611"));
            assert!(t.tree().is_some(), "a made-up trace for a row the fixtures have no GetTrace of");
        });
        v.update(cx, |v, cx| {
            v.set_query("", cx);
            v.set_machine(Some("nixos".into()), cx);
        });
        v.read_with(cx, |v, _| {
            let s = v.summaries();
            assert!(v.listed().iter().all(|id| s.items.iter().find(|i| i.id == *id).unwrap().machines.contains(&"nixos".into())));
        });
        v.update(cx, |v, cx| v.close(cx));
        v.read_with(cx, |v, _| assert!(v.opened().is_none()));
    }

    /// VEL-103: a pane's navigator lists what its pane gives (the board's list doesn't replace it), asks its holder to
    /// open a picked trace's pane (the right says Loading… until it's given), says when that's closed, and at its end asks
    /// for older traces once for each oldest end.
    #[gpui::test]
    fn a_panes_navigator_lists_its_block_and_asks_its_holder(cx: &mut TestAppContext) {
        cx.update(|cx| next_theme::install(cx, "night"));
        let board = next_board::fixture();
        let mut list = board.borrow().traces(7);
        list.items.truncate(5);
        list.more = true;
        let mut compact = board.borrow().trace("ch_28818").expect("the running trace");
        compact.compact = true;
        let v = cx.update(|cx| new(board, cx));
        let heard = std::rc::Rc::new(std::cell::RefCell::new(Vec::<NavigatorEvent>::new()));
        let h = heard.clone();
        cx.update(|cx| cx.subscribe(&v, move |_, e: &NavigatorEvent, _| h.borrow_mut().push(e.clone())).detach());
        v.update(cx, |v, cx| v.given(&list, &[&compact], cx));
        v.update(cx, |v, cx| v.reload(cx));
        v.read_with(cx, |v, _| {
            assert!(v.is_pane());
            assert_eq!(v.listed().len(), 5, "the pane's list, not the board's 14");
            assert_eq!(v.live.len(), 1, "the running line's bars, from its compact waterfall");
            assert_eq!(v.lines.last(), Some(&Line::Older), "Older traces at its end");
        });
        v.update(cx, |v, cx| v.open_selected(false, cx));
        v.read_with(cx, |v, cx| {
            assert_eq!(v.opened(), Some("ch_28818"));
            let t = v.trace().read(cx);
            assert!(t.thread().is_none() && t.tree().is_none(), "nothing asked of the board: Loading… until it's given");
        });
        assert_eq!(heard.borrow().last(), Some(&NavigatorEvent::Open("ch_28818".into())));
        let oldest = v.read_with(cx, |v, _| v.oldest_end()).expect("an ended trace listed");
        v.update(cx, |v, cx| {
            assert!(v.older(cx), "older traces asked for");
            assert!(!v.older(cx), "once for each oldest end");
        });
        assert_eq!(heard.borrow().last(), Some(&NavigatorEvent::More(oldest)));
        v.update(cx, |v, cx| v.close(cx));
        assert_eq!(heard.borrow().last(), Some(&NavigatorEvent::Close));
        assert_eq!(heard.borrow().len(), 3, "Open, More, Close");
    }

    struct Host(Entity<NavigatorView>);
    impl Render for Host {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().size_full().child(self.0.clone())
        }
    }

    #[gpui::test]
    fn opt_return_or_its_button_pops_the_trace_out_into_a_panel_of_its_own(cx: &mut TestAppContext) {
        cx.update(|cx| {
            next_theme::install(cx, "night");
            next_ui::text_input::bind_keys(cx);
        });
        let (host, cx) = cx.add_window_view(|_, cx| Host(new(next_board::fixture(), cx)));
        let v = host.read_with(cx, |h, _| h.0.clone());
        let popped = std::rc::Rc::new(std::cell::RefCell::new(Vec::<String>::new()));
        cx.update(|_, cx| {
            let popped = popped.clone();
            cx.subscribe(&v, move |_, e: &NavigatorEvent, _| {
                let NavigatorEvent::PopOut(t) = e else { return };
                popped.borrow_mut().push(t.clone());
            })
            .detach();
        });
        let draw = |cx: &mut gpui::VisualTestContext| {
            cx.update(|w, cx| {
                w.refresh();
                w.draw(cx).clear();
            });
            cx.run_until_parked();
        };
        // in the list: the picked line's thread, and nothing was open on the right
        cx.update(|window, cx| window.focus(&v.read(cx).focus));
        cx.simulate_keystrokes("alt-enter");
        assert_eq!(*popped.borrow(), ["ch_28818"]);
        v.read_with(cx, |v, _| assert!(v.opened().is_none()));
        // opened on the right with the keys (↩), then ⌥↩ from inside the trace: out, and gone from the right
        cx.simulate_keystrokes("enter");
        draw(cx);
        cx.update(|window, cx| {
            assert_eq!(v.read(cx).opened(), Some("ch_28818"));
            assert!(v.read(cx).trace().focus_handle(cx).contains_focused(window, cx), "the trace has the keys");
        });
        cx.simulate_keystrokes("alt-enter");
        draw(cx);
        assert_eq!(*popped.borrow(), ["ch_28818", "ch_28818"]);
        cx.update(|window, cx| {
            assert!(v.read(cx).opened().is_none(), "gone from the right");
            assert!(v.read(cx).focus.is_focused(window), "the list has the keys back");
        });
        // the button over the trace on the right
        v.update(cx, |v, cx| {
            v.set_query("openrouter", cx);
            v.open_selected(false, cx);
        });
        draw(cx);
        let b = v.read_with(cx, |v, _| v.rects.borrow().get(&A_POP_OUT).copied()).expect("the button is drawn while a trace is open");
        cx.simulate_click(b.center(), gpui::Modifiers::none());
        draw(cx);
        assert_eq!(popped.borrow().last().map(String::as_str), Some("ch_38611"));
        v.read_with(cx, |v, _| assert!(v.opened().is_none()));
        // and through the accessibility tree: the button is there only while a trace is open
        let ids = |v: &NavigatorView, cx: &App| v.fragment(cx).nodes.iter().map(|(id, _)| id.0).collect::<Vec<_>>();
        cx.update(|_, cx| assert!(!ids(v.read(cx), cx).contains(&A_POP_OUT)));
    }

    #[gpui::test]
    fn esc_in_the_search_clears_it_then_gives_the_keys_back(cx: &mut TestAppContext) {
        cx.update(|cx| {
            next_theme::install(cx, "night");
            next_ui::text_input::bind_keys(cx);
        });
        let (host, cx) = cx.add_window_view(|_, cx| Host(new(next_board::fixture(), cx)));
        let v = host.read_with(cx, |h, _| h.0.clone());
        cx.update(|window, cx| window.focus(&v.read(cx).focus));
        cx.simulate_keystrokes("/");
        cx.simulate_input("openrouter");
        v.read_with(cx, |v, _| assert_eq!(v.listed(), ["38611"]));
        cx.update(|window, cx| assert!(v.read(cx).search.focus_handle(cx).is_focused(window)));
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        v.read_with(cx, |v, _| assert_eq!(v.listed().len(), 14, "the search is cleared"));
        cx.update(|window, cx| assert!(v.read(cx).search.focus_handle(cx).is_focused(window), "and keeps the keys"));
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        cx.update(|window, cx| {
            assert!(v.read(cx).focus.is_focused(window), "the list has the keys");
            assert!(!v.read(cx).search.focus_handle(cx).is_focused(window));
        });
    }

    #[gpui::test]
    fn the_trees_focus_is_the_input_that_has_it(cx: &mut TestAppContext) {
        cx.update(|cx| {
            next_theme::install(cx, "night");
            next_ui::text_input::bind_keys(cx);
        });
        let (host, cx) = cx.add_window_view(|_, cx| Host(new(next_board::fixture(), cx)));
        let v = host.read_with(cx, |h, _| h.0.clone());
        cx.update(|window, cx| {
            next_ui::a11y::attach_untethered(window, cx, "test");
            next_ui::a11y::add_screen(cx, &v);
            window.focus(&v.read(cx).search.focus_handle(cx));
            window.draw(cx).clear();
            assert_eq!(next_ui::a11y::focused(cx, window), NodeId(A_SEARCH));
            window.focus(&v.read(cx).focus);
            window.draw(cx).clear();
            assert_eq!(next_ui::a11y::focused(cx, window), NodeId(A_ITEM0), "the selected row");
        });
    }

    #[gpui::test]
    fn each_row_has_its_traces_own_name_beside_words_that_tick(cx: &mut TestAppContext) {
        cx.update(|cx| next_theme::install(cx, "night"));
        let (host, cx) = cx.add_window_view(|_, cx| Host(new(next_board::fixture(), cx)));
        let v = host.read_with(cx, |h, _| h.0.clone());
        cx.update(|w, cx| {
            w.refresh();
            w.draw(cx).clear();
        });
        cx.run_until_parked();
        cx.update(|_, cx| {
            let f = v.read(cx).fragment(cx);
            let row = |pos: u64| f.nodes.iter().find(|(id, _)| id.0 == A_ITEM0 + pos).map(|(_, n)| n.clone()).expect("the row is drawn");
            let (first, second) = (row(0), row(1));
            // the live one: its words hold its duration and cost, which move on as it runs
            assert!(first.label().is_some_and(|l| l.starts_with("Planning: ") && l.ends_with(", live")), "{:?}", first.label());
            assert_eq!(first.author_id(), Some("trace-item-28818"));
            assert_eq!(first.is_selected(), Some(true));
            let listed = v.read(cx).listed();
            assert_eq!(second.author_id().map(str::to_string), Some(format!("trace-item-{}", listed[1])));
            assert_eq!(second.is_selected(), Some(false));
        });
    }
}
