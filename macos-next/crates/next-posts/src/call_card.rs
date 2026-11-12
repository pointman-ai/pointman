//! dd-calls (VEL-109): a call in the thread, as CallStart.swift's CallButton and CallCard.swift's CallCard draw it.
//!
//! - the thread title bar's Call button (ThreadView.swift:546's titleBar): "Call" (then who to bring in), "Join" in
//!   green while the thread has a live call you're not in, and while you're in the thread's call how long it's gone on
//!   ("In the Call · 6:12"), or "Starting…"; not in an archived thread unless it has a call. A click asks the app
//!   (`PostEvent::CallButton`, where to put the picker); the app does what CallButton.tap does. Its tooltip says the key.
//!
//! What it draws comes from the board's calls (`Board::calls`, next-board's calls.rs).

use std::rc::Rc;

use gpui::{AnyElement, Pixels, Point, SharedString, div, prelude::*};
use next_board::calls::{self, Button, CallStore, Phase};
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

/// The Call button's and cards' redraws: once a second while a clock on them moves.
#[derive(Default)]
pub struct Watch {
    pub tick: Option<gpui::Task<()>>,
}
