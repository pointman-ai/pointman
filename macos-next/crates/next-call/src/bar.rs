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

use gpui::{AnyElement, App, FontWeight, Window, div, prelude::*, px};
use next_board::calls::{self, Call, Phase};
use next_board::SharedBoard;
use next_theme::tokens::{Fill, Radius, Space, TypeStyle, Typed, alpha, pt};
use next_theme::{Palette, icon};
use next_posts::call_card::{CardFace, face_row};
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
/// only to lay out by: the pill's faces and its clock
pub const A_PILL_FACES: u64 = 2053;
pub const A_PILL_CLOCK: u64 = 2054;

/// the pill's faces, 18 points across (CallBar's `CallFaceRow(size: 18, most: 3)`)
pub const PILL_FACE: f32 = 18.;
/// the pill's height: a face in its room, 2 points over and under
const PILL_H: f32 = PILL_FACE + 6. + 4.;

/// How much of the pill a toolbar has room for, the most first. As it narrows the faces give way first, then Open's
/// chip; the clock and Leave go last, together (the app picks one by the widths `pill_sizes` measures).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PillLook {
    /// the faces and the clock in Open's chip, then Leave
    All,
    /// the clock in Open's chip, then Leave
    Chip,
    /// the clock alone (a click on it still opens the call), then Leave
    Clock,
}

impl PillLook {
    /// How wide it's drawn, in px: `u` px a point, and its faces', clock's and Leave's widths as `pill_sizes` has them.
    pub fn width(self, u: f32, faces: f32, clock: f32, leave: f32) -> f32 {
        let (gap, chip) = (Space::XS * u, 2. * Space::S * u);
        match self {
            PillLook::All => chip + faces + gap + clock + gap + leave,
            PillLook::Chip => chip + clock + gap + leave,
            PillLook::Clock => clock + gap + leave,
        }
    }
}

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
/// a raised hand or your mic off on its corner, a busy agent's dimmed with a clock. The card's row
/// (`next_posts::call_card::face_row`): its faces in a box as wide as they are together, so what's beside them starts
/// after the last.
pub fn faces(list: &[Face], size: f32, most: usize, p: &Palette) -> gpui::Div {
    let dots: Vec<CardFace> = list
        .iter()
        .map(|f| CardFace { handle: f.handle.clone(), name: f.name.clone(), agent: f.agent, waiting: f.busy.is_some(), busy: f.busy.is_some(), speaking: f.speaking, hand: f.hand, muted: f.muted })
        .collect();
    face_row(&dots, size, most, p)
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
    leave_look(p)
        .id(id)
        .debug_selector(move || id.to_string())
        .relative()
        .when(wide, |d| d.flex_1())
        .cursor_pointer()
        .child(track(rects, node))
        .tooltip(next_ui::tip("Leave the call (⇧⌘H)"))
        .on_click(f)
}

/// Leave's look: the phone on red
fn leave_look(p: &Palette) -> gpui::Div {
    div()
        .flex()
        .items_center()
        .justify_center()
        .py(pt(5.))
        .px(pt(Space::S))
        .rounded(pt(Radius::CONTROL))
        .bg(p.alert)
        .child(icon("phone.down.fill").size(TypeStyle::Body.size()).color(p.alert_ink))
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

/// The toolbar's pill, while the sidebar is hidden: the faces and the clock (a click opens the call), then Leave, as
/// much of it as `look` says (PillLook: the toolbar picks it, so it gives way a part at a time, never half of one).
pub fn pill(bar: &Bar, look: PillLook, p: &Palette, rects: &Rects, now: i64, on: Rc<dyn Fn(BarAct, &mut Window, &mut App)>) -> AnyElement {
    let open = div()
        .id("call-bar-open")
        .relative()
        .flex_none()
        .h(pt(PILL_H))
        .flex()
        .items_center()
        .gap(pt(Space::XS))
        .cursor_pointer()
        .when(look != PillLook::Clock, |d| d.px(pt(Space::S)).rounded(pt(Radius::CONTROL)).bg(alpha(p.done, Fill::CHIP)))
        .child(track(rects, A_PILL_OPEN))
        .when(look == PillLook::All, |d| d.child(faces(&bar.faces(), PILL_FACE, 3, p).child(track(rects, A_PILL_FACES))))
        .child(pill_clock(bar, now, p).child(track(rects, A_PILL_CLOCK)))
        .tooltip(next_ui::tip("Open the call (⌥⌘3)"))
        .on_click(click(&on, BarAct::Open));
    div()
        .id("call-bar")
        .relative()
        .flex_none()
        .h(pt(PILL_H))
        .flex()
        .items_center()
        .gap(pt(Space::XS))
        .child(track(rects, A_PILL))
        .child(open)
        .child(leave("call-bar-leave", A_PILL_LEAVE, false, p, rects, click(&on, BarAct::Leave)).flex_none())
        .into_any_element()
}

/// the pill's clock
fn pill_clock(bar: &Bar, now: i64, p: &Palette) -> gpui::Div {
    div().relative().flex_none().typed(TypeStyle::Callout, p).text_color(p.text).child(bar.clock(now))
}

/// An unseen copy of the pill's faces, clock and Leave, 0 high, each at its own width (tracked at `ids`, in that order):
/// what a toolbar picks a PillLook by. It's the same whichever look is drawn, so the pick can't swing from one frame
/// to the next.
pub fn pill_sizes(bar: &Bar, p: &Palette, rects: &Rects, now: i64, ids: [u64; 3]) -> gpui::Div {
    div()
        .absolute()
        .top_0()
        .left_0()
        .h(px(0.))
        .overflow_hidden()
        .flex()
        .items_start()
        .child(faces(&bar.faces(), PILL_FACE, 3, p).flex_none().child(track(rects, ids[0])))
        .child(pill_clock(bar, now, p).child(track(rects, ids[1])))
        .child(leave_look(p).relative().flex_none().child(track(rects, ids[2])))
}

/// The bar's nodes (the sidebar's, or the pill's), with Swift's ids: a Group "call-bar" of its open button (its line
/// for a label), Mute, Raise Hand, Leave, and the busy line. The ids added, for its parent's children.
pub fn nodes(bar: &Bar, rects: &Rects, now: i64, pill: bool, nodes: &mut Vec<(NodeId, Node)>) -> Vec<NodeId> {
    let rects = rects.borrow();
    let (root, open, leave) = if pill { (A_PILL, A_PILL_OPEN, A_PILL_LEAVE) } else { (A_BAR, A_BAR_OPEN, A_BAR_LEAVE) };
    let Some(b) = rects.get(&root).copied() else { return vec![] };
    let mut kids = vec![];
    let mut add = |id: u64, role: Role, author: &str, label: String, click: bool, toggled: Option<bool>, nodes: &mut Vec<(NodeId, Node)>| {
        // a part of the pill that gave way isn't drawn, so it has no rect: not on screen, not in the tree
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
    g.set_bounds(arect(b));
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

    /// the sizer's ids in the tests' window: faces, clock, Leave
    const SIZES: [u64; 3] = [9001, 9002, 9003];

    /// The pill alone at `look`, and its unseen sizer, its rects in `rects`.
    struct Host {
        board: SharedBoard,
        rects: Rects,
        look: PillLook,
    }

    impl gpui::Render for Host {
        fn render(&mut self, _: &mut Window, cx: &mut gpui::Context<Self>) -> impl IntoElement {
            let p = next_theme::palette(cx).clone();
            let bar = Bar::of(&self.board).expect("in the call");
            let on: Rc<dyn Fn(BarAct, &mut Window, &mut App)> = Rc::new(|_, _, _| {});
            let now = next_board::unix_now();
            div()
                .relative()
                .flex()
                .items_center()
                .w(pt(400.))
                .child(pill(&bar, self.look, &p, &self.rects, now, on))
                .child(pill_sizes(&bar, &p, &self.rects, now, SIZES))
        }
    }

    fn pill_ids(b: &SharedBoard, rects: &Rects) -> Vec<String> {
        let mut out = vec![];
        nodes(&Bar::of(b).unwrap(), rects, next_board::unix_now(), true, &mut out);
        out.iter().filter_map(|(_, n)| n.author_id().map(str::to_string)).collect()
    }

    /// The pill's faces sit in a box as wide as they are together, its clock after them and Leave after that, none
    /// over another (VEL-109). Its looks give way a part at a time: the faces, then Open's chip, the clock and Leave
    /// last; each as wide as PillLook::width says from the sizer's widths, which are the drawn parts' own.
    #[gpui::test]
    fn the_pills_looks_give_way_a_part_at_a_time_as_wide_as_they_say(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| next_theme::install(cx, "night"));
        let (f, b) = board();
        f.borrow_mut().join_call(LIVE_CALL).unwrap();
        let rects = Rects::default();
        let (host, cx) = cx.add_window_view(|_, _| Host { board: b.clone(), rects: rects.clone(), look: PillLook::All });
        let draw = |look: PillLook, cx: &mut gpui::VisualTestContext| {
            rects.borrow_mut().clear();
            host.update(cx, |h, cx| {
                h.look = look;
                cx.notify();
            });
            cx.update(|window, cx| window.draw(cx).clear());
        };
        let at = |id: u64| rects.borrow().get(&id).copied().unwrap_or_else(|| panic!("{id} drawn"));
        let w = |id: u64| f32::from(at(id).size.width);
        draw(PillLook::All, cx);
        let (root, open, faces, clock, leave) = (at(A_PILL), at(A_PILL_OPEN), at(A_PILL_FACES), at(A_PILL_CLOCK), at(A_PILL_LEAVE));
        let n = Bar::of(&b).unwrap().faces().len().min(3);
        assert!(n >= 2, "faces to overlap: {n}");
        let want = next_posts::call_card::faces_width(n, PILL_FACE);
        assert!(f32::from(faces.size.width) >= want - 0.5, "{n} faces, {want} pt together: {faces:?}");
        assert!(clock.left() >= faces.right(), "the clock starts after the faces end: {clock:?} after {faces:?}");
        assert!(clock.size.width > px(0.) && clock.right() <= open.right(), "the clock inside Open: {clock:?} in {open:?}");
        assert!(leave.left() >= open.right(), "Leave after Open, not over it: {leave:?} after {open:?}");
        assert!(root.size.height < px(40.), "on one line: {root:?}");
        assert_eq!(pill_ids(&b, &rects), ["call-bar-open", "call-bar-leave", "call-bar"]);
        // the sizer measures what's drawn
        let sized = [w(SIZES[0]), w(SIZES[1]), w(SIZES[2])];
        for (got, drawn) in sized.iter().zip([faces, clock, leave]) {
            assert!((got - f32::from(drawn.size.width)).abs() < 0.5, "the sizer's {got} as drawn: {drawn:?}");
        }
        let width = |look: PillLook| look.width(1., sized[0], sized[1], sized[2]);
        let mut last = f32::MAX;
        for look in [PillLook::All, PillLook::Chip, PillLook::Clock] {
            draw(look, cx);
            assert!((w(A_PILL) - width(look)).abs() < 1., "{look:?} drawn {} wide, said {}", w(A_PILL), width(look));
            assert!(width(look) < last, "{look:?} narrower than the look before");
            last = width(look);
            assert_eq!(pill_ids(&b, &rects), ["call-bar-open", "call-bar-leave", "call-bar"], "{look:?}: Open and Leave");
            assert_eq!(rects.borrow().contains_key(&A_PILL_FACES), look == PillLook::All, "{look:?}: the faces only in All");
            let (open, clock, leave) = (at(A_PILL_OPEN), at(A_PILL_CLOCK), at(A_PILL_LEAVE));
            assert!(clock.right() <= open.right() && leave.left() >= open.right(), "{look:?}: the clock in Open, Leave after");
            assert!(open.right() <= at(A_PILL).right() && leave.right() <= at(A_PILL).right() + px(0.5), "{look:?}: in the pill");
        }
        // the bare clock is Open, with no chip round it
        assert!((w(A_PILL_OPEN) - w(A_PILL_CLOCK)).abs() < 0.5, "Clock: Open is the clock alone");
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
