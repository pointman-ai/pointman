//! One post, as the Mac app draws it: face and name, its tasks and links, the quote it answers, its blocks, its
//! reactions and its side-thread line.


use gpui::{AnyElement, FontWeight, IntoElement, SharedString, div, prelude::*, px};
use next_theme::tokens::{Fill, Space, TypeStyle, Typed, alpha, over, pt};
use next_theme::{Palette, icon, palette};
use next_ui::track;

use next_board::pb::__buffa::oneof::block::Family;

use crate::blocks::{self, Bx, OFF_REACT, OFF_SIDE};
use crate::ctx::{PostEvent, PostItem};
use crate::{fmt, fold, ring};
use crate::text::with_alpha;

/// Where a post's accessibility nodes start: the range is 100_000..110_000, 30 ids a post, and the index wraps
/// (only the posts on screen are in the tree, far fewer than 290).
pub const A_ROOT: u64 = 100_000;
pub const A_POST0: u64 = 100_100;
pub const A_STATUS0: u64 = 109_000;
pub const PER_POST: u64 = 30;
/// Posts not on screen get one node each, at A_OFF0 + their index in the thread (above the 100_000..110_000 range,
/// since a thread can run past the 290 posts the wrapped ids hold).
pub const A_OFF0: u64 = 1_000_000;
pub const WRAP: usize = 290;
/// A long post's Show more / Show less: A_FOLD0 + its index mod FOLDS (fewer posts than that are ever on screen at
/// once), past the last post's ids (108_799) and before the reply box's (110_000).
pub const A_FOLD0: u64 = 109_900;
pub const FOLDS: usize = 90;
/// the status lines' pill, when two or more fold into it
pub const A_PILL: u64 = 109_990;
/// The marked post's band of light across its row (you are here): where it's drawn, and no node of its own (the post
/// says it in the tree). Past the ring (109_991), before the reply box (110_000).
pub const A_MARK: u64 = 109_992;
/// A marked pinned post's gold edge, over the band so it still shows: where it's drawn
pub const A_PIN_EDGE: u64 = 109_993;
/// How long the flash on a post you land on takes to fade (the accent behind the row, from `FLASH` to nothing)
pub const FLASH_FOR: std::time::Duration = std::time::Duration::from_millis(700);
/// the flash at its strongest: the accent at 30% behind the row, over its band
pub const FLASH: f32 = 0.30;
/// What the tree says of the marked post, after what it says of a pin
pub const HERE_WORDS: &str = "You are here";

pub fn fold_node(index: usize) -> u64 {
    A_FOLD0 + (index % FOLDS) as u64
}

pub fn base_of(index: usize) -> u64 {
    A_POST0 + (index % WRAP) as u64 * PER_POST
}

/// The post as a row: what the thread's list draws for each post.
pub fn post_view(item: &PostItem, cx: &mut gpui::App) -> AnyElement {
    let plain = palette(cx);
    // on the band the accent's words (links, names) are a step nearer the text's colour, to read as well as off it
    let lit = (mark_color(item, plain) == Some(plain.accent)).then(|| Palette { accent: over(plain.accent, plain.text, 0.27), ..plain.clone() });
    let p = lit.as_ref().unwrap_or(plain);
    let (ctx, post) = (&item.ctx, &item.post);
    // MB-1153: a later spawn of a run is a row of its first post's roster
    if item.in_roster {
        return div().into_any_element();
    }
    let base = base_of(item.index);
    if !item.draft {
        ctx.seen.borrow_mut().insert(base, item.index);
    }
    // dd-files (VEL-120): what its files' cards say a while after their menus acted (tiles.rs)
    crate::tiles::take_states(ctx, &post.id, cx);
    let bx = Bx { ctx, p, post: &post.id, base, index: item.index, files: Default::default(), chart: crate::chart_post::of(post).map(|(b, _)| b.id.as_str()) };
    let at = post.created_at.as_option().map(|t| t.seconds).unwrap_or(0);
    let author = post.author.as_option();
    let handle = author.map(|a| ctx.member_handle(&a.id, &a.name)).unwrap_or_default();
    // the header says the member's name, as MessageViews.swift:251 does ("Someone" when there's no author)
    let name = author.map(|a| ctx.member_name(&a.id, &handle)).unwrap_or_else(|| "Someone".into());
    let agent = author.is_some_and(|a| ctx.member_is_agent(&a.id) || ctx.member_is_robot(&a.id)) || handle == "mac";
    let id = SharedString::from(post.id.clone());
    // MB-1153: an agent's thread opens on its spawn: "gtm spawned @gtmcontent", then where it runs and its task
    let spawn_root = (item.in_side && item.side_replies.is_some()).then(|| crate::roster::spawn_of(post)).flatten();
    let spawned = spawn_root.and_then(|s| s.agent.as_option()).map(|a| format!("@{}", ctx.member_handle(&a.id, &a.name)));

    // header: name, time, edited: the name medium in the text, the rest dim (the Extensions pane's card); no mark says
    // what kind of member wrote it (VEL-228)
    let header = div()
        .flex()
        .items_baseline()
        .gap(pt(Space::S))
        .child(div().typed(TypeStyle::Headline, p).font_weight(FontWeight::MEDIUM).child(name.clone()))
        .when_some(spawned, |d, agent| {
            d.child(div().typed(TypeStyle::Callout, p).text_color(p.dim).child("spawned"))
                .child(div().typed(TypeStyle::Callout, p).font_weight(FontWeight::SEMIBOLD).child(agent))
        })
        .child(div().mono(TypeStyle::Caption).text_color(p.dim).child(fmt::clock(at)))
        .when(post.edited_at.as_option().is_some(), |d| d.child(div().typed(TypeStyle::Caption, p).text_color(p.dim).child("edited")))
        .when(item.in_side && post.also_in_channel, |d| d.child(div().typed(TypeStyle::Caption, p).text_color(p.dim).child("also in channel")))
        .when_some(item.roster.as_ref(), |d, r| d.child(div().typed(TypeStyle::Callout, p).text_color(p.dim).child(crate::roster::spawned_words(r.rows.len()))));

    // its tasks and links show while it's selected; at rest a post has its author, time, words and blocks
    // (MessageViews.swift:244)
    let chips = if item.selected { chips(item, p) } else { vec![] };
    // pinned: its mark over its words, and its tint down its leading edge (PostPins.swift's PinMark)
    let pinned = ctx.board.borrow().pinned(&post.id);
    let mut body = div().flex().flex_col().gap(pt(Space::XS)).flex_1().min_w_0();
    if let Some(side) = pinned {
        body = body.child(
            div()
                .flex()
                .items_center()
                .gap(pt(Space::XS))
                .typed(TypeStyle::Caption, p)
                .child(icon("pin.fill").size(TypeStyle::Caption.size()).weight(FontWeight::MEDIUM).color(p.pinned))
                .child(div().text_color(p.dim).child(pin_words(side))),
        );
    }
    if item.show_header {
        body = body.child(div().flex().flex_wrap().items_baseline().gap_x(pt(Space::S)).gap_y(pt(Space::XS)).child(header).children(chips));
    } else if !chips.is_empty() {
        body = body.child(div().flex().flex_wrap().gap(pt(Space::S)).children(chips));
    }
    if let Some((root, words)) = &item.thread_of {
        // a reply shown in the channel too: which thread it's in, in one line, a click opening it (MB-827)
        let (c2, root) = (ctx.clone(), root.clone());
        body = body.child(
            div()
                .id(SharedString::from(format!("{}-thread", post.id)))
                .flex()
                .typed(TypeStyle::Footnote, p)
                .text_color(p.dim)
                .cursor_pointer()
                .child(div().flex_1().min_w_0().truncate().child(thread_words(words)))
                .on_click(move |_, _, cx| c2.emit(PostEvent::OpenSide(root.clone()), cx)),
        );
    }
    if let Some((who, words)) = &item.quote {
        // the post it answers, in one line (Replies.swift:158's ReplyQuoteLine): a short bar, the reply arrow, the
        // name in secondary and its words in tertiary, at footnote
        let (c2, target) = (ctx.clone(), post.reply_to.as_option().map(|r| r.id.clone()).unwrap_or_default());
        body = body.child(
            div()
                .id(SharedString::from(format!("{}-quote", post.id)))
                .flex()
                .gap(pt(Space::S))
                .items_center()
                .typed(TypeStyle::Footnote, p)
                .cursor_pointer()
                .child(div().flex_none().w(pt(2.)).h(pt(14.)).rounded(pt(1.)).bg(p.faint))
                .child(icon("arrowshape.turn.up.left").size(TypeStyle::Caption2.size()).weight(FontWeight::SEMIBOLD).color(p.dim))
                .child(div().flex_none().text_color(p.text).child(who.clone()))
                .child(div().flex_1().min_w_0().truncate().text_color(p.dim).child(words.clone()))
                .on_click(move |_, _, cx| c2.emit(PostEvent::GoTo(target.clone()), cx)),
        );
    }
    // a long post's words fold after a few lines, Show more under them (fold.rs); its other blocks show as they are
    let long = fold::is_long(post);
    let folded = long && !fold::is_open(cx, &post.id);
    let mut left = folded.then_some(fold::FOLD_LINES);
    // Show more goes under the words it opens, not under the post's last block (James, thread 1018 [80701]): after the
    // text block the fold cuts, or, open, after the last text block
    let after = fold::anchor(post, folded);
    let fold_button = |cx: &gpui::App| {
        let (c2, post_id, index) = (ctx.clone(), post.id.clone(), item.index);
        let open = fold::is_open(cx, &post.id);
        // in a row of its own, so only its words take the click
        div().flex().child(
            div()
                .id(SharedString::from(format!("{}-fold", post.id)))
                .relative()
                // PostBody.swift:133: footnote, in the accent
                .typed(TypeStyle::Footnote, p)
                .text_color(p.accent)
                .cursor_pointer()
                .child(track(&ctx.rects, fold_node(item.index)))
                .child(if open { "Show less" } else { "Show more" })
                .on_click(move |_, _, cx| {
                    fold::toggle(cx, &post_id);
                    (c2.refresh)(index, cx);
                }),
        )
    };
    // its blocks one under another, 12 pt apart (PostBody.swift:115 and ExtensionBlocks.swift:290: Space.m)
    let mut shown = div().flex().flex_col().gap(pt(Space::M)).min_w_0();
    // dd-calls (VEL-109): a post with `call` set has the call's card under its words, over its other blocks (its
    // transcript), as MessageViews.swift:329 (call_card.rs)
    let mut carded = post.call.as_option().is_none();
    if let Some(r) = &item.roster {
        shown = shown.child(crate::roster::view(r, ctx, item.index, p, crate::reduce_motion()));
    }
    if let Some(s) = spawn_root {
        shown = shown.child(crate::roster::thread_root(s, &post.id, ctx, item.index, p));
    }
    // its spawn block is the root's lines over
    let is_spawn = |b: &&next_board::pb::Block| spawn_root.is_some() && matches!(b.family, Some(Family::Spawn(_)));
    for (i, b) in post.blocks.iter().enumerate().filter(|_| item.roster.is_none()).filter(|(_, b)| !is_spawn(b)) {
        if !carded && !matches!(b.family, Some(Family::Text(_))) {
            carded = true;
            if let Some(card) = crate::call_card::card(post, ctx, p, item.index, fmt::now()) {
                shown = shown.child(card);
            }
        }
        match (left.as_mut(), &b.family) {
            (Some(0), Some(Family::Text(_))) => {}
            // MB-1190: a form's card says what its words say
            (_, Some(Family::Text(_))) if crate::command_card::hides_words(post) => {}
            (Some(l), Some(Family::Text(t))) => {
                let (words, used) = fold::cut(&t.markdown, *l);
                *l -= used;
                if words.len() == t.markdown.len() {
                    shown = shown.child(blocks::block_view(b, &bx, i));
                } else {
                    let mut cut = b.clone();
                    if let Some(Family::Text(t)) = &mut cut.family {
                        t.markdown = words;
                    }
                    shown = shown.child(blocks::block_view(&cut, &bx, i));
                }
            }
            _ => shown = shown.child(blocks::block_view(b, &bx, i)),
        }
        if long && after == Some(i) {
            shown = shown.child(fold_button(cx));
        }
    }
    // MB-1056: its sign-ins' card, under its words (sign_in_card.rs)
    if let Some(card) = crate::sign_in_card::card(post, item.activity.as_ref(), ctx, p, item.index, fmt::now()) {
        shown = shown.child(card);
    }
    if !post.blocks.is_empty() {
        body = body.child(shown);
    }
    if !carded && let Some(card) = crate::call_card::card(post, ctx, p, item.index, fmt::now()) {
        body = body.child(card);
    }
    if let Some(a) = &item.activity {
        if !a.reactions.is_empty() {
            body = body.child(reactions(item, p, base));
        }
        // a roster's replies are on its rows
        if let Some(side) = a.thread.as_option().filter(|s| s.replies > 0 && !item.in_side && item.roster.is_none()) {
            // "3 replies · 1 new ›" and nothing else (MessageViews.swift:532's QuietSideLine): who replied is in its
            // accessibility label, as the Swift app has it in the tooltip
            let (c2, post_id) = (ctx.clone(), post.id.clone());
            body = body.child(
                div()
                    .id(SharedString::from(format!("{}-side", post.id)))
                    .relative()
                    .flex()
                    .items_center()
                    .gap(pt(Space::XS))
                    .py(pt(Space::XXS))
                    .typed(TypeStyle::Footnote, p)
                    .cursor_pointer()
                    .child(track(&ctx.rects, base + OFF_SIDE))
                    .child(div().text_color(p.dim).child(if side.replies == 1 { "1 reply".to_string() } else { format!("{} replies", side.replies) }))
                    .when(side.unread > 0, |d| d.child(div().text_color(p.accent).child(format!("· {} new", side.unread))))
                    .child(icon("chevron.right").size(TypeStyle::Caption2.size()).weight(FontWeight::SEMIBOLD).color(p.dim))
                    .on_click(move |_, _, cx| c2.emit(PostEvent::OpenSide(post_id.clone()), cx)),
            );
        }
    }

    // MessageViews.swift:275: a 34 pt face, 12 pt to the words; under a post by the same person, the face's room
    // keeps its time, shown on hover (hover.rs draws it)
    let gutter = if item.show_header {
        let ringed = ring::is_ringed(ctx, &post.id, "author");
        face_with(&handle, &name, agent, author.and_then(|a| ctx.member_picture(&a.id)), FACE, p).when(ringed, |d| d.child(ring::mark(ctx, p, !agent, if agent { 1. } else { 0. }))).into_any_element()
    } else {
        div()
            .flex_none()
            .w(pt(FACE))
            .pt(pt(Space::XS))
            .mono(TypeStyle::Caption2)
            .text_color(with_alpha(p.dim, 0.0))
            .child(fmt::clock(at))
            .into_any_element()
    };
    let (menu_ctx, menu_post) = (ctx.clone(), post.id.clone());
    let row = div()
        .id(id)
        .group(SharedString::from(format!("g-{}", post.id)))
        // a right-click: its menu (VEL-83, the app draws it)
        .when(!item.draft, |d| d.on_mouse_down(gpui::MouseButton::Right, move |e, _, cx| menu_ctx.emit(PostEvent::Menu { post: menu_post.clone(), at: e.position }, cx)))
        .when(item.draft, |d| d.opacity(DRAFT))
        .relative()
        .w_full()
        .flex()
        .justify_center()
        .px(pt(Space::L))
        // 16 pt between two people's posts, 8 under the one before by the same person
        .py(pt(if item.show_header { Space::S } else { Space::XS }))
        .child(track(&ctx.rects, base))
        // a pinned post's tint, and its edge on the leading side (PostPins.swift:435's pinTint)
        .when(pinned.is_some(), |d| {
            d.bg(alpha(p.pinned, Fill::PINNED)).child(div().absolute().left_0().top_0().bottom_0().w(pt(3.)).bg(p.pinned))
        })
        // min_w_0: a long code line scrolls in its box, not widening the post past its panel
        .child(div().w_full().min_w_0().max_w(pt(COLUMN)).flex().gap(pt(Space::M)).child(gutter).child(body));
    let p = plain;
    let row = mark(row, item, pinned.is_some(), p);
    match (&item.new_day, item.new_posts, item.side_replies) {
        (None, None, None) => row.into_any_element(),
        (day, new, replies) => div()
            .w_full()
            .flex()
            .flex_col()
            // the day, then the new-posts line, over the post (ThreadView.swift:1416)
            .when_some(day.as_ref(), |d, day| d.child(day_line(day, p)))
            .when_some(new, |d, n| d.child(new_line(n, p)))
            .child(row)
            .when_some(replies, |d, n| d.child(replies_line(n, p)))
            .into_any_element(),
    }
}

/// The mark's colour (you are here): the accent while the posts have the keys, the highlight (grey) while they're
/// elsewhere. None: the post isn't marked.
pub fn mark_color(item: &PostItem, p: &Palette) -> Option<gpui::Rgba> {
    item.marked.then(|| if item.keys || item.editing { p.accent } else { p.highlight })
}

/// The flash `elapsed` after the post was landed on: 1 at first, easing out to nothing at `FLASH_FOR`; None from then on.
pub fn flash_at(elapsed: std::time::Duration) -> Option<f32> {
    let t = elapsed.as_secs_f32() / FLASH_FOR.as_secs_f32();
    // ease-out quint, as the flash goes: most of it gone in the first third
    (t < 1.).then(|| (1. - t).powi(5))
}

/// You are here (MB-1242's Row Light): the thread's place, picked with the keys or landed on by a jump, has a band of
/// light across its row, strongest where the words start and gone at the panel's edges: the accent while the posts have
/// the keys, the highlight, fainter, while they're elsewhere (VEL-75's c), so blue only ever means the keys. It lands
/// bright and settles (`flash_at`) while the keys are here. A pinned post keeps its gold edge over it. Behind the row, so
/// nothing moves, and on the post's own row only: the day line and the "N new" line over it stay as they are.
fn mark(row: gpui::Stateful<gpui::Div>, item: &PostItem, pinned: bool, p: &Palette) -> AnyElement {
    let Some(color) = mark_color(item, p) else { return row.into_any_element() };
    let (start, end) = if color == p.accent { Fill::ROW_LIGHT } else { Fill::ROW_AWAY };
    let fade = |a: f32, b: f32| {
        div().h_full().bg(gpui::linear_gradient(90., gpui::linear_color_stop(alpha(color, a), 0.), gpui::linear_color_stop(alpha(color, b), 1.)))
    };
    // out from the reading column's edges; where the panel is no wider than it, over the row's own padding
    let side = pt(Space::L);
    div()
        .relative()
        // its width said: under a day or "N new" line it was measured again without one, after the post was laid out, and
        // the post's words were painted at that measure's width (VEL-187)
        .w_full()
        .when_some(item.flash, |d, f| d.bg(alpha(p.accent, FLASH * f)))
        .child(
            div()
                .absolute()
                .inset_0()
                .flex()
                .child(track(&item.ctx.rects, A_MARK))
                .child(fade(0., start).flex_1().min_w(side))
                .child(fade(start, end).w(pt(COLUMN)).min_w_0())
                .child(fade(end, 0.).flex_1().min_w(side)),
        )
        .child(row)
        .when(pinned, |d| d.child(div().absolute().left_0().top_0().bottom_0().w(pt(3.)).bg(p.pinned).child(track(&item.ctx.rects, A_PIN_EDGE))))
        .into_any_element()
}

/// Under a side thread's root: "3 replies" in footnote secondary, then a hairline (SideThread.swift:333)
fn replies_line(n: usize, p: &Palette) -> AnyElement {
    div()
        .flex()
        .items_center()
        .gap(pt(Space::S))
        .px(pt(Space::L))
        .py(pt(Space::S))
        .child(
            div()
                .flex_none()
                .typed(TypeStyle::Footnote, p)
                .text_color(p.dim)
                .child(if n == 1 { "1 reply".to_string() } else { format!("{n} replies") }),
        )
        .child(div().flex_1().h(px(1.)).bg(p.edge))
        .into_any_element()
}

/// Over a day's first post: a hairline, the day in caption secondary, a hairline (ThreadView.swift:1281's
/// DayDivider)
fn day_line(day: &str, p: &Palette) -> AnyElement {
    let line = || div().flex_1().h(px(1.)).bg(alpha(p.text, 0.1));
    div()
        .flex()
        .items_center()
        .gap(pt(Space::S))
        .px(pt(Space::L))
        .py(pt(Space::S))
        .child(line())
        .child(div().flex_none().typed(TypeStyle::Caption, p).text_color(p.dim).child(day.to_string()))
        .child(line())
        .into_any_element()
}

/// Over the first post you hadn't read: a hairline in the accent at 70%, then "12 new" in caption accent, 16 pt
/// in from the sides and 4 above and below (ReadPlace.swift's NewPostsDivider; Tone.new is the accent)
fn new_line(n: usize, p: &Palette) -> AnyElement {
    div()
        .flex()
        .items_center()
        .gap(pt(Space::S))
        .px(pt(Space::L))
        .py(pt(Space::XS))
        .child(div().flex_1().h(px(1.)).bg(alpha(p.accent, 0.7)))
        .child(div().flex_none().typed(TypeStyle::Caption, p).text_color(p.accent).child(format!("{n} new")))
        .into_any_element()
}

/// how much of a post still being written shows
pub const DRAFT: f32 = 0.6;
/// a post's face, in points (MessageViews.swift:277)
pub const FACE: f32 = 34.;
/// the reading column: face, gap and words (MessageViews.swift:384)
pub const COLUMN: f32 = 640.;

/// Over a reply shown in the channel too: "Replied in a thread: Migration plan: every side thread…".
pub fn thread_words(root: &str) -> String {
    if root.is_empty() { "Replied in a thread".into() } else { format!("Replied in a thread: {root}") }
}

/// What such a reply's node says in its thread.
pub const ALSO: &str = "Also in channel";

/// A pinned post's mark, and what its node says (Swift's PinMark): "Pinned", or "Pinned with its thread".
pub fn pin_words(side: bool) -> &'static str {
    if side { "Pinned with its thread" } else { "Pinned" }
}

/// A face as brand v2 draws it (ProfilePicture.swift:136's AvatarFace), `size` points across: a person round, in the
/// highlight, their initials in the sky's colour; an agent (a robot, the Mac) a rounded square on a 10% grey with a
/// hairline edge, its handle's first two letters in mono. The shape says person or agent: no colour of its own.
pub fn face(handle: &str, name: &str, agent: bool, size: f32, p: &Palette) -> gpui::Div {
    face_with(handle, name, agent, None, size, p)
}

/// `face`, with their picture on this Mac filling the shape where they have one (AvatarFace's RemoteImage).
pub fn face_with(handle: &str, name: &str, agent: bool, picture: Option<std::path::PathBuf>, size: f32, p: &Palette) -> gpui::Div {
    let d = div().relative().flex_none().size(pt(size)).flex().items_center().justify_center();
    let d = if agent { d.rounded(pt(size * 0.24)).bg(alpha(p.text, 0.1)).border_1().border_color(p.edge) } else { d.rounded_full().bg(p.highlight) };
    if let Some(path) = picture {
        let i = gpui::img(path).size_full().object_fit(gpui::ObjectFit::Cover);
        return d.child(if agent { i.rounded(pt(size * 0.24)) } else { i.rounded_full() });
    }
    if agent {
        d.font_family(next_theme::tokens::MONO)
            .text_size(pt(size * 0.36))
            .font_weight(FontWeight::MEDIUM)
            .text_color(p.text)
            .child(letters(handle))
    } else {
        d.font_family(next_theme::tokens::SANS)
            .text_size(pt(size * 0.38))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(p.top)
            .child(initials(name, handle))
    }
}

/// a person's initials: their name's first two words' first letters, else their handle's first (Board.swift:36)
pub fn initials(name: &str, handle: &str) -> String {
    let out: String = name.split_whitespace().take(2).filter_map(|w| w.chars().next()).collect();
    if out.is_empty() { handle.chars().take(1).collect::<String>().to_uppercase() } else { out.to_uppercase() }
}

/// an agent's two letters: its handle's first two, lower case ("sh" for shipwright; AvatarFace.letters)
pub fn letters(handle: &str) -> String {
    handle.trim_start_matches('@').chars().take(2).collect::<String>().to_lowercase()
}

/// A face 32 points across, where only a handle is known (the status rows, the pinned list): `face` with the
/// handle as the name.
pub fn avatar(name: &str, agent: bool, p: &Palette) -> gpui::Div {
    face(name, name, agent, 32., p)
}

/// A post's tasks and the pages it links, as pills (the first three tasks, then "+N").
fn chips(item: &PostItem, p: &Palette) -> Vec<AnyElement> {
    let (ctx, post) = (&item.ctx, &item.post);
    let mut out = vec![];
    for t in post.tasks.iter().take(3) {
        let (c2, target) = (ctx.clone(), format!("pm:task:{}", t.id));
        let ringed = ring::is_ringed(ctx, &post.id, &format!("task {}", t.id));
        out.push(
            next_ui::tag(t.name.clone(), Some(p.accent), p)
                .id(SharedString::from(format!("{}-chip-{}", post.id, t.id)))
                .relative()
                .cursor_pointer()
                .when(ringed, |d| d.child(ring::mark(ctx, p, true, 0.)))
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
                .typed(TypeStyle::Caption, p)
                .text_color(p.dim)
                .child(format!("+{}", post.tasks.len() - 3))
                .when(ringed, |d| d.child(ring::mark(ctx, p, true, 0.)))
                .into_any_element(),
        );
    }
    for (i, l) in post.links.iter().enumerate() {
        let (c2, url) = (ctx.clone(), l.clone());
        let host = l.split("//").nth(1).and_then(|r| r.split('/').next()).unwrap_or(l).to_string();
        let ringed = ring::is_ringed(ctx, &post.id, &format!("link {l}"));
        out.push(
            next_ui::tag(format!("↗ {host}"), None, p)
                .id(SharedString::from(format!("{}-link-{i}", post.id)))
                .relative()
                .cursor_pointer()
                .when(ringed, |d| d.child(ring::mark(ctx, p, true, 0.)))
                .on_click(move |_, _, cx| c2.emit(PostEvent::Open(url.clone()), cx))
                .into_any_element(),
        );
    }
    out
}

fn reactions(item: &PostItem, p: &Palette, base: u64) -> AnyElement {
    let ctx = &item.ctx;
    let a = item.activity.as_ref().expect("reactions come from the activity");
    // capsules 8 pt apart, the emoji and its count in caption (the Extensions pane's tag): yours in the accent at 15%,
    // the rest on the 10% grey
    let mut row = div().flex().flex_wrap().gap(pt(Space::S));
    for (i, r) in a.reactions.iter().enumerate() {
        let mine = r.by.iter().any(|m| m.name == ctx.me);
        let (c2, post, emoji) = (ctx.clone(), item.post.id.clone(), r.emoji.clone());
        // who reacted: in its help tag, and its right-click's menu (ReactionsRow: `help`, `contextMenu`)
        let who: Vec<String> = r.by.iter().map(|m| ctx.member_handle(&m.id, &m.name)).collect();
        let tip = who.iter().map(|h| format!("@{h}")).collect::<Vec<_>>().join(", ");
        let (c3, post3, sel) = (ctx.clone(), item.post.id.clone(), format!("reaction {} {}", item.post.id, r.emoji));
        let node = base + OFF_REACT + (i.min(5)) as u64;
        row = row.child(
            div()
                .id(SharedString::from(format!("{}-r{i}", item.post.id)))
                .relative()
                .flex()
                .items_center()
                .gap(pt(Space::XS))
                .px(pt(Space::S))
                .py(pt(Space::XXS))
                .rounded_full()
                .bg(if mine { alpha(p.accent, Fill::CHIP) } else { p.quaternary })
                .cursor_pointer()
                .typed(TypeStyle::Body, p)
                // one line: Geist's own height (body's 1.55 is the room between lines)
                .line_height(gpui::relative(1.3))
                .child(track(&ctx.rects, node))
                .child(r.emoji.clone())
                .child(div().typed(TypeStyle::Caption, p).when(mine, |d| d.text_color(p.accent)).child(r.by.len().to_string()))
                .debug_selector(move || sel.clone())
                .tooltip(next_ui::tip(tip))
                .on_mouse_down(gpui::MouseButton::Right, move |e, _, cx| {
                    // its own menu, not the post's
                    cx.stop_propagation();
                    c3.emit(PostEvent::Reactors { post: post3.clone(), at: e.position, who: who.clone() }, cx)
                })
                .on_click(move |_, _, cx| c2.emit(PostEvent::React { post: post.clone(), emoji: emoji.clone() }, cx)),
        );
    }
    row.into_any_element()
}
