//! The call bar (CallCard.swift's CallBar), piece 4 of VEL-109: the call you're in, as you browse.
//!
//! - the sidebar's foot (`.callBarFoot()`): a green card with the call's thread and channel ("v1 · #pm-voice") and its
//!   clock, who's talking (else "Starting…", else how many are in), who's finishing a run first ("Loupe finishing a
//!   run"), the faces; a click on any of that opens the call. Under them Mute, Raise Hand and Leave (red), in a row.
//! - the toolbar's pill while the sidebar is hidden (⌘B): the faces and the clock (a click opens it), then Leave.
//!
//! Swift's accessibility ids: call-bar, call-bar-open, call-bar-mute, call-bar-hand, call-bar-leave, call-bar-busy.
//! What it shows is the call pane's own Look (pane.rs): the faces as its pane says them, your mute and hand. The app
//! puts it in the sidebar and the toolbar, and does Open (its call's panel, `open_call_panel`); Mute, Hand and Leave
//! go to the board here (`act`), as the panel's own buttons send them.

use std::rc::Rc;

use gpui::{AnyElement, App, FontWeight, Window, div, prelude::*};
use next_board::calls::{self, Call, Phase};
use next_board::SharedBoard;
use next_theme::tokens::{Fill, Radius, Space, TypeStyle, Typed, alpha, pt};
use next_theme::{Palette, icon};
use next_ui::accesskit::{Action as A11yAction, Node, NodeId, Role};
use next_ui::{Rects, arect, track};

use crate::pane::{Face, Look};

/// the bar's node ids, in the sidebar's band (the window's 100..2000, which the sidebar's column forgets as it draws):
/// the bar, its open area, Mute, Raise Hand, Leave, the busy line
pub const A_BAR: u64 = 160;
pub const A_BAR_OPEN: u64 = 161;
pub const A_BAR_MUTE: u64 = 162;
pub const A_BAR_HAND: u64 = 163;
pub const A_BAR_LEAVE: u64 = 164;
pub const A_BAR_BUSY: u64 = 165;
/// the pill's, in the list column's band (2000..9000, its toolbar's, before the rows at 2100): the pill, its open
/// part, Leave
pub const A_PILL: u64 = 2050;
pub const A_PILL_OPEN: u64 = 2051;
pub const A_PILL_LEAVE: u64 = 2052;

/// What a click on the bar asks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BarAct {
    /// its call's panel, forward (the app's `open_call_panel`)
    Open,
    Mute,
    Hand,
    Leave,
}

/// The bar's call, read once a draw: this device's call, the pane's look of it, and its place's words.
pub struct Bar {
    pub call: Call,
    pub look: Look,
    /// "v1 · #pm-voice": its thread, and its channel where it has one
    pub title: String,
}

impl Bar {
    /// This device's call, as the bar shows it: None while you're in none.
    pub fn of(board: &SharedBoard) -> Option<Bar> {
        let call = board.borrow().calls()?.mine()?.clone();
        let (look, _) = Look::of(board, &call.id);
        let title = {
            let b = board.borrow();
            let thread = calls::thread_of(&call);
            b.channels().iter().find_map(|c| b.threads(&c.id).into_iter().find(|t| t.id == thread).map(|t| (c.clone(), t))).map(|(c, t)| {
                match c.name.as_deref().filter(|n| !n.is_empty() && !next_board::is_dm(&c)) {
                    Some(name) => format!("{} · #{name}", t.title),
                    None => t.title.clone(),
                }
            })
        };
        Some(Bar { title: title.unwrap_or_else(|| "Call".into()), call, look })
    }

    /// how long it's gone on ("6:12"); nothing before core says when it started
    pub fn clock(&self, now: i64) -> String {
        calls::length(&self.call, now).map(calls::clock).unwrap_or_default()
    }

    /// the faces as its pane has them; before it does, who core says is in it
    pub fn faces(&self) -> Vec<Face> {
        let faces = self.look.faces();
        if self.look.feed.is_some() {
            return faces;
        }
        let mut out: Vec<Face> = self
            .call
            .members
            .iter()
            .map(|m| {
                let r = m.member.as_option();
                let handle = r.map(|r| self.handle_of(&r.id, &r.name)).unwrap_or_default();
                Face { name: self.look.name(&handle), me: handle == self.look.me, handle, agent: m.agent, speaking: false, hand: m.hand, muted: m.muted, busy: None }
            })
            .collect();
        out.extend(faces.into_iter().filter(|f| f.busy.is_some()));
        out
    }

    fn handle_of(&self, id: &str, name: &str) -> String {
        self.look.members.iter().find(|m| m.id == id).map(|m| m.handle.clone()).unwrap_or_else(|| name.to_string())
    }

    /// your mic is off: as its pane has it, else as core does
    pub fn muted(&self) -> bool {
        match &self.look.feed {
            Some(f) => f.muted,
            None => self.look.store.my_member().is_some_and(|m| m.muted),
        }
    }

    /// your hand's up
    pub fn hand_up(&self) -> bool {
        match &self.look.feed {
            Some(f) => f.hand,
            None => self.look.store.my_member().is_some_and(|m| m.hand),
        }
    }

    /// The bar's line (CallWords.speaking): "Starting…"; who's talking ("Loupe is speaking", "You are speaking",
    /// "James and Loupe are speaking"); else how many are in ("1 in the call", "3 in the call").
    pub fn line(&self) -> String {
        if calls::phase(&self.call) == Phase::Starting {
            return "Starting…".into();
        }
        let faces = self.faces();
        let talking: Vec<&Face> = faces.iter().filter(|f| f.speaking && f.busy.is_none()).collect();
        match talking.as_slice() {
            [one] => format!("{} {} speaking", one.name, if one.me { "are" } else { "is" }),
            [] => {
                let n = faces.iter().filter(|f| f.busy.is_none()).count();
                format!("{n} in the call")
            }
            many => format!("{} are speaking", calls::names(&many.iter().map(|f| f.name.clone()).collect::<Vec<_>>())),
        }
    }

    /// Who's finishing a run before they join (CallWords.busy): "Loupe finishing a run", "Loupe and Cairn finishing
    /// runs"; None with nobody busy (or only ones joining now).
    pub fn busy(&self) -> Option<String> {
        let names: Vec<String> = calls::busy(&self.call).into_iter().filter(|w| w.run.as_option().is_some()).map(|w| {
            let id = calls::wait_agent(w);
            let handle = self.handle_of(id, id);
            self.look.name(&handle)
        }).collect();
        match names.len() {
            0 => None,
            1 => Some(format!("{} finishing a run", names[0])),
            _ => Some(format!("{} finishing runs", calls::names(&names))),
        }
    }

    /// What the window's sidebar and toolbar draw from: drawn again when it changes (the clock once a second).
    pub fn sig(&self, now: i64) -> String {
        format!("{}|{}|{}|{}|{}|{}|{:?}", self.call.id, self.clock(now), self.line(), self.busy().unwrap_or_default(), self.muted(), self.hand_up(), calls::phase(&self.call))
    }
}

/// Mute, Hand or Leave from the bar, as the call's panel sends them: its pane at once, then core.
pub fn act(board: &SharedBoard, bar: &Bar, a: BarAct) {
    let feed = board.borrow().call_feed(&bar.call.id);
    match a {
        BarAct::Open => {}
        BarAct::Mute => {
            let on = !bar.muted();
            if let Some(f) = &feed {
                f.set_muted(on);
            }
            board.borrow_mut().set_call_muted(on);
        }
        BarAct::Hand => {
            let up = !bar.hand_up();
            if let Some(f) = &feed {
                f.set_hand(up);
            }
            board.borrow_mut().set_call_hand(up);
        }
        BarAct::Leave => board.borrow_mut().leave_call(),
    }
}

/// A call's faces in a row, overlapping a little (CallFaceRow): at most `most`, then "+3"; a ring while one's heard,
/// a raised hand or your mic off on its corner, a clock on a busy agent's.
pub fn faces(list: &[Face], size: f32, most: usize, p: &Palette) -> AnyElement {
    let mut row = div().flex().items_center();
    for (i, f) in list.iter().take(most).enumerate() {
        let badge = if f.hand {
            Some(("hand.raised.fill", p.warm))
        } else if f.muted {
            Some(("mic.slash.fill", p.dim))
        } else if f.busy.is_some() {
            Some(("clock.fill", p.dim))
        } else {
            None
        };
        row = row.child(
            div()
                .relative()
                .flex_none()
                .p(pt(3.))
                .when(i > 0, |d| d.ml(pt(-size * 0.22)))
                .when(f.busy.is_some(), |d| d.opacity(0.45))
                .child(next_posts::post::face(&f.handle, &f.name, f.agent, size, p))
                .when(f.speaking, |d| d.child(div().absolute().inset_0().rounded_full().border_2().border_color(p.done)))
                .when_some(badge, |d, (symbol, tint)| {
                    d.child(
                        div()
                            .absolute()
                            .right_0()
                            .bottom_0()
                            .p(pt(2.))
                            .rounded_full()
                            .bg(p.surface)
                            .child(icon(symbol).size(size * 0.32).weight(FontWeight::BOLD).color(tint)),
                    )
                }),
        );
    }
    if list.len() > most {
        row = row.child(div().pl(pt(size * 0.3)).typed(TypeStyle::Caption, p).font_weight(FontWeight::SEMIBOLD).text_color(p.dim).child(format!("+{}", list.len() - most)));
    }
    row.into_any_element()
}

fn click(on: &Rc<dyn Fn(BarAct, &mut Window, &mut App)>, a: BarAct) -> impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static {
    let on = on.clone();
    move |_, window, cx| {
        cx.stop_propagation();
        on(a, window, cx)
    }
}

/// One of the bar's buttons, in a row of equal ones: its symbol, its words for a tooltip, and whether it's on (warm).
fn control(id: &'static str, node: u64, (symbol, words, on): (&'static str, String, bool), p: &Palette, rects: &Rects, f: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .debug_selector(move || id.to_string())
        .relative()
        .flex_1()
        .flex()
        .items_center()
        .justify_center()
        .py(pt(5.))
        .rounded(pt(Radius::CONTROL))
        .cursor_pointer()
        .border_1()
        .border_color(if on { alpha(p.warm, Fill::EDGE) } else { p.edge })
        .bg(if on { alpha(p.warm, Fill::CHIP) } else { alpha(p.text, Fill::HOVER) })
        .child(track(rects, node))
        .child(icon(symbol).size(TypeStyle::Body.size()).color(if on { p.warm } else { p.text }))
        .tooltip(next_ui::tip(words))
        .on_click(f)
}

/// Leave, red always (the Mac's: a prominent button greys in a window that isn't key, loupe 21420 [21679]).
fn leave(id: &'static str, node: u64, wide: bool, p: &Palette, rects: &Rects, f: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .debug_selector(move || id.to_string())
        .relative()
        .when(wide, |d| d.flex_1())
        .flex()
        .items_center()
        .justify_center()
        .py(pt(5.))
        .px(pt(Space::S))
        .rounded(pt(Radius::CONTROL))
        .cursor_pointer()
        .bg(p.alert)
        .child(track(rects, node))
        .child(icon("phone.down.fill").size(TypeStyle::Body.size()).color(p.alert_ink))
        .tooltip(next_ui::tip("Leave the call (⇧⌘H)"))
        .on_click(f)
}

/// The bar at the sidebar's foot.
pub fn sidebar(bar: &Bar, p: &Palette, rects: &Rects, now: i64, on: Rc<dyn Fn(BarAct, &mut Window, &mut App)>) -> AnyElement {
    let live = calls::phase(&bar.call) == Phase::Live;
    let muted = bar.muted();
    let up = bar.hand_up();
    let open = div()
        .id("call-bar-open")
        .debug_selector(|| "call-bar-open".to_string())
        .relative()
        .flex()
        .flex_col()
        .gap(pt(Space::S))
        .w_full()
        .cursor_pointer()
        .child(track(rects, A_BAR_OPEN))
        .child(
            div()
                .flex()
                .items_center()
                .gap(pt(Space::S))
                .child(div().flex_none().size(pt(7.)).rounded_full().bg(if live { p.done } else { p.warm }))
                .child(div().flex_1().min_w_0().typed(TypeStyle::Subheadline, p).font_weight(FontWeight::SEMIBOLD).truncate().child(bar.title.clone()))
                .child(div().flex_none().mono(TypeStyle::Caption).text_color(p.dim).child(bar.clock(now))),
        )
        .child(div().typed(TypeStyle::Caption, p).text_color(p.dim).truncate().child(bar.line()))
        .when_some(bar.busy(), |d, busy| {
            d.child(
                div()
                    .relative()
                    .flex()
                    .items_center()
                    .gap(pt(Space::XS))
                    .typed(TypeStyle::Caption, p)
                    .text_color(p.dim)
                    .child(track(rects, A_BAR_BUSY))
                    .child(icon("clock").size(TypeStyle::Caption.size()).color(p.dim))
                    .child(div().truncate().child(busy)),
            )
        })
        .child(faces(&bar.faces(), 24., 5, p))
        .tooltip(next_ui::tip("Open the call (⌥⌘3)"))
        .on_click(click(&on, BarAct::Open));
    div()
        .id("call-bar")
        .relative()
        .m(pt(Space::S))
        .p(pt(Space::M))
        .flex()
        .flex_col()
        .gap(pt(Space::S))
        .rounded(pt(Radius::CARD))
        .bg(alpha(p.done, Fill::CARD))
        .border_1()
        .border_color(alpha(p.done, Fill::EDGE))
        .typed(TypeStyle::Body, p)
        .text_color(p.text)
        .child(track(rects, A_BAR))
        .child(open)
        .child(
            div()
                .flex()
                .items_center()
                .gap(pt(Space::S))
                .child(control("call-bar-mute", A_BAR_MUTE, (if muted { "mic.slash.fill" } else { "mic.fill" }, if muted { "Unmute".into() } else { "Mute".into() }, muted), p, rects, click(&on, BarAct::Mute)))
                .child(control("call-bar-hand", A_BAR_HAND, ("hand.raised.fill", if up { "Lower Hand".into() } else { "Raise Hand".into() }, up), p, rects, click(&on, BarAct::Hand)))
                .child(leave("call-bar-leave", A_BAR_LEAVE, true, p, rects, click(&on, BarAct::Leave))),
        )
        .into_any_element()
}

/// The toolbar's pill, while the sidebar is hidden: the faces and the clock (a click opens the call), then Leave.
pub fn pill(bar: &Bar, p: &Palette, rects: &Rects, now: i64, on: Rc<dyn Fn(BarAct, &mut Window, &mut App)>) -> AnyElement {
    div()
        .id("call-bar")
        .relative()
        .flex()
        .items_center()
        .gap(pt(Space::XS))
        .child(track(rects, A_PILL))
        .child(
            div()
                .id("call-bar-open")
                .relative()
                .flex()
                .items_center()
                .gap(pt(Space::XS))
                .px(pt(Space::S))
                .py(pt(2.))
                .rounded(pt(Radius::CONTROL))
                .cursor_pointer()
                .bg(alpha(p.done, Fill::CHIP))
                .child(track(rects, A_PILL_OPEN))
                .child(faces(&bar.faces(), 18., 3, p))
                .child(div().typed(TypeStyle::Callout, p).text_color(p.text).child(bar.clock(now)))
                .tooltip(next_ui::tip("Open the call (⌥⌘3)"))
                .on_click(click(&on, BarAct::Open)),
        )
        .child(leave("call-bar-leave", A_PILL_LEAVE, false, p, rects, click(&on, BarAct::Leave)))
        .into_any_element()
}

/// The bar's nodes (the sidebar's, or the pill's), with Swift's ids: a Group "call-bar" of its open button (its line
/// for a label), Mute, Raise Hand, Leave, and the busy line. The ids added, for its parent's children.
pub fn nodes(bar: &Bar, rects: &Rects, now: i64, pill: bool, nodes: &mut Vec<(NodeId, Node)>) -> Vec<NodeId> {
    let rects = rects.borrow();
    let (root, open, leave) = if pill { (A_PILL, A_PILL_OPEN, A_PILL_LEAVE) } else { (A_BAR, A_BAR_OPEN, A_BAR_LEAVE) };
    let Some(b) = rects.get(&root) else { return vec![] };
    let mut kids = vec![];
    let mut add = |id: u64, role: Role, author: &str, label: String, click: bool, toggled: Option<bool>, nodes: &mut Vec<(NodeId, Node)>| {
        let Some(b) = rects.get(&id) else { return };
        let mut n = Node::new(role);
        n.set_label(label);
        n.set_author_id(author);
        if click {
            n.add_action(A11yAction::Click);
        }
        if let Some(on) = toggled {
            n.set_selected(on);
        }
        n.set_bounds(arect(*b));
        nodes.push((NodeId(id), n));
        kids.push(NodeId(id));
    };
    add(open, Role::Button, "call-bar-open", format!("{}, {}, {}: opens the call", bar.title, bar.clock(now), bar.line()), true, None, nodes);
    if !pill {
        add(A_BAR_MUTE, Role::Button, "call-bar-mute", if bar.muted() { "Unmute".into() } else { "Mute".into() }, true, Some(bar.muted()), nodes);
        add(A_BAR_HAND, Role::Button, "call-bar-hand", if bar.hand_up() { "Lower Hand".into() } else { "Raise Hand".into() }, true, Some(bar.hand_up()), nodes);
    }
    add(leave, Role::Button, "call-bar-leave", "Leave".into(), true, None, nodes);
    if !pill && let Some(busy) = bar.busy() {
        add(A_BAR_BUSY, Role::Label, "call-bar-busy", busy, false, None, nodes);
    }
    let mut g = Node::new(Role::Group);
    g.set_label(format!("In a call: {}", bar.title));
    g.set_author_id("call-bar");
    g.set_bounds(arect(*b));
    g.set_children(kids);
    nodes.push((NodeId(root), g));
    vec![NodeId(root)]
}

/// A press on one of the bar's nodes: what a click on it is. None: not one of its.
pub fn press(id: u64) -> Option<BarAct> {
    match id {
        A_BAR_OPEN | A_PILL_OPEN => Some(BarAct::Open),
        A_BAR_MUTE => Some(BarAct::Mute),
        A_BAR_HAND => Some(BarAct::Hand),
        A_BAR_LEAVE | A_PILL_LEAVE => Some(BarAct::Leave),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use next_board::calls_fixture::{BUSY_AGENT, LIVE_CALL};
    use next_board::pb;
    use next_board::{Board as _, FixtureBoard};
    use std::cell::RefCell;

    fn board() -> (Rc<RefCell<FixtureBoard>>, SharedBoard) {
        let f = Rc::new(RefCell::new(FixtureBoard::new()));
        let b: SharedBoard = f.clone();
        (f, b)
    }

    /// No call here: no bar. In the fixture's live call: its thread and channel, its clock, who's in it, and the busy
    /// agent finishing a run (VOICE-40).
    #[test]
    fn the_bar_shows_the_call_youre_in() {
        let (f, b) = board();
        assert!(Bar::of(&b).is_none(), "in no call");
        f.borrow_mut().join_call(LIVE_CALL).unwrap();
        let bar = Bar::of(&b).expect("the bar");
        assert_eq!(bar.call.id, LIVE_CALL);
        assert!(bar.title.starts_with("VEL-29 shell"), "{}", bar.title);
        assert!(bar.clock(next_board::unix_now()).contains(':'));
        assert_eq!(bar.line(), "3 in the call", "james-briggs, velocity and you");
        assert_eq!(bar.busy().as_deref(), Some("Vel29 Reply finishing a run"));
        assert!(calls::busy(&bar.call).iter().any(|w| calls::wait_agent(w) == BUSY_AGENT));
        let me: Option<&pb::CallMember> = calls::member(&bar.call, "mem_2");
        assert!(me.is_some(), "you're in it");
    }

    /// Mute, Hand and Leave go to the board as the panel's buttons send them.
    #[test]
    fn mute_hand_and_leave_go_to_the_board() {
        let (f, b) = board();
        f.borrow_mut().join_call(LIVE_CALL).unwrap();
        let bar = Bar::of(&b).unwrap();
        assert!(!bar.muted() && !bar.hand_up());
        act(&b, &bar, BarAct::Mute);
        let bar = Bar::of(&b).unwrap();
        assert!(bar.muted(), "muted");
        act(&b, &bar, BarAct::Hand);
        act(&b, &Bar::of(&b).unwrap(), BarAct::Leave);
        assert!(Bar::of(&b).is_none(), "left: no bar");
        let acts = f.borrow().acts().to_vec();
        assert_eq!(acts[1..], [format!("UpdateCallMember {LIVE_CALL} muted=true"), format!("UpdateCallMember {LIVE_CALL} hand=true"), format!("LeaveCall {LIVE_CALL}")]);
        assert_eq!(press(A_BAR_MUTE), Some(BarAct::Mute));
        assert_eq!(press(A_PILL_LEAVE), Some(BarAct::Leave));
        assert_eq!(press(9_999), None);
    }
}
