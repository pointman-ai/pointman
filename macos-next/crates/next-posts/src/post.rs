//! One post, as the Mac app draws it: face and name, its tasks and links, the quote it answers, its blocks, its
//! reactions and its side-thread line.


use gpui::{AnyElement, FontWeight, IntoElement, SharedString, div, prelude::*, px, rems};
use next_theme::{Palette, palette};
use next_ui::track;

use next_board::pb::__buffa::oneof::block::Family;

use crate::blocks::{self, Bx, OFF_REACT, OFF_SIDE};
use crate::ctx::{PostEvent, PostItem};
use crate::{fmt, fold, ring};
use crate::text::{MONO, with_alpha};

/// Where a post's accessibility nodes start: the range is 100_000..110_000, 20 ids a post, and the index wraps
/// (only the posts on screen are in the tree, far fewer than 490).
pub const A_ROOT: u64 = 100_000;
pub const A_POST0: u64 = 100_100;
pub const A_STATUS0: u64 = 109_000;
pub const PER_POST: u64 = 20;
/// Posts not on screen get one node each, at A_OFF0 + their index in the thread (above the 100_000..110_000 range,
/// since a thread can run past the 490 posts the wrapped ids hold).
pub const A_OFF0: u64 = 1_000_000;
pub const WRAP: usize = 490;
/// A long post's Show more / Show less: A_FOLD0 + its index mod FOLDS (fewer posts than that are ever on screen at
/// once), past the last post's ids (109_899) and before the reply box's (110_000).
pub const A_FOLD0: u64 = 109_900;
pub const FOLDS: usize = 90;
/// the status lines' pill, when two or more fold into it
pub const A_PILL: u64 = 109_990;

pub fn fold_node(index: usize) -> u64 {
    A_FOLD0 + (index % FOLDS) as u64
}

pub fn base_of(index: usize) -> u64 {
    A_POST0 + (index % WRAP) as u64 * PER_POST
}

/// The post as a row: what the thread's list draws for each post.
pub fn post_view(item: &PostItem, cx: &mut gpui::App) -> AnyElement {
    let p = palette(cx);
    let (ctx, post) = (&item.ctx, &item.post);
    let base = base_of(item.index);
    ctx.seen.borrow_mut().insert(base, item.index);
    let bx = Bx { ctx, p: &p, post: &post.id, base, index: item.index };
    let now = fmt::now();
    let at = post.created_at.as_option().map(|t| t.seconds).unwrap_or(0);
    let author = post.author.as_option();
    let name = author.map(|a| ctx.member_handle(&a.id, &a.name)).unwrap_or_else(|| "someone".into());
    let robot = author.is_some_and(|a| ctx.member_is_robot(&a.id));
    let agent = author.is_some_and(|a| ctx.member_is_agent(&a.id));
    let id = SharedString::from(post.id.clone());

    // header: name, BOT, time, edited
    let header = div()
        .flex()
        .items_baseline()
        .gap(rems(0.5))
        .child(div().font_weight(FontWeight::SEMIBOLD).text_size(rems(0.9375)).child(name.clone()))
        .when(robot, |d| d.child(tag(&p, "BOT")))
        .child(div().font_family(MONO).text_size(rems(0.72)).text_color(p.dim).child(fmt::time(at, now)))
        .when(post.edited_at.as_option().is_some(), |d| d.child(div().text_size(rems(0.7)).text_color(p.dim).child("edited")));

    let mut chips = chips(item, &p);
    // pinned: its mark over its words, and its tint down its leading edge (PostPins.swift's PinMark)
    let pinned = ctx.board.borrow().pinned(&post.id);
    if let Some(side) = pinned {
        chips.insert(0, div().text_size(rems(0.72)).text_color(p.dim).child(format!("📌 {}", pin_words(side))).into_any_element());
    }
    let mut body = div().flex().flex_col().gap(rems(0.35)).flex_1().min_w_0();
    if item.show_header {
        body = body.child(div().flex().flex_wrap().items_baseline().gap_x(rems(0.6)).gap_y(rems(0.2)).child(header).children(chips));
    } else if !chips.is_empty() {
        body = body.child(div().flex().flex_wrap().gap(rems(0.4)).children(chips));
    }
    if let Some((who, words)) = &item.quote {
        let (c2, target) = (ctx.clone(), post.reply_to.as_option().map(|r| r.id.clone()).unwrap_or_default());
        body = body.child(
            div()
                .id(SharedString::from(format!("{}-quote", post.id)))
                .flex()
                .gap(rems(0.4))
                .items_center()
                .text_size(rems(0.78))
                .text_color(p.dim)
                .cursor_pointer()
                .child("↩")
                .child(div().font_weight(FontWeight::SEMIBOLD).child(who.clone()))
                .child(div().flex_1().min_w_0().truncate().child(words.clone()))
                .on_click(move |_, _, cx| c2.emit(PostEvent::GoTo(target.clone()), cx)),
        );
    }
    // a long post's words fold after a few lines, Show more under them (fold.rs); its other blocks show as they are
    let long = fold::is_long(post);
    let folded = long && !fold::is_open(cx, &post.id);
    let mut left = folded.then_some(fold::FOLD_LINES);
    for (i, b) in post.blocks.iter().enumerate() {
        match (left.as_mut(), &b.family) {
            (Some(0), Some(Family::Text(_))) => {}
            (Some(l), Some(Family::Text(t))) => {
                let (shown, used) = fold::cut(&t.markdown, *l);
                *l -= used;
                if shown.len() == t.markdown.len() {
                    body = body.child(blocks::block_view(b, &bx, i));
                } else {
                    let mut cut = b.clone();
                    if let Some(Family::Text(t)) = &mut cut.family {
                        t.markdown = shown;
                    }
                    body = body.child(blocks::block_view(&cut, &bx, i));
                }
            }
            _ => body = body.child(blocks::block_view(b, &bx, i)),
        }
    }
    if long {
        let (c2, post_id, index) = (ctx.clone(), post.id.clone(), item.index);
        // in a row of its own, so only its words take the click
        body = body.child(div().flex().child(
            div()
                .id(SharedString::from(format!("{}-fold", post.id)))
                .relative()
                .text_size(rems(0.78))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(p.accent)
                .cursor_pointer()
                .child(track(&ctx.rects, fold_node(item.index)))
                .child(if folded { "Show more" } else { "Show less" })
                .on_click(move |_, _, cx| {
                    fold::toggle(cx, &post_id);
                    (c2.refresh)(index, cx);
                }),
        ));
    }
    if let Some(a) = &item.activity {
        if !a.reactions.is_empty() {
            body = body.child(reactions(item, &p, base));
        }
        if let Some(side) = a.side.as_option().filter(|s| s.count > 0) {
            let (c2, post_id) = (ctx.clone(), post.id.clone());
            let people: Vec<String> = side.people.iter().map(|m| format!("@{}", ctx.member_handle(&m.id, &m.name))).collect();
            body = body.child(
                div()
                    .id(SharedString::from(format!("{}-side", post.id)))
                    .relative()
                    .flex()
                    .items_center()
                    .gap(rems(0.3))
                    .py(rems(0.1))
                    .text_size(rems(0.78))
                    .cursor_pointer()
                    .child(track(&ctx.rects, base + OFF_SIDE))
                    .child(div().font_weight(FontWeight::SEMIBOLD).text_color(p.accent).child(if side.count == 1 { "1 reply".to_string() } else { format!("{} replies", side.count) }))
                    .when(side.unread > 0, |d| d.child(div().font_weight(FontWeight::SEMIBOLD).child(format!("· {} new", side.unread))))
                    .when(!people.is_empty(), |d| d.child(div().text_color(p.dim).child(format!("from {}", people.join(", ")))))
                    .child(div().text_color(p.dim).child("›"))
                    .on_click(move |_, _, cx| c2.emit(PostEvent::OpenSide(post_id.clone()), cx)),
            );
        }
    }

    let gutter = if item.show_header {
        // the face is 2.0 rem and the column 2.2: the margin takes the rest, so the gutter is one node, not two
        let ringed = ring::is_ringed(ctx, &post.id, "author");
        avatar(&name, agent, &p).flex_none().mr(rems(0.2)).when(ringed, |d| d.child(ring::mark(ctx, &p, true))).into_any_element()
    } else {
        div()
            .flex_none()
            .w(rems(2.2))
            .pt(rems(0.2))
            .text_size(rems(0.62))
            .font_family(MONO)
            .text_color(with_alpha(p.dim, 0.0))
            .child(fmt::time(at, now))
            .into_any_element()
    };
    div()
        .id(id)
        .group(SharedString::from(format!("g-{}", post.id)))
        .relative()
        .w_full()
        .flex()
        .justify_center()
        .px(rems(1.0))
        .py(rems(if item.show_header { 0.55 } else { 0.1 }))
        .child(track(&ctx.rects, base))
        .when(pinned.is_some(), |d| d.child(div().absolute().left_0().top_0().bottom_0().w(rems(0.2)).bg(p.warm)))
        .child(div().w_full().max_w(rems(41.0)).flex().gap(rems(0.75)).child(gutter).child(body))
        .into_any_element()
}

/// A pinned post's mark, and what its node says (Swift's PinMark): "Pinned", or "Pinned with its side thread".
pub fn pin_words(side: bool) -> &'static str {
    if side { "Pinned with its side thread" } else { "Pinned" }
}

fn tag(p: &Palette, text: &str) -> impl IntoElement + use<> {
    div().px(rems(0.3)).rounded(rems(0.2)).bg(with_alpha(p.text, 0.1)).text_size(rems(0.6)).font_weight(FontWeight::BOLD).text_color(p.dim).child(text.to_string())
}

/// A face: the first letter of the name on a colour the name picks; agents carry a ✦.
pub fn avatar(name: &str, agent: bool, p: &Palette) -> gpui::Div {
    let hash = name.bytes().fold(7u32, |h, b| h.wrapping_mul(31).wrapping_add(b as u32));
    let color = blocks::series_color(p, hash as usize);
    div()
        .relative()
        .size(rems(2.0))
        .rounded_full()
        .bg(with_alpha(color, 0.25))
        .flex()
        .items_center()
        .justify_center()
        .text_color(color)
        .font_weight(FontWeight::BOLD)
        .child(name.chars().next().map(|c| c.to_uppercase().to_string()).unwrap_or_default())
        .when(agent, |d| {
            d.child(div().absolute().bottom(px(-3.)).right(px(-3.)).text_size(rems(0.62)).text_color(p.accent).child("✦"))
        })
}

/// A post's tasks and the pages it links, as pills (the first three tasks, then "+N").
fn chips(item: &PostItem, p: &Palette) -> Vec<AnyElement> {
    let (ctx, post) = (&item.ctx, &item.post);
    let mut out = vec![];
    for t in post.tasks.iter().take(3) {
        let (c2, target) = (ctx.clone(), format!("pm:task:{}", t.id));
        let title = ctx.task(&t.id).map(|x| x.title.clone());
        let ringed = ring::is_ringed(ctx, &post.id, &format!("task {}", t.id));
        out.push(
            div()
                .id(SharedString::from(format!("{}-chip-{}", post.id, t.id)))
                .relative()
                .px(rems(0.45))
                .py(rems(0.02))
                .rounded_full()
                .bg(with_alpha(p.accent, 0.14))
                .text_color(p.accent)
                .text_size(rems(0.72))
                .font_weight(FontWeight::SEMIBOLD)
                .cursor_pointer()
                .child(t.name.clone())
                .when_some(title, |d, _| d)
                .when(ringed, |d| d.child(ring::mark(ctx, p, true)))
                .on_click(move |_, _, cx| c2.emit(PostEvent::Open(target.clone()), cx))
                .into_any_element(),
        );
    }
    if post.tasks.len() > 3 {
        // a task behind "+N" rings "+N"
        let ringed = post.tasks.iter().skip(3).any(|t| ring::is_ringed(ctx, &post.id, &format!("task {}", t.id)));
        out.push(
            div()
                .relative()
                .text_size(rems(0.72))
                .text_color(p.dim)
                .child(format!("+{}", post.tasks.len() - 3))
                .when(ringed, |d| d.child(ring::mark(ctx, p, true)))
                .into_any_element(),
        );
    }
    for (i, l) in post.links.iter().enumerate() {
        let (c2, url) = (ctx.clone(), l.clone());
        let host = l.split("//").nth(1).and_then(|r| r.split('/').next()).unwrap_or(l).to_string();
        let ringed = ring::is_ringed(ctx, &post.id, &format!("link {l}"));
        out.push(
            div()
                .id(SharedString::from(format!("{}-link-{i}", post.id)))
                .relative()
                .px(rems(0.45))
                .py(rems(0.02))
                .rounded_full()
                .bg(with_alpha(p.text, 0.08))
                .text_size(rems(0.72))
                .cursor_pointer()
                .child(format!("↗ {host}"))
                .when(ringed, |d| d.child(ring::mark(ctx, p, true)))
                .on_click(move |_, _, cx| c2.emit(PostEvent::Open(url.clone()), cx))
                .into_any_element(),
        );
    }
    out
}

fn reactions(item: &PostItem, p: &Palette, base: u64) -> AnyElement {
    let ctx = &item.ctx;
    let a = item.activity.as_ref().expect("reactions come from the activity");
    let mut row = div().flex().flex_wrap().gap(rems(0.4));
    for (i, r) in a.reactions.iter().enumerate() {
        let mine = r.by.iter().any(|m| m.name == ctx.me);
        let (c2, post, emoji) = (ctx.clone(), item.post.id.clone(), r.emoji.clone());
        let node = base + OFF_REACT + (i.min(5)) as u64;
        row = row.child(
            div()
                .id(SharedString::from(format!("{}-r{i}", item.post.id)))
                .relative()
                .flex()
                .items_center()
                .gap(rems(0.3))
                .px(rems(0.5))
                .py(rems(0.08))
                .rounded_full()
                .border_1()
                .border_color(if mine { with_alpha(p.accent, 0.6) } else { with_alpha(p.text, 0.0) })
                .bg(if mine { with_alpha(p.accent, 0.18) } else { with_alpha(p.text, 0.08) })
                .cursor_pointer()
                .text_size(rems(0.8))
                .child(track(&ctx.rects, node))
                .child(r.emoji.clone())
                .child(div().font_weight(FontWeight::SEMIBOLD).text_size(rems(0.72)).child(r.by.len().to_string()))
                .on_click(move |_, _, cx| c2.emit(PostEvent::React { post: post.clone(), emoji: emoji.clone() }, cx)),
        );
    }
    row.into_any_element()
}

