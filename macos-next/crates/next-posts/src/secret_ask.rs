//! dd-files (VEL-102): an agent's ask for a secret, as the Mac app's SecretRequestCard (Secrets.swift:798). Open: a key
//! and its name in mono, why it's needed, and Add it, under it "Sealed on this device. @asker never sees the value."
//! (people store secrets; agents ask, so an agent sees "Waiting for a person to add it"). Once it's in: a sealed tick
//! and "In the vault for @asker, stored by …". Add it opens the store form (`PostEvent::AddSecret`); its node is the
//! post's first option's (an ask for a secret has no options).

use gpui::{AnyElement, FontWeight, IntoElement, MouseButton, SharedString, div, prelude::*};
use next_board::{Post, pb};
use next_theme::tokens::{MONO, Radius, Space, TypeStyle, Typed, alpha, pt};
use next_theme::{Palette, icon};
use next_ui::track;
use pb::__buffa::oneof::{ask::Kind, block::Family};

use crate::blocks::{Bx, OFF_OPTION};
use crate::ctx::PostEvent;

/// Add it's words, its node's name too
pub const ADD: &str = "Add it";

/// The post's ask for a secret, if it is one: the secret's name and who asked.
pub fn of(post: &Post) -> Option<(String, String)> {
    post.blocks.iter().find_map(|b| match &b.family {
        Some(Family::Ask(a)) => match &a.kind {
            Some(Kind::Secret(s)) => Some((s.name.clone(), a.asker.as_option().map(|m| m.name.clone()).unwrap_or_default())),
            _ => None,
        },
        _ => None,
    })
}

/// Whether you're an agent here (they ask; people store).
fn me_is_agent(bx: &Bx) -> bool {
    let ctx = bx.ctx;
    ctx.linked.members.iter().find(|m| m.handle == ctx.me || m.name == ctx.me).is_some_and(|m| ctx.member_is_agent(&m.id))
}

/// The card: `name` and `why` from the ask, `asker` the handle of who asked.
pub fn card(a: &pb::Ask, name: &str, why: &str, asker: &str, bx: &Bx, key: &SharedString) -> AnyElement {
    let (p, ctx): (&Palette, _) = (bx.p, bx.ctx);
    let open = a.state.to_i32() == 1;
    let tone = if open { p.warm } else { p.done };
    let mut col = div()
        .id(key.clone())
        .flex()
        .flex_col()
        .gap(pt(6.))
        .p(pt(10.))
        .max_w(pt(520.))
        .rounded(pt(Radius::CARD))
        .bg(alpha(tone, if open { 0.12 } else { 0.06 }))
        .border_1()
        .border_color(alpha(tone, if open { 0.35 } else { 0.2 }))
        .child(
            div()
                .flex()
                .items_center()
                .gap(pt(6.))
                .text_color(tone)
                .child(icon(if open { "key.fill" } else { "checkmark.seal.fill" }).size(TypeStyle::Callout.size()).color(tone))
                .child(div().font_family(MONO).typed(TypeStyle::Callout, p).font_weight(FontWeight::SEMIBOLD).text_color(tone).child(name.to_string())),
        );
    if !why.trim().is_empty() {
        col = col.child(div().typed(TypeStyle::Callout, p).text_color(p.dim).child(why.to_string()));
    }
    let note = |text: String| div().typed(TypeStyle::Caption, p).text_color(p.dim).child(text);
    if !open {
        // who stored it: you, or the handle core says
        let by = a.answer.as_option().and_then(|x| x.by.as_option()).map(|m| ctx.member_handle(&m.id, &m.name));
        let stored = match by {
            Some(h) if h == ctx.me => ", stored by you".to_string(),
            Some(h) if !h.is_empty() => format!(", stored by @{h}"),
            _ => String::new(),
        };
        return col.child(note(format!("In the vault for @{asker}{stored}"))).into_any_element();
    }
    if me_is_agent(bx) {
        return col.child(note("Waiting for a person to add it".into())).into_any_element();
    }
    let (c, post, secret, by) = (ctx.clone(), bx.post.to_string(), name.to_string(), asker.to_string());
    col.child(
        div().flex().child(
            div()
                .id(SharedString::from(format!("{key}-add")))
                .flex()
                .items_center()
                .gap(pt(Space::XS))
                .px(pt(Space::M))
                .py(pt(5.))
                .rounded(pt(Radius::CONTROL))
                .bg(p.text)
                .text_color(p.top)
                .cursor_pointer()
                .child(track(&ctx.rects, bx.base + OFF_OPTION))
                .child(icon("lock.fill").size(TypeStyle::Callout.size()).color(p.top))
                .child(div().typed(TypeStyle::Callout, p).font_weight(FontWeight::SEMIBOLD).text_color(p.top).child(ADD))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(move |_, _, cx| {
                    cx.stop_propagation();
                    c.emit(PostEvent::AddSecret { post: post.clone(), name: secret.clone(), by: by.clone() }, cx);
                }),
        ),
    )
    .child(note(format!("Sealed on this device. @{asker} never sees the value.")))
    .into_any_element()
}
