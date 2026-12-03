//! dd-calls (VEL-109): a call in the thread, as CallStart.swift's CallButton and CallCard.swift's CallCard draw it.
//!
//! - the thread title bar's Call button (ThreadView.swift:546's titleBar): "Call" (then who to bring in), "Join" in
//!   green while the thread has a live call you're not in, and while you're in the thread's call how long it's gone on
//!   ("In the Call · 6:12"), or "Starting…"; not in an archived thread unless it has a call. A click asks the app
//!   (`PostEvent::CallButton`, where to put the picker); the app does what CallButton.tap does. Its tooltip says the key.
//!
//! - a post with `call` set (MessageViews.swift:329, CallCard.swift's CallCard): the call's own card (the call's `post`)
//!   under its words and over its other blocks (its transcript): live, LIVE, "Call", its clock and its machine, the
//!   faces (those asked in dimmed, a busy agent's with a clock), who's in it or "Loupe is waiting for someone to join,
//!   up to 10 min", what's shared ("Sharing: James's screen"), and Join (green) or, in your call, Open; starting,
//!   "Starting…"; ended, "Call ended · 14 min · ended by James Briggs" and who was in. Any other post with `call` was
//!   shown in the call: "Shown in the call" over its blocks, opening the call. A card's call from before this run is
//!   asked of core once (`Board::load_call`) and drawn when it comes.
//!
//! What it draws comes from the board's calls (`Board::calls`, next-board's calls.rs). Swift's accessibility ids:
//! thread-call, call-card-live, call-card-ended, call-card-join, call-card-open, call-card-waiting, call-card-sharing,
//! call-shown.

use std::rc::Rc;

use gpui::{AnyElement, FontWeight, Pixels, Point, SharedString, div, prelude::*};
use next_board::calls::{self, Button, Call, CallStore, Phase};
use next_board::{Post, pb};
use next_theme::tokens::{Fill, Radius, Space, TypeStyle, Typed, alpha, pt};
use next_theme::{Palette, icon};
use next_ui::accesskit::{Action as A11yAction, Node, NodeId, Role};
use next_ui::{arect, track};

use crate::ctx::{PostCtx, PostEvent};

/// The Call button's node, in the posts' band past the pin's edge (post.rs's A_PIN_EDGE, 109_993) and the status
/// pill's counts (109_994)
pub const A_CALL_BUTTON: u64 = 109_995;

/// What the thread's calls are now: None on a board without calls (its button still says Call, and the picker says
/// why it can't start, as Swift's)
fn store(ctx: &PostCtx) -> Option<CallStore> {
    ctx.board.borrow().calls()
}

/// The button for the thread, with its words and tooltip: None in an archived thread with no call here
/// (ThreadView.swift:550).
pub fn button_state(ctx: &PostCtx, archived: bool, now: i64) -> Option<(Button, String)> {
    let s = store(ctx);
    let b = s.as_ref().map(|s| s.button(&ctx.thread)).unwrap_or(Button::Start);
    if archived && b == Button::Start {
        return None;
    }
    let title = match &s {
        Some(s) => b.title(s, now),
        None => b.title(&CallStore::default(), now),
    };
    Some((b, title))
}

/// Whether the button's words move each second: you're in the thread's call and it's live.
pub fn ticking(ctx: &PostCtx) -> bool {
    let Some(s) = store(ctx) else { return false };
    match s.button(&ctx.thread) {
        Button::Open(id) => s.call(&id).is_some_and(|c| calls::phase(c) == Phase::Live),
        _ => false,
    }
}

/// The thread title bar's Call button (CallButton): bordered and small, green while it joins or opens a call.
pub fn button(ctx: &Rc<PostCtx>, archived: bool, p: &Palette, now: i64) -> Option<AnyElement> {
    let (b, title) = button_state(ctx, archived, now)?;
    let green = b != Button::Start;
    // Swift's: a live call's Join with the filled phone
    let symbol = if matches!(b, Button::Join(_)) { "phone.fill" } else { "phone" };
    let color = if green { p.done } else { p.text };
    let c2 = ctx.clone();
    Some(
        div()
            .id("thread-call")
            .debug_selector(|| "thread-call".to_string())
            .relative()
            .flex_none()
            .flex()
            .items_center()
            .gap(pt(Space::XS))
            .px(pt(Space::S))
            .py(pt(3.))
            .rounded(pt(Radius::CONTROL))
            .border_1()
            .border_color(if green { alpha(p.done, Fill::EDGE) } else { p.edge })
            .bg(if green { alpha(p.done, Fill::CHIP) } else { alpha(p.text, Fill::HOVER) })
            .hover(|d| d.opacity(0.85))
            .cursor_pointer()
            .typed(TypeStyle::Callout, p)
            .text_color(color)
            .child(track(&ctx.rects, A_CALL_BUTTON))
            .child(icon(symbol).size(TypeStyle::Callout.size()).color(color))
            .child(div().whitespace_nowrap().child(SharedString::from(title)))
            .tooltip(next_ui::tip(b.help()))
            .on_click(move |e, _, cx| {
                cx.stop_propagation();
                let at = under_button(&c2).unwrap_or(e.position());
                c2.emit(PostEvent::CallButton { at }, cx)
            })
            .into_any_element(),
    )
}

/// Where the picker goes: under the button's trailing corner (window points), as it was last drawn.
pub fn under_button(ctx: &PostCtx) -> Option<Point<Pixels>> {
    ctx.rects.borrow().get(&A_CALL_BUTTON).map(|b| b.bottom_right())
}

/// The button's node, as Swift's `thread-call`: its words, its tooltip for a description, pressed as a click.
pub fn button_node(ctx: &PostCtx, archived: bool, now: i64) -> Option<(NodeId, Node)> {
    let b = *ctx.rects.borrow().get(&A_CALL_BUTTON)?;
    let (state, title) = button_state(ctx, archived, now)?;
    let mut n = Node::new(Role::Button);
    n.set_label(title);
    n.set_description(state.help());
    n.set_author_id("thread-call");
    n.add_action(A11yAction::Click);
    n.set_bounds(arect(b));
    Some((NodeId(A_CALL_BUTTON), n))
}

/// The Call button's and cards' redraws: once a second while a clock on them moves; and each card's look as last
/// drawn, so a card that changes (it went live, it ended) is measured again.
#[derive(Default)]
pub struct Watch {
    pub tick: Option<gpui::Task<()>>,
    pub shapes: std::collections::HashMap<String, String>,
}

// ---- a post's call card

/// A card's nodes: 60_000_000 up, 8 a post (its place among the drawn posts, as the posts' own wrap), past the
/// secrets' chips (50_000_000 + 290 × 256) and under the tables' (100_000_000).
pub const A_CARD0: u64 = 60_000_000;
pub const PER_CARD: u64 = 8;
pub const CARD_RANGE: u64 = crate::post::WRAP as u64 * PER_CARD;
/// the card's parts: the card, Join or Open, the waiting line, the sharing line, "Shown in the call", and (only to
/// lay out by) the faces and the words beside them
pub const PART_BUTTON: u64 = 1;
pub const PART_WAITING: u64 = 2;
pub const PART_SHARING: u64 = 3;
pub const PART_SHOWN: u64 = 4;
pub const PART_FACES: u64 = 5;
pub const PART_WORDS: u64 = 6;

/// The first node of the card on the post drawn at `index`.
pub fn card_node(index: usize) -> u64 {
    A_CARD0 + (index % crate::post::WRAP) as u64 * PER_CARD
}

/// What a card shows of its call, as Swift's CallLook has it (CallStoreLooks.look): read once a draw.
pub struct CardLook {
    pub call: Call,
    pub phase: Phase,
    /// this device's call
    pub mine: bool,
    /// you (`mem_N`)
    me: String,
    members: Vec<pb::Member>,
    /// the pictures of those it names, by handle (calls::pictures)
    pictures: std::collections::HashMap<String, std::path::PathBuf>,
    /// who's talking now (handles), from this device's call pane: only for your own call
    speaking: Vec<String>,
}

/// One face on a card: its handle and name, an agent's square, asked in and not in yet (dimmed), busy (a clock),
/// talking (a ring), its hand up or mic off.
pub struct CardFace {
    pub handle: String,
    pub name: String,
    pub agent: bool,
    pub waiting: bool,
    pub busy: bool,
    pub speaking: bool,
    pub hand: bool,
    pub muted: bool,
    /// their picture on this Mac; None: their initials
    pub picture: Option<std::path::PathBuf>,
}

impl CardLook {
    /// The call a post is about, as this board knows it: None while it's still coming (asked of core once), or on a
    /// board without calls.
    pub fn of(ctx: &PostCtx, call: &str) -> Option<CardLook> {
        let s = store(ctx)?;
        let b = ctx.board.borrow();
        let Some(c) = s.call(call).cloned() else {
            b.load_call(call);
            return None;
        };
        let mine = s.mine().is_some_and(|m| m.id == c.id);
        let speaking = if mine { b.call_feed(&c.id).map(|f| f.now().room.speaking().into_iter().map(str::to_string).collect::<Vec<String>>()).unwrap_or_default() } else { vec![] };
        let members = b.members();
        let pictures = calls::pictures(&*b, &c, &members, "");
        Some(CardLook { phase: calls::phase(&c), mine, me: s.me().to_string(), members, pictures, speaking, call: c })
    }

    pub fn live(&self) -> bool {
        self.phase != Phase::Ended
    }

    /// a member's handle: the board's, else the ref's own (a MemberRef's name is its handle)
    pub fn handle(&self, r: &pb::MemberRef) -> String {
        self.members.iter().find(|m| m.id == r.id).map(|m| m.handle.clone()).unwrap_or_else(|| r.name.clone())
    }

    /// "You" for you, else their name as the board has it, else "@handle" (CallWords.name)
    pub fn name(&self, r: &pb::MemberRef) -> String {
        if !self.me.is_empty() && r.id == self.me {
            return "You".into();
        }
        let handle = self.handle(r);
        self.members.iter().find(|m| (m.id == r.id || m.handle == handle) && !m.name.is_empty()).map(|m| m.name.clone()).unwrap_or_else(|| format!("@{handle}"))
    }

    fn is_agent(&self, r: &pb::MemberRef) -> bool {
        self.members.iter().any(|m| m.id == r.id && m.kind == pb::member::Kind::KIND_AGENT)
    }

    fn started_by_agent(&self) -> bool {
        self.call.started_by.as_option().is_some_and(|r| self.is_agent(r))
    }

    /// An agent's call with no person in it yet: it waits for one (VOICE-25), then ends.
    pub fn waiting(&self) -> bool {
        self.live() && self.started_by_agent() && !self.call.members.iter().any(|m| !m.agent)
    }

    /// "Loupe is waiting for someone to join, up to 10 min" (CallWords.waiting)
    pub fn waiting_words(&self) -> String {
        let who = self.call.started_by.as_option().map(|r| self.name(r)).unwrap_or_else(|| "The agent".into());
        format!("{who} is waiting for someone to join, up to 10 min")
    }

    /// who's talking, else how many are in (CallWords.speaking): "Loupe is speaking", "2 in the call"
    pub fn speaking_words(&self) -> String {
        let talking: Vec<String> = self
            .call
            .members
            .iter()
            .filter_map(|m| m.member.as_option())
            .filter(|r| self.speaking.contains(&self.handle(r)))
            .map(|r| self.name(r))
            .collect();
        match talking.as_slice() {
            [one] => format!("{one} {} speaking", if one == "You" { "are" } else { "is" }),
            [] => format!("{} in the call", self.call.members.len()),
            many => format!("{} are speaking", calls::names(many)),
        }
    }

    /// The faces: who's in it, then those asked in and not in yet (dimmed; a busy one with a clock). Ended: who was
    /// ever in it.
    pub fn faces(&self) -> Vec<CardFace> {
        let face = |r: &pb::MemberRef, agent: bool| {
            let handle = self.handle(r);
            let picture = self.pictures.get(&handle).cloned();
            CardFace { handle, name: self.name(r), agent, waiting: false, busy: false, speaking: false, hand: false, muted: false, picture }
        };
        if !self.live() {
            return self.call.joined.iter().map(|r| face(r, self.is_agent(r))).collect();
        }
        let mut out: Vec<CardFace> = vec![];
        for m in &self.call.members {
            let Some(r) = m.member.as_option() else { continue };
            let mut f = face(r, m.agent);
            f.speaking = self.speaking.contains(&f.handle);
            f.hand = m.hand;
            f.muted = m.muted;
            out.push(f);
        }
        let busy: Vec<&str> = calls::busy(&self.call).into_iter().map(calls::wait_agent).collect();
        let mut asked: Vec<&pb::MemberRef> = self.call.agents.iter().collect();
        if self.started_by_agent()
            && let Some(by) = self.call.started_by.as_option()
            && !asked.iter().any(|a| a.id == by.id)
        {
            asked.insert(0, by);
        }
        for r in asked {
            if calls::member(&self.call, &r.id).is_some() {
                continue;
            }
            let mut f = face(r, true);
            f.waiting = true;
            f.busy = busy.contains(&r.id.as_str());
            out.push(f);
        }
        out
    }

    /// "James and Loupe were in", "Loupe was in" (an ended card)
    pub fn were_in(&self) -> String {
        let names: Vec<String> = self.call.joined.iter().map(|r| self.name(r)).collect();
        let one = names.len() == 1 && names[0] != "You";
        format!("{} {} in", calls::names(&names), if one { "was" } else { "were" })
    }

    /// "· 14 min · ended by James Briggs"
    pub fn ended_line(&self) -> String {
        let length = calls::length(&self.call, 0).map(calls::spoken).unwrap_or_default();
        let why = calls::ended_words(&self.call, &self.me, &|r| self.name(r), &|r| self.is_agent(r));
        if length.is_empty() { format!("· {why}") } else { format!("· {length} · {why}") }
    }

    /// What's shared in it now, said without a picture (CallWords.sharing): "Sharing: James's screen", "Sharing:
    /// your camera and Loupe's video". None with nothing shared, or once it has ended.
    pub fn sharing(&self) -> Option<String> {
        if self.phase != Phase::Live {
            return None;
        }
        let each: Vec<String> = self
            .call
            .shares
            .iter()
            .filter(|s| s.live_at.as_option().is_some() && s.ended_at.as_option().is_none())
            .map(|s| {
                let what = match s.kind.as_known() {
                    Some(pb::call_share::Kind::KIND_CAMERA) => "camera",
                    Some(pb::call_share::Kind::KIND_SCREEN) => "screen",
                    _ => "video",
                };
                match s.member.as_option() {
                    Some(r) if r.id == self.me => format!("your {what}"),
                    Some(r) => format!("{}'s {what}", self.name(r)),
                    None => what.to_string(),
                }
            })
            .collect();
        (!each.is_empty()).then(|| format!("Sharing: {}", calls::names(&each)))
    }

    /// What the card looks like now, but its clock: a card whose shape changes is measured again.
    pub fn shape(&self) -> String {
        format!("{:?}|{}|{}|{}|{}|{:?}|{}", self.phase, self.mine, self.faces().len(), self.waiting(), self.speaking_words(), self.sharing(), self.call.joined.len())
    }

    /// What the tree says of the card: "Call, live, 6:12, 2 in the call", "Call ended, 14 min, ended by you".
    pub fn spoken(&self, now: i64) -> String {
        match self.phase {
            Phase::Live => format!("Call, live, {}, {}", calls::length(&self.call, now).map(calls::clock).unwrap_or_default(), self.speaking_words()),
            Phase::Starting => "Call, starting".into(),
            Phase::Ended => format!("Call ended, {}", self.ended_line().trim_start_matches("· ").replace(" · ", ", ")),
        }
    }
}

/// The card's look for a post with `call` set: None while its call is coming, or for a post with none.
pub fn card_look(ctx: &PostCtx, post: &Post) -> Option<(CardLook, bool)> {
    let call = post.call.as_option()?.id.clone();
    let look = CardLook::of(ctx, &call)?;
    let own = look.call.post.as_option().is_some_and(|r| r.id == post.id);
    Some((look, own))
}

/// a face's room round it on a call's row (CallFaceDot's `.padding(3)`): its speaking ring and its corner badge
const DOT_PAD: f32 = 3.;

/// How wide `n` faces `size` points across are on a call's row: each in its room, the next `size × 0.22` over it.
pub fn faces_width(n: usize, size: f32) -> f32 {
    if n == 0 {
        return 0.;
    }
    let dot = size + 2. * DOT_PAD;
    dot + (dot - size * 0.22) * (n - 1) as f32
}

/// A call's faces in a row, overlapping a little (CallFaceRow, `HStack(spacing: -size × 0.22)`): at most `most`, then
/// "+3". The faces sit in a box as wide as they are together, each placed in it, so what comes after starts where the
/// last one ends (a flex row pulled together with negative margins laid out 0 wide, and the words beside it were drawn
/// over the faces). The card and the call bar draw theirs with it; a caller can track the row (it's `relative`).
pub fn face_row(faces: &[CardFace], size: f32, most: usize, p: &Palette) -> gpui::Div {
    let shown = &faces[..faces.len().min(most)];
    let dot = size + 2. * DOT_PAD;
    let step = dot - size * 0.22;
    let row = div().relative().flex().flex_none().items_center().child(div().relative().flex_none().w(pt(faces_width(shown.len(), size))).h(pt(dot)).children(shown.iter().enumerate().map(|(i, f)| {
        let badge = if f.hand {
            Some(("hand.raised.fill", p.warm))
        } else if f.muted {
            Some(("mic.slash.fill", p.dim))
        } else if f.busy {
            Some(("clock.fill", p.dim))
        } else {
            None
        };
        div()
            .absolute()
            .top_0()
            .left(pt(step * i as f32))
            .size(pt(dot))
            .p(pt(DOT_PAD))
            .when(f.waiting, |d| d.opacity(0.45))
            .child(crate::post::face_with(&f.handle, &f.name, f.agent, f.picture.clone(), size, p))
            .when(f.speaking, |d| d.child(div().absolute().inset_0().rounded_full().border_2().border_color(p.done)))
            .when_some(badge, |d, (symbol, tint)| {
                d.child(div().absolute().right_0().bottom_0().p(pt(2.)).rounded_full().bg(p.surface).child(icon(symbol).size(size * 0.32).weight(FontWeight::BOLD).color(tint)))
            })
    })));
    row.when(faces.len() > most, |d| d.child(div().pl(pt(size * 0.3)).typed(TypeStyle::Caption, p).font_weight(FontWeight::SEMIBOLD).text_color(p.dim).child(format!("+{}", faces.len() - most))))
}

/// A post's call card, or its "Shown in the call" line: None for a post without `call`, or while its call is coming.
pub fn card(post: &Post, ctx: &Rc<PostCtx>, p: &Palette, index: usize, now: i64) -> Option<AnyElement> {
    let (look, own) = card_look(ctx, post)?;
    let at = card_node(index);
    let call = look.call.id.clone();
    if !own {
        // shown in the call: says so over its blocks, and opens the call (RefLink(Ref.call): its panel where you're
        // in it, else its card)
        let c2 = ctx.clone();
        return Some(
            div()
                .id(SharedString::from(format!("{}-call-shown", post.id)))
                .relative()
                .flex()
                .items_center()
                .gap(pt(Space::XS))
                .typed(TypeStyle::Caption, p)
                .text_color(p.dim)
                .cursor_pointer()
                .child(track(&ctx.rects, at + PART_SHOWN))
                .child(icon("phone").size(TypeStyle::Caption.size()).color(p.dim))
                .child("Shown in the call")
                .tooltip(next_ui::tip("Open the call"))
                .on_click(move |_, _, cx| c2.emit(PostEvent::OpenCall { call: call.clone() }, cx))
                .into_any_element(),
        );
    }
    let live = look.live();
    let tint = if live { p.done } else { p.dim };
    let head = match look.phase {
        Phase::Live => div()
            .flex()
            .items_center()
            .gap(pt(Space::S))
            .child(div().px(pt(5.)).py(pt(2.)).rounded(pt(Radius::CHIP)).bg(p.done).text_color(p.ink).typed(TypeStyle::Caption2, p).font_weight(FontWeight::EXTRA_BOLD).child("LIVE"))
            .child(div().typed(TypeStyle::Subheadline, p).font_weight(FontWeight::SEMIBOLD).child("Call"))
            .child(div().typed(TypeStyle::Subheadline, p).text_color(p.dim).child(calls::length(&look.call, now).map(calls::clock).unwrap_or_default())),
        Phase::Starting => div()
            .flex()
            .items_center()
            .gap(pt(Space::S))
            .child(icon("phone").size(TypeStyle::Subheadline.size()).color(p.dim))
            .child(div().typed(TypeStyle::Subheadline, p).font_weight(FontWeight::SEMIBOLD).child("Starting…")),
        Phase::Ended => div()
            .flex()
            .items_center()
            .gap(pt(Space::S))
            .child(icon("phone").size(TypeStyle::Subheadline.size()).color(p.dim))
            .child(div().typed(TypeStyle::Subheadline, p).font_weight(FontWeight::SEMIBOLD).child("Call ended"))
            .child(div().min_w_0().truncate().typed(TypeStyle::Subheadline, p).text_color(p.dim).child(look.ended_line())),
    };
    // its machine, while it's on (MB-660)
    let machine = calls::machine_of(&look.call).to_string();
    let head = head.when(live && !machine.is_empty(), |d| {
        d.child(div().typed(TypeStyle::Caption, p).text_color(p.dim).child("on"))
            .child(div().px(pt(6.)).py(pt(1.)).rounded(pt(Radius::CHIP)).bg(alpha(p.text, Fill::HOVER_TARGET)).typed(TypeStyle::Caption, p).child(machine))
    });
    let faces = look.faces();
    let people = if live {
        let line = if look.waiting() { Some((look.waiting_words(), true)) } else if look.call.members.is_empty() { None } else { Some((look.speaking_words(), false)) };
        div().flex().items_center().gap(pt(Space::S)).child(face_row(&faces, 26., 6, p).child(track(&ctx.rects, at + PART_FACES))).when_some(line, |d, (words, waiting)| {
            d.child(
                div()
                    .relative()
                    .min_w_0()
                    .line_clamp(2)
                    .typed(TypeStyle::Caption, p)
                    .text_color(p.dim)
                    .child(track(&ctx.rects, at + PART_WORDS))
                    .when(waiting, |d| d.child(track(&ctx.rects, at + PART_WAITING)))
                    .child(words),
            )
        })
    } else {
        div().flex().items_center().gap(pt(Space::S)).when(!faces.is_empty(), |d| {
            d.child(face_row(&faces, 22., 6, p).child(track(&ctx.rects, at + PART_FACES)))
                .child(div().relative().min_w_0().line_clamp(2).typed(TypeStyle::Caption, p).text_color(p.dim).child(track(&ctx.rects, at + PART_WORDS)).child(look.were_in()))
        })
    };
    let sharing = look.sharing().map(|words| {
        div()
            .relative()
            .flex()
            .items_center()
            .gap(pt(Space::XS))
            .typed(TypeStyle::Caption, p)
            .text_color(p.dim)
            .child(track(&ctx.rects, at + PART_SHARING))
            .child(icon("rectangle.inset.filled.on.rectangle").size(TypeStyle::Caption.size()).color(p.dim))
            .child(div().line_clamp(2).child(words))
    });
    let button = if look.mine {
        let c2 = ctx.clone();
        let call = call.clone();
        Some(
            div()
                .id(SharedString::from(format!("{}-call-open", post.id)))
                .debug_selector(|| "call-card-open".to_string())
                .relative()
                .flex()
                .flex_none()
                .items_center()
                .gap(pt(Space::XS))
                .px(pt(Space::S))
                .py(pt(3.))
                .rounded(pt(Radius::CONTROL))
                .border_1()
                .border_color(p.edge)
                .bg(alpha(p.text, Fill::HOVER))
                .cursor_pointer()
                .typed(TypeStyle::Callout, p)
                .child(track(&ctx.rects, at + PART_BUTTON))
                .child(icon("arrow.up.left.and.arrow.down.right").size(TypeStyle::Callout.size()).color(p.text))
                .child("Open")
                .tooltip(next_ui::tip("Open the call (⌥⌘3)"))
                .on_click(move |_, _, cx| {
                    cx.stop_propagation();
                    c2.emit(PostEvent::OpenCall { call: call.clone() }, cx)
                }),
        )
    } else if look.phase == Phase::Live {
        let c2 = ctx.clone();
        let call = call.clone();
        Some(
            div()
                .id(SharedString::from(format!("{}-call-join", post.id)))
                .debug_selector(|| "call-card-join".to_string())
                .relative()
                .flex()
                .flex_none()
                .items_center()
                .gap(pt(Space::XS))
                .px(pt(Space::S))
                .py(pt(3.))
                .rounded(pt(Radius::CONTROL))
                .bg(p.done)
                .text_color(p.ink)
                .cursor_pointer()
                .typed(TypeStyle::Callout, p)
                .font_weight(FontWeight::SEMIBOLD)
                .child(track(&ctx.rects, at + PART_BUTTON))
                .child(icon("phone.fill").size(TypeStyle::Callout.size()).color(p.ink))
                .child("Join")
                .tooltip(next_ui::tip("Join the call (⇧⌘H)"))
                .on_click(move |_, _, cx| {
                    cx.stop_propagation();
                    c2.emit(PostEvent::JoinCall { call: call.clone() }, cx)
                }),
        )
    } else {
        None
    };
    Some(
        div()
            .relative()
            .flex()
            .flex_col()
            .gap(pt(Space::S))
            .p(pt(Space::M))
            .max_w(pt(420.))
            .rounded(pt(Radius::CARD))
            .bg(alpha(tint, Fill::CARD))
            .border_1()
            .border_color(alpha(tint, Fill::EDGE))
            .child(track(&ctx.rects, at))
            .child(head)
            .child(people)
            .children(sharing)
            .children(button.map(|b| div().flex().child(b)))
            .into_any_element(),
    )
}

/// The card's nodes on the post drawn at `index`, as it was drawn: a Group "call-card-live" (or -ended) saying the
/// call, its Join or Open, its waiting and sharing lines; or the "Shown in the call" link. The ids added, for the post's
/// children.
pub fn card_nodes(ctx: &PostCtx, post: &Post, index: usize, now: i64, rects: &std::collections::HashMap<u64, gpui::Bounds<Pixels>>, nodes: &mut Vec<(NodeId, Node)>) -> Vec<NodeId> {
    let at = card_node(index);
    let Some((look, own)) = card_look(ctx, post) else { return vec![] };
    let mut out = vec![];
    if !own {
        if let Some(b) = rects.get(&(at + PART_SHOWN)) {
            let mut n = Node::new(Role::Link);
            n.set_label("Shown in the call");
            n.set_description("Open the call");
            n.set_author_id("call-shown");
            n.add_action(A11yAction::Click);
            n.set_bounds(arect(*b));
            nodes.push((NodeId(at + PART_SHOWN), n));
            out.push(NodeId(at + PART_SHOWN));
        }
        return out;
    }
    let Some(b) = rects.get(&at) else { return out };
    let mut kids = vec![];
    let mut part = |off: u64, role: Role, author: &str, label: String, help: Option<&str>, nodes: &mut Vec<(NodeId, Node)>| {
        let Some(b) = rects.get(&(at + off)) else { return };
        let mut n = Node::new(role);
        n.set_label(label);
        n.set_author_id(author);
        if let Some(h) = help {
            n.set_description(h);
        }
        if role == Role::Button {
            n.add_action(A11yAction::Click);
        }
        n.set_bounds(arect(*b));
        nodes.push((NodeId(at + off), n));
        kids.push(NodeId(at + off));
    };
    if look.mine {
        part(PART_BUTTON, Role::Button, "call-card-open", "Open".into(), Some("Open the call (⌥⌘3)"), nodes);
    } else if look.phase == Phase::Live {
        part(PART_BUTTON, Role::Button, "call-card-join", "Join".into(), Some("Join the call (⇧⌘H)"), nodes);
    }
    if look.waiting() {
        part(PART_WAITING, Role::Label, "call-card-waiting", look.waiting_words(), None, nodes);
    }
    if let Some(words) = look.sharing() {
        part(PART_SHARING, Role::Label, "call-card-sharing", words, None, nodes);
    }
    let mut n = Node::new(Role::Group);
    n.set_label(look.spoken(now));
    n.set_author_id(if look.live() { "call-card-live" } else { "call-card-ended" });
    n.set_bounds(arect(*b));
    n.set_children(kids);
    nodes.push((NodeId(at), n));
    out.push(NodeId(at));
    out
}

/// A press on a card's node: its post's index, and what a click on it asks. None: not a card's, or nothing there.
pub fn card_press(id: u64, slots: &dyn Fn(usize) -> Option<(usize, Post)>, ctx: &PostCtx) -> Option<PostEvent> {
    if !(A_CARD0..A_CARD0 + CARD_RANGE).contains(&id) {
        return None;
    }
    let (slot, part) = (((id - A_CARD0) / PER_CARD) as usize, (id - A_CARD0) % PER_CARD);
    let (_, post) = slots(slot)?;
    let (look, own) = card_look(ctx, &post)?;
    let call = look.call.id.clone();
    match part {
        PART_SHOWN if !own => Some(PostEvent::OpenCall { call }),
        PART_BUTTON if look.mine => Some(PostEvent::OpenCall { call }),
        PART_BUTTON if look.phase == Phase::Live => Some(PostEvent::JoinCall { call }),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ThreadView;
    use gpui::TestAppContext;
    use next_board::calls_fixture::{ENDED_CALL, ENDED_CARD, ENDED_THREAD, LIVE_CALL, LIVE_CARD, LIVE_THREAD};
    use next_board::{FixtureBoard, SharedBoard};
    use next_ui::a11y::Screen as _;
    use std::cell::RefCell;

    fn board() -> (Rc<RefCell<FixtureBoard>>, SharedBoard) {
        let f = Rc::new(RefCell::new(FixtureBoard::new()));
        let b: SharedBoard = f.clone();
        (f, b)
    }

    fn post(b: &SharedBoard, thread: &str, id: &str) -> Post {
        b.borrow().posts(thread).into_iter().find(|p| p.id == id).unwrap_or_else(|| panic!("{id} in {thread}"))
    }

    /// The fixture's live call's card, in "VEL-29 shell": LIVE, who's in it (James Briggs and Velocity) and the busy
    /// agent asked in, dimmed with a clock; Join, not Open, until you're in it. A post naming the call that isn't its
    /// card was shown in it.
    #[test]
    fn the_live_card_says_who_is_in_it_and_joins() {
        let (_, b) = board();
        let ctx = PostCtx::new(b.clone(), LIVE_THREAD);
        let card = post(&b, LIVE_THREAD, LIVE_CARD);
        let (look, own) = card_look(&ctx, &card).expect("its call is known");
        assert!(own, "the call's own card");
        assert_eq!((look.phase, look.mine), (Phase::Live, false));
        let faces = look.faces();
        assert_eq!(faces.iter().map(|f| (f.handle.as_str(), f.waiting, f.busy)).collect::<Vec<_>>(), [("james-briggs", false, false), ("velocity", false, false), ("vel29-reply", true, true)]);
        assert_eq!(look.speaking_words(), "2 in the call");
        assert!(!look.waiting(), "a person started it");
        assert_eq!(look.sharing(), None);
        assert!(look.spoken(next_board::unix_now()).starts_with("Call, live, 6:"), "{}", look.spoken(next_board::unix_now()));
        let mut shown = card.clone();
        shown.id = "post_1".into();
        assert!(!card_look(&ctx, &shown).unwrap().1, "another post about it: shown in the call");
        b.borrow_mut().join_call(LIVE_CALL).unwrap();
        assert!(card_look(&ctx, &card).unwrap().0.mine, "in it: Open");
    }

    /// The ended call's card: how long it was, why it ended and who was in it (CallWords.ended).
    #[test]
    fn the_ended_card_says_how_long_why_and_who() {
        let (f, b) = board();
        f.borrow_mut().put_post(ENDED_THREAD, serde_json::from_value(serde_json::json!({"id": ENDED_CARD, "call": {"id": ENDED_CALL}})).unwrap());
        let ctx = PostCtx::new(b.clone(), ENDED_THREAD);
        let (look, own) = card_look(&ctx, &post(&b, ENDED_THREAD, ENDED_CARD)).unwrap();
        assert!(own && !look.live());
        assert_eq!(look.ended_line(), "· 14 min · ended by James Briggs");
        assert_eq!(look.were_in(), "James Briggs and Vel23 were in");
        assert_eq!(look.spoken(0), "Call ended, 14 min, ended by James Briggs");
        assert_eq!(look.faces().len(), 2, "who was ever in it");
    }

    /// The live card's faces sit in a box as wide as they are together, and "2 in the call" starts after the last
    /// one: not over them (VEL-109).
    #[gpui::test]
    fn the_live_cards_words_start_after_its_faces(cx: &mut TestAppContext) {
        cx.update(|cx| next_theme::install(cx, "night"));
        let (_, b) = board();
        let (view, cx) = cx.add_window_view(|_, cx| ThreadView::new(b.clone(), LIVE_THREAD, cx));
        cx.update(|window, cx| window.draw(cx).clear());
        cx.update(|window, cx| window.draw(cx).clear());
        let (faces, words) = view.read_with(cx, |v, _| {
            let r = v.ctx().rects.borrow();
            let slot = r.keys().copied().find(|id| (A_CARD0..A_CARD0 + CARD_RANGE).contains(id) && (id - A_CARD0) % PER_CARD == PART_FACES).expect("the card's faces");
            (r[&slot], r.get(&(slot - PART_FACES + PART_WORDS)).copied().expect("the words beside them"))
        });
        // james-briggs, velocity, and vel29-reply asked in: three faces 26 pt across
        let want = faces_width(3, 26.);
        assert!((f32::from(faces.size.width) - want).abs() < 0.5, "three faces, {want} pt together: {faces:?}");
        assert!(words.left() >= faces.right(), "the words start after the faces end: {words:?} after {faces:?}");
        assert!(words.size.width > gpui::px(0.), "the words have room: {words:?}");
    }

    fn author_ids(view: &gpui::Entity<ThreadView>, cx: &mut gpui::VisualTestContext) -> Vec<(u64, String)> {
        view.read_with(cx, |v, cx| v.fragment(cx)).nodes.iter().filter_map(|(id, n)| n.author_id().map(|a| (id.0, a.to_string()))).collect()
    }

    /// Drawn in the thread: the title bar's Call button says Join (the call's live) and the card is in the tree as
    /// Swift's call-card-live, its Join a call-card-join that a press sends as its click; joined, it's Open.
    #[gpui::test]
    fn the_card_and_the_call_button_are_in_the_tree(cx: &mut TestAppContext) {
        cx.update(|cx| next_theme::install(cx, "night"));
        let (_, b) = board();
        let (view, cx) = cx.add_window_view(|_, cx| ThreadView::new(b.clone(), LIVE_THREAD, cx));
        let heard: Rc<RefCell<Vec<PostEvent>>> = Default::default();
        let h2 = heard.clone();
        view.update(cx, |v, _| v.on_event(move |e, _| h2.borrow_mut().push(e)));
        cx.update(|window, cx| window.draw(cx).clear());
        let ids = author_ids(&view, cx);
        for want in ["thread-call", "call-card-live", "call-card-join"] {
            assert!(ids.iter().any(|(_, a)| a == want), "{want} in {ids:?}");
        }
        let join = ids.iter().find(|(_, a)| a == "call-card-join").map(|(id, _)| *id).unwrap();
        let req = next_ui::accesskit::ActionRequest { action: A11yAction::Click, target_tree: next_ui::accesskit::TreeId::ROOT, target_node: NodeId(join), data: None };
        assert!(view.update(cx, |v, cx| v.act(&req, cx)));
        cx.run_until_parked();
        assert_eq!(heard.borrow().as_slice(), [PostEvent::JoinCall { call: LIVE_CALL.into() }]);
        b.borrow_mut().join_call(LIVE_CALL).unwrap();
        view.update(cx, |_, cx| cx.notify());
        cx.update(|window, cx| window.draw(cx).clear());
        let ids = author_ids(&view, cx);
        assert!(ids.iter().any(|(_, a)| a == "call-card-open"), "in it: Open, {ids:?}");
        let button = view.read_with(cx, |v, cx| v.fragment(cx)).nodes.into_iter().find(|(_, n)| n.author_id() == Some("thread-call")).map(|(_, n)| n.label().unwrap_or_default().to_string());
        assert!(button.as_deref().is_some_and(|l| l.starts_with("In the Call · ")), "{button:?}");
    }
}
