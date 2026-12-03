//! An agent's ask for what only a person has (a secret, a login, a card), as a form's small card in the thread (VEL-181,
//! MB-935's A): Form, its plain title, why, who sees the values, and Continue, which opens the form in a panel beside
//! the thread (`PostEvent::Form`, the app's form_panel.rs). ↩ on its post opens it too, and h/l ring the button. Filled
//! in: who added it, and Change when that's you. People fill forms; an agent sees that it waits for one. The button's
//! node is the post's first option's (an ask for a secret has no options).

use gpui::{AnyElement, FontWeight, IntoElement, MouseButton, SharedString, div, prelude::*};
use next_board::{Post, pb};
use next_theme::tokens::{Radius, Space, TypeStyle, Typed, pt};
use next_theme::{Palette, icon};
use next_ui::track;
use pb::__buffa::oneof::{ask::Kind, block::Family};

use crate::blocks::{Bx, OFF_OPTION};
use crate::ctx::{PostCtx, PostEvent};

pub const CONTINUE: &str = "Continue";
pub const CHANGE: &str = "Change";

/// The card's button, its node's name too.
pub fn button(filled: bool) -> &'static str {
    if filled { CHANGE } else { CONTINUE }
}

/// One value a form asks for: the variable it's kept as, what the form calls it, whether it's shown as it's typed, and
/// whether it may be left empty.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FormField {
    pub name: String,
    pub label: String,
    pub plain: bool,
    pub optional: bool,
}

/// An agent's form: the post that asked, the vault item, what it's called, why, who asked (a handle), its values (none:
/// the item is one value), and whether it was filled in already (Change: a new version, answering no ask).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FormAsk {
    pub post: String,
    pub name: String,
    pub title: String,
    pub why: String,
    pub by: String,
    pub fields: Vec<FormField>,
    pub change: bool,
}

impl FormAsk {
    /// Who sees what's typed, under the card's title and the form's fields.
    pub fn privacy(&self) -> String {
        let sees = if self.fields.is_empty() { "it" } else { "the hidden ones" };
        format!("Sealed on this device. @{} never sees {sees}.", self.by)
    }

    /// Whose it is in the vault: the asker's, or a login's extension's (`browser.zoom` is browser's).
    fn held_for(&self) -> String {
        match self.name.split_once('.') {
            _ if self.fields.is_empty() => format!("@{}", self.by),
            Some((ext, _)) => ext.to_string(),
            None => "its extension".into(),
        }
    }
}

fn ask_of(post: &Post) -> Option<(&pb::Ask, &pb::ask::Secret)> {
    post.blocks.iter().find_map(|b| match &b.family {
        Some(Family::Ask(a)) => match &a.kind {
            Some(Kind::Secret(s)) => Some((&**a, &**s)),
            _ => None,
        },
        _ => None,
    })
}

/// Whether the post asks for one.
pub fn is(post: &Post) -> bool {
    ask_of(post).is_some()
}

/// The form the post's card opens now: one to fill in, or one you filled in, to change. None for an agent (they ask;
/// people fill them in), one someone else filled in, or one that closed unfilled.
pub fn of(post: &Post, ctx: &PostCtx) -> Option<FormAsk> {
    let (a, s) = ask_of(post)?;
    let form = form(a, s, &post.id, ctx);
    let may = !me_is_agent(ctx) && (!form.change || filled_by(a, ctx).is_some_and(|h| h == ctx.me));
    may.then_some(form).filter(|f| matches!(a.state.to_i32(), 1 | 2) && f.change == (a.state.to_i32() == 2))
}

fn form(a: &pb::Ask, s: &pb::ask::Secret, post: &str, ctx: &PostCtx) -> FormAsk {
    let words = |t: &Option<String>, name: &str| t.clone().filter(|t| !t.trim().is_empty()).unwrap_or_else(|| name.to_string());
    FormAsk {
        post: post.to_string(),
        name: s.name.clone(),
        title: words(&s.title, &s.name),
        why: s.why.clone(),
        by: a.asker.as_option().map(|m| ctx.member_handle(&m.id, &m.name)).unwrap_or_default(),
        fields: s
            .fields
            .iter()
            .map(|f| FormField { name: f.name.clone(), label: words(&f.title, &f.name), plain: f.plain, optional: f.optional })
            .collect(),
        change: a.state.to_i32() != 1,
    }
}

/// Who filled it in: you, or the handle core says.
fn filled_by(a: &pb::Ask, ctx: &PostCtx) -> Option<String> {
    let by = a.answer.as_option()?.by.as_option()?;
    Some(ctx.member_handle(&by.id, &by.name)).filter(|h| !h.is_empty())
}

/// Whether you're an agent here.
fn me_is_agent(ctx: &PostCtx) -> bool {
    ctx.linked().members.iter().find(|m| m.handle == ctx.me || m.name == ctx.me).is_some_and(|m| ctx.member_is_agent(&m.id))
}

/// The card.
pub fn card(a: &pb::Ask, bx: &Bx, key: &SharedString) -> AnyElement {
    let Some(Kind::Secret(s)) = &a.kind else { return div().into_any_element() };
    let (p, ctx): (&Palette, _) = (bx.p, bx.ctx);
    let form = form(a, s, bx.post, ctx);
    let (open, filled) = (a.state.to_i32() == 1, a.state.to_i32() == 2);
    let (mark, tone, label) = match (open, filled) {
        (true, _) => ("key.fill", p.warm, "Form"),
        (_, true) => ("checkmark.seal.fill", p.done, "Form \u{b7} filled in"),
        _ => ("key.fill", p.dim, "Form \u{b7} closed"),
    };
    let line = |text: String| div().typed(TypeStyle::Callout, p).text_color(p.dim).child(text);
    let col = div()
        .id(key.clone())
        .flex()
        .flex_col()
        .gap(pt(6.))
        .p(pt(Space::M))
        .max_w(pt(520.))
        .rounded(pt(Radius::CARD))
        .bg(p.surface)
        .border_1()
        .border_color(p.edge)
        .child(
            div()
                .flex()
                .items_center()
                .gap(pt(6.))
                .child(icon(mark).size(TypeStyle::Callout.size()).color(tone))
                .child(div().typed(TypeStyle::Callout, p).text_color(p.dim).child(label)),
        )
        .child(div().typed(TypeStyle::Headline, p).font_weight(FontWeight::SEMIBOLD).child(form.title.clone()))
        .when(!form.why.trim().is_empty() && !filled, |d| d.child(line(form.why.clone())));
    let agent = me_is_agent(ctx);
    // the one button: what a click, VoiceOver's press and ↩ on it ringed all ask
    let press = |id: &str| {
        let (c, f) = (ctx.clone(), form.clone());
        div()
            .id(SharedString::from(format!("{key}-{id}")))
            .relative()
            .cursor_pointer()
            .child(track(&ctx.rects, bx.base + OFF_OPTION))
            .when(crate::ring::is_ringed(ctx, bx.post, crate::ring::FORM_ID), |d| d.child(crate::ring::mark(ctx, p, false, 0.)))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(move |_, _, cx| {
                cx.stop_propagation();
                c.emit(PostEvent::Form(f.clone()), cx);
            })
    };
    if filled {
        let by = filled_by(a, ctx);
        let mine = by.as_deref() == Some(ctx.me.as_str());
        let added = match by {
            Some(_) if mine => ", added by you.".to_string(),
            Some(h) => format!(", added by @{h}."),
            None => ".".into(),
        };
        return col
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_x(pt(Space::XS))
                    .child(line(format!("In the vault for {}{added}", form.held_for())))
                    .when(mine && !agent, |d| d.child(press("change").typed(TypeStyle::Callout, p).underline().child(CHANGE))),
            )
            .into_any_element();
    }
    if !open {
        return col.into_any_element();
    }
    if agent {
        return col.child(line("Waiting for a person to fill it in".into())).into_any_element();
    }
    col.child(line(form.privacy()))
        .child(
            div().flex().justify_end().child(
                press("continue")
                    .flex()
                    .items_center()
                    .px(pt(Space::M))
                    .py(pt(5.))
                    .rounded(pt(Radius::CONTROL))
                    .bg(p.text)
                    .child(div().typed(TypeStyle::Callout, p).font_weight(FontWeight::SEMIBOLD).text_color(p.top).child(format!("{CONTINUE} \u{21a9}"))),
            ),
        )
        .into_any_element()
}
