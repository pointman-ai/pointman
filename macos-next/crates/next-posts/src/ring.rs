//! h and l on a selected post (the Mac's PostItems, MB-682): its items one at a time, ringed. Its author's face (where
//! its row draws one), its chips (its tasks, then the pages it links), its files, then the links and @names in its words
//! in the order written; each thing once; then its card's buttons, as the card draws them (VEL-178: James, thread 1018
//! [75334], "like they're part of the message"): an open decision's options and Other…, a permission's Approve and Not
//! now, a question's options, while they wait on you. ↩ opens the ringed one as a click does, Esc lets it go
//! (`ThreadView::ring_*`). A decision's number keys ring its option too (decide_keys.rs): one ring, not two.
//!
//! The ringed one has a ring drawn round it (`mark`, or `text::rich` for words) and a node of its own in the tree,
//! `A_RING`, under its post's, saying what VoiceOver says of it on the Mac: "Task PFE-12, In progress: Ship the relay,
//! 2 of 5".

use gpui::{IntoElement, div, prelude::*, px, rems};
use next_board::Post;
use next_board::pb::__buffa::oneof::block::Family;
use next_theme::Palette;
use next_ui::track;

use crate::ctx::{PostCtx, PostEvent};
use crate::md::{self, SpanKind};

/// The ringed item's node, under its post's: past the status pill (109_990), before the reply box (110_000).
pub const A_RING: u64 = 109_991;
/// Its id in the tree for agent-desktop and the smoke tests (the Mac has none: it says the ring rather than focus it).
pub const RING_ID: &str = "post-item-ring";

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    Author,
    Chip,
    File,
    /// a grid's "+n" tile: ↩ shows all its files, as a click on it does; the key the posts keep once it has
    /// (tiles.rs `more_key`)
    More(String),
    Words,
    /// a card's button (VEL-178): ↩ presses it as a click does
    Button,
}

/// A card's button's item id: a decision's or a question's option `n` (from 1), its Other…, a permission's Approve or
/// Not now.
pub fn option_id(n: i32) -> String {
    format!("button o{n}")
}
pub const OTHER_ID: &str = "button other";
pub const APPROVE_ID: &str = "button approve";
pub const DECLINE_ID: &str = "button decline";
/// an agent's form's Continue, or its Change once filled in (VEL-181)
pub const FORM_ID: &str = "button form";

/// The buttons `post`'s card draws, while they work (open, and it waits on you), in the order drawn.
fn buttons(post: &Post, ctx: &PostCtx) -> Vec<Item> {
    use next_board::pb::__buffa::oneof::ask::Kind as A;
    let mut out = vec![];
    // VEL-181: an agent's form to fill in, or one you filled in to change (secret_ask.rs)
    if let Some(form) = crate::secret_ask::of(post, ctx) {
        let label = crate::secret_ask::button(form.change).to_string();
        out.push(Item { id: FORM_ID.into(), kind: Kind::Button, opens: PostEvent::Form(form), label });
    }
    for b in &post.blocks {
        let Some(Family::Ask(a)) = &b.family else { continue };
        if a.state.to_i32() != 1 || !crate::blocks::decides_me(&a.decides, ctx) {
            continue;
        }
        let id = post.id.clone();
        let button = |item: String, label: String, opens: PostEvent| Item { id: item, kind: Kind::Button, opens, label };
        match &a.kind {
            Some(A::Choice(c)) => {
                for (i, o) in c.options.iter().enumerate() {
                    let n = i as i32 + 1;
                    out.push(button(option_id(n), format!("Option {n}: {o}"), PostEvent::Answer { post: id.clone(), option: n }));
                }
                out.push(button(OTHER_ID.into(), "Other…: answer in your own words".into(), PostEvent::Other { post: id.clone() }));
            }
            // no key to sign with: the card says where to approve it instead, and draws no buttons
            Some(A::Permission(_)) if ctx.board.borrow().signs() => {
                out.push(button(APPROVE_ID.into(), "Approve".into(), PostEvent::Decide { post: id.clone(), approve: true }));
                out.push(button(DECLINE_ID.into(), "Not now".into(), PostEvent::Decide { post: id.clone(), approve: false }));
            }
            Some(A::Question(q)) => {
                for (i, o) in q.options.iter().enumerate() {
                    let n = i as i32 + 1;
                    out.push(button(option_id(n), format!("{}: {}", o.key, o.label), PostEvent::Answer { post: id.clone(), option: n }));
                }
            }
            _ => {}
        }
    }
    out
}

/// One thing in a post that h/l can ring and ↩ opens.
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    /// what the post's row knows it by: "author", "task <id>", "link <url>", "file <id>", "words <link>"
    pub id: String,
    pub kind: Kind,
    /// what ↩ asks, as a click on it does
    pub opens: PostEvent,
    /// what VoiceOver says of it
    pub label: String,
}

/// A post's items, in the order h/l ring them. `face`: its row draws its author's face (not under the post before it by
/// the same person).
pub fn items(post: &Post, face: bool, ctx: &PostCtx) -> Vec<Item> {
    let mut out = vec![];
    if face && let Some(a) = post.author.as_option() {
        let handle = ctx.member_handle(&a.id, &a.name);
        if !handle.is_empty() {
            let name = ctx.linked().members.iter().find(|m| m.id == a.id).map(|m| m.name.clone()).filter(|n| !n.is_empty()).unwrap_or_else(|| a.name.clone());
            out.push(Item {
                id: "author".into(),
                kind: Kind::Author,
                opens: PostEvent::Open(format!("pm:member:{handle}")),
                label: format!("{name}'s profile"),
            });
        }
    }
    for t in &post.tasks {
        let label = match ctx.task(&t.id) {
            Some(s) => {
                let r = if s.r#ref.is_empty() { &t.name } else { &s.r#ref };
                let state = s.state.as_option().map(|x| x.name.clone()).unwrap_or_default();
                format!("Task {r}, {state}: {}", s.title)
            }
            None => format!("Task {}", t.name),
        };
        out.push(Item { id: format!("task {}", t.id), kind: Kind::Chip, opens: PostEvent::Open(format!("pm:task:{}", t.id)), label });
    }
    for l in &post.links {
        out.push(Item { id: format!("link {l}"), kind: Kind::Chip, opens: PostEvent::Open(l.clone()), label: format!("Link: {}", place(l)) });
    }
    for (block_ix, b) in post.blocks.iter().enumerate() {
        if let Some(Family::Files(f)) = &b.family {
            // the tiles its grid draws: the first eight, the last "+n" for the rest, until that's clicked (PostKeys.swift)
            let files: Vec<_> = f.files.iter().filter_map(|fr| Some((fr.file.as_option()?.id.clone(), fr.version.as_option().map(|v| v.id.clone())))).collect();
            let key = crate::tiles::more_key(&post.id, block_ix);
            let (count, more) = crate::tiles::grid_count(files.len(), ctx.state.borrow().expanded.contains(&key));
            for (i, (file, version)) in files.into_iter().take(count).enumerate() {
                let (kind, label) = if more > 0 && i == count - 1 {
                    (Kind::More(key.clone()), format!("{more} more files"))
                } else {
                    (Kind::File, format!("File: {}", ctx.file_name(&file).unwrap_or_else(|| file.clone())))
                };
                out.push(Item { id: format!("file {file}"), kind, opens: PostEvent::OpenFile { file, version }, label });
            }
        }
    }
    let mut seen: std::collections::HashSet<String> =
        out.iter().filter_map(|i| if let PostEvent::Open(l) = &i.opens { Some(l.clone()) } else { None }).collect();
    for b in &post.blocks {
        let Some(Family::Text(t)) = &b.family else { continue };
        let (words, refs) = crate::blocks::shown_words(ctx, &post.id, &b.id, &t.markdown);
        let src = crate::text::words_source(&words, &refs, ctx);
        for block in md::blocks(&src) {
            let inl = match block {
                md::Block::Heading(_, i) | md::Block::Para(i) | md::Block::Quote(i) | md::Block::Item { text: i, .. } => i,
                t @ md::Block::Table { .. } => t.joined(),
                md::Block::Code { .. } | md::Block::Rule => continue,
            };
            for s in &inl.spans {
                let Some(link) = target(&s.kind) else { continue };
                if !seen.insert(link.clone()) {
                    continue;
                }
                let written = inl.text.get(s.range.clone()).unwrap_or_default().trim().to_string();
                let label = if written.is_empty() { link.clone() } else { written };
                out.push(Item { id: format!("words {link}"), kind: Kind::Words, opens: PostEvent::Open(link), label });
            }
        }
    }
    out.extend(buttons(post, ctx));
    out.extend(crate::sign_in_card::items(post, ctx));
    out.extend(crate::command_card::items(post, ctx));
    out
}

/// What a span in a post's words opens: a link's address, an @name's profile.
pub fn target(kind: &SpanKind) -> Option<String> {
    match kind {
        SpanKind::Link(u) => Some(u.clone()),
        SpanKind::Mention(h) => Some(format!("pm:member:{h}")),
        _ => None,
    }
}

/// "example.org/docs/setup": a link chip's words, its host and path without a trailing slash, at most 40 characters
/// (PostLinkChip.place).
pub fn place(url: &str) -> String {
    let Some((_, rest)) = url.split_once("://") else { return url.to_string() };
    let rest = rest.split(['?', '#']).next().unwrap_or(rest);
    let (host, path) = rest.split_once('/').map_or((rest, ""), |(h, p)| (h, p));
    if host.is_empty() {
        return url.to_string();
    }
    let words = format!("{host}/{path}");
    let words = words.trim_end_matches('/');
    if words.chars().count() > 40 { format!("{}…", words.chars().take(39).collect::<String>()) } else { words.to_string() }
}

/// The item after (+1) or before (-1) the ringed one, round from the last to the first and back; from none, the first
/// (l) or the last (h).
pub fn step<'a>(items: &'a [Item], from: Option<&str>, by: i32) -> Option<&'a Item> {
    if items.is_empty() {
        return None;
    }
    let n = items.len() as i32;
    match from.and_then(|r| items.iter().position(|i| i.id == r)) {
        Some(i) => Some(&items[(i as i32 + by).rem_euclid(n) as usize]),
        None => if by > 0 { items.first() } else { items.last() },
    }
}

/// What's said of the ringed one: "Task PFE-12, In progress: Ship the relay, 2 of 5".
pub fn said(item: &Item, items: &[Item]) -> String {
    let at = items.iter().position(|i| i == item).unwrap_or(0) + 1;
    format!("{}, {at} of {}", item.label, items.len())
}

/// Is `item` the ringed one on `post`?
pub fn is_ringed(ctx: &PostCtx, post: &str, item: &str) -> bool {
    ctx.ring.borrow().as_ref().is_some_and(|(p, i)| p == post && i == item)
}

/// The ring's line, and the room between it and what it's round: what's behind shows there, so it's seen round a button
/// of its own blue (VEL-178).
pub const LINE: f32 = 2.;
pub const GAP: f32 = 2.;

/// The ring round a face, a chip, a file or a card's button, taking no room, with the ringed node's bounds. Its parent is
/// `relative`, its border `edge` wide: an absolute child is placed from inside that.
pub fn mark(ctx: &PostCtx, p: &Palette, round: bool, edge: f32) -> impl IntoElement + use<> {
    let out = px(-(edge + GAP + LINE));
    // `post-ring`: where it's painted, for tests (one ring at a time)
    let d = div().debug_selector(|| "post-ring".to_string()).absolute().top(out).left(out).right(out).bottom(out).border(px(LINE)).border_color(p.accent);
    if round { d.rounded_full() } else { d.rounded(rems(0.75)) }.child(track(&ctx.rects, A_RING))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_link_chip_says_its_host_and_path() {
        assert_eq!(place("https://example.org/docs/setup"), "example.org/docs/setup");
        assert_eq!(place("https://example.org/docs/"), "example.org/docs");
        assert_eq!(place("https://example.org"), "example.org");
        assert_eq!(place("https://spacesheep.dev/@james/vel-29-moving-the-mac-app-to-gpui-screen-by-screen"), "spacesheep.dev/@james/vel-29-moving-the…");
        assert_eq!(place("not a link"), "not a link");
    }

    #[test]
    fn step_goes_round_and_starts_at_either_end() {
        let it = |id: &str| Item { id: id.into(), kind: Kind::Chip, opens: PostEvent::Open(id.into()), label: id.into() };
        let all = [it("a"), it("b"), it("c")];
        let ids = |x: Option<&Item>| x.map(|i| i.id.clone());
        assert_eq!(ids(step(&all, None, 1)), Some("a".into()), "l from none: the first");
        assert_eq!(ids(step(&all, None, -1)), Some("c".into()), "h from none: the last");
        assert_eq!(ids(step(&all, Some("c"), 1)), Some("a".into()), "l from the last: round to the first");
        assert_eq!(ids(step(&all, Some("a"), -1)), Some("c".into()), "h from the first: round to the last");
        assert_eq!(said(&all[1], &all), "b, 2 of 3");
        assert!(step(&[], None, 1).is_none());
    }

    /// The Every block thread's first post: velocity's face; its chips (VEL-29, VEL-2, then the Spacesheep page); then its
    /// words in the order written (the bare address, @james, the link), VEL-29 in its words not again
    #[test]
    fn a_posts_items_in_the_order_h_and_l_ring_them() {
        let board = next_board::fixture();
        let ctx = PostCtx::new(board.clone(), "ch_30003");
        let posts = board.borrow().posts("ch_30003");
        let labels = |post: &Post, face| items(post, face, &ctx).into_iter().map(|i| i.label).collect::<Vec<_>>();
        assert_eq!(
            labels(&posts[0], true),
            [
                "Velocity's profile",
                "Task VEL-29, In progress: Rewrite the Mac app on GPUI",
                "Task VEL-2, Done: Mac app is sluggish",
                "Link: spacesheep.dev/@james/vel-29-moving-the…",
                "https://spacesheep.dev",
                "@james",
                "link",
            ]
        );
        let all = items(&posts[0], true, &ctx);
        assert_eq!(all[0].opens, PostEvent::Open("pm:member:velocity".into()));
        assert_eq!(all[1].opens, PostEvent::Open("pm:task:task_1867".into()), "as its chip's click");
        assert_eq!(all[5].opens, PostEvent::Open("pm:member:james".into()));
        assert_eq!(all[6].opens, PostEvent::Open("https://github.com/pointman-ai/pointman".into()));
        assert_eq!(labels(&posts[0], false)[0], "Task VEL-29, In progress: Rewrite the Mac app on GPUI", "no face drawn: none ringed");
        // a post of files: James's face, then each file as drawn, then nothing in its words
        let files = posts.iter().find(|p| p.id == "post_70008").unwrap();
        assert_eq!(
            labels(files, true),
            ["James Briggs's profile", "File: screen_3711.png", "File: screen_3723.png", "File: screen_3753.png", "File: screen_4012.png", "File: render.jpg"]
        );
        assert_eq!(items(files, true, &ctx)[1].opens, PostEvent::OpenFile { file: "file_3711".into(), version: None });
    }

    /// VEL-178 (James [75334]: "h/l keys should allow us to select buttons in cards like this"): an open card's buttons
    /// ring after the post's other items, in the order drawn, each pressing what its click does; a permission's Approve
    /// and Not now, a decision's options and Other…. A closed card, or one waiting on someone else, rings none.
    #[test]
    fn an_open_cards_buttons_ring_after_its_other_items() {
        let fixture = std::rc::Rc::new(std::cell::RefCell::new(next_board::FixtureBoard::new()));
        let (thread, perm) = {
            let b = fixture.borrow();
            let (thread, _) = b.first_open_decision().expect("an open decision");
            let perm = next_board::Board::posts(&*b, &thread).into_iter().find(|p| next_board::posts::open_permission(p).is_some()).expect("an open permission");
            (thread, perm)
        };
        let ask = fixture.borrow_mut().add_ask(&thread, "loupe", "Ship it?", &["Yes", "No"]);
        let ask = next_board::Board::posts(&*fixture.borrow(), &thread).into_iter().find(|p| p.id == ask).unwrap();
        let board: next_board::SharedBoard = fixture.clone();
        let ctx = PostCtx::new(board, &thread);
        let buttons = |post: &Post| items(post, false, &ctx).into_iter().filter(|i| i.kind == Kind::Button).map(|i| (i.id, i.label, i.opens)).collect::<Vec<_>>();
        assert_eq!(
            buttons(&perm),
            [
                (APPROVE_ID.to_string(), "Approve".to_string(), PostEvent::Decide { post: perm.id.clone(), approve: true }),
                (DECLINE_ID.to_string(), "Not now".to_string(), PostEvent::Decide { post: perm.id.clone(), approve: false }),
            ]
        );
        assert_eq!(
            buttons(&ask),
            [
                (option_id(1), "Option 1: Yes".to_string(), PostEvent::Answer { post: ask.id.clone(), option: 1 }),
                (option_id(2), "Option 2: No".to_string(), PostEvent::Answer { post: ask.id.clone(), option: 2 }),
                (OTHER_ID.to_string(), "Other…: answer in your own words".to_string(), PostEvent::Other { post: ask.id.clone() }),
            ]
        );
        assert_eq!(items(&perm, true, &ctx).last().map(|i| i.id.clone()), Some(DECLINE_ID.to_string()), "after its face: last");
        // answered: no buttons left to press
        next_board::Board::answer_ask(&mut *fixture.borrow_mut(), &ask.id, Some(1), None).unwrap();
        let ask = next_board::Board::posts(&*fixture.borrow(), &thread).into_iter().find(|p| p.id == ask.id).unwrap();
        assert!(buttons(&ask).is_empty(), "closed: none");
    }

    /// VEL-121: a post's file links ring as the files' names (and "at" a moment), each opening at the version and moment
    /// its link names, core's references to them too (a `pm:file:` reference had no room for them, and showed the raw
    /// link); a file the board hasn't is "file <n>". They're drawn in Next's link style, as Swift draws them: no pill.
    #[test]
    fn a_posts_file_links_ring_as_their_names_and_open_at_their_version_and_moment() {
        let fixture = std::rc::Rc::new(std::cell::RefCell::new(next_board::FixtureBoard::new()));
        let words = "Pictures: pointman://asset/9001?v=9101 and the cut at pointman://asset/9002?v=9201&t=83.4, gone: pointman://asset/9999.";
        let post: Post = serde_json::from_value(serde_json::json!({"id": "post_79121", "channel": {"id": "ch_30003"},
            "author": {"id": "mem_290", "name": "loupe"}, "createdAt": "2026-11-13T03:00:00Z",
            "blocks": [{"id": "block_79121", "text": {"markdown": words}}]}))
        .unwrap();
        // core marks each link as the file it names (the gone one as missing), as it does on the board
        let refs: Vec<serde_json::Value> = [("pointman://asset/9001?v=9101", "file_9001", "STATE_OPEN"),
            ("pointman://asset/9002?v=9201&t=83.4", "file_9002", "STATE_OPEN"), ("pointman://asset/9999", "file_9999", "STATE_MISSING")]
        .iter()
        .map(|(w, id, state)| {
            let start = words.find(w).unwrap();
            serde_json::json!({"block": {"id": "block_79121"}, "start": start, "end": start + w.len(), "written": w,
                "object": {"file": {"id": id}}, "state": state})
        })
        .collect();
        let activity = serde_json::from_value(serde_json::json!({"post": {"id": "post_79121"}, "refs": refs})).unwrap();
        fixture.borrow_mut().put_post("ch_30003", post.clone());
        fixture.borrow_mut().put_activity("ch_30003", activity);
        let board: next_board::SharedBoard = fixture.clone();
        let ctx = PostCtx::new(board, "ch_30003");
        let got: Vec<_> = items(&post, false, &ctx).into_iter().map(|i| (i.label, i.opens)).collect();
        let open = |l: &str| PostEvent::Open(l.into());
        assert_eq!(
            got,
            [
                ("↗ render.jpg".to_string(), open("pointman://asset/9001?v=9101")),
                ("↗ demo-cut.mp4 at 1:23".to_string(), open("pointman://asset/9002?v=9201&t=83.4")),
                ("↗ file 9999".to_string(), open("pointman://asset/9999")),
            ]
        );
        // drawn as a link: the accent, underlined, nothing behind it (a task's reference has a tint)
        let p = next_theme::theme::named("day").expect("the day theme");
        let src = crate::text::words_source(words, &crate::blocks::block_refs(&ctx, "post_79121", "block_79121"), &ctx);
        let Some(md::Block::Para(inl)) = md::blocks(&src).into_iter().next() else { panic!("a paragraph: {src}") };
        let runs = crate::text::runs(&inl, &crate::text::Base::new(&p), &p, "james");
        let at = inl.text.find("↗ render.jpg").unwrap();
        let mut from = 0;
        let run = runs.iter().find(|r| {
            from += r.len;
            from > at
        });
        assert!(run.is_some_and(|r| r.background_color.is_none() && r.underline.is_some()), "a link, not a pill: {inl:?}");
    }

    /// A file the post attached at a version opens at that version, as Swift's tile does (Attachment.route), not its
    /// newest.
    #[test]
    fn a_file_attached_at_a_version_opens_at_it() {
        use next_board::pb::__buffa::oneof::block::Family;
        let board = next_board::fixture();
        let ctx = PostCtx::new(board.clone(), "ch_30003");
        let mut post = board.borrow().posts("ch_30003").into_iter().find(|p| p.id == "post_70008").unwrap();
        for b in &mut post.blocks {
            if let Some(Family::Files(f)) = &mut b.family {
                for fr in &mut f.files {
                    if fr.file.as_option().is_some_and(|x| x.id == "file_9001") {
                        fr.version = next_board::pb::FileVersionRef { id: "ver_9101".into(), ..Default::default() }.into();
                    }
                }
            }
        }
        let opens: Vec<_> = items(&post, false, &ctx).into_iter().filter(|i| i.kind == Kind::File).map(|i| i.opens).collect();
        assert!(opens.contains(&PostEvent::OpenFile { file: "file_9001".into(), version: Some("ver_9101".into()) }), "{opens:?}");
        assert!(opens.contains(&PostEvent::OpenFile { file: "file_3711".into(), version: None }), "none attached: its newest");
    }
}
