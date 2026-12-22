//! MB-1153 (Agent Thread, James's pick for MB-1151): a channel's spawns as one roster. Consecutive top-level spawn
//! posts by the same author, each within 10 minutes of the one before and no other top-level post between, draw as one
//! post: "gtm spawned six agents", then a row per agent with its live state (Spawn.live, MB-1152) and its thread's
//! replies. The first post of the run draws it; the others draw nothing but stay in the list, so ↑/↓ moves through the
//! rows (each row is its post) and ↩ opens that agent's thread. The first 3 rows, then "Show N more": pages of 10.

use gpui::{AnyElement, Animation, AnimationExt, FontWeight, IntoElement, Rgba, SharedString, div, prelude::*};
use next_board::Post;
use next_board::pb::Spawn;
use next_board::pb::__buffa::oneof::block::Family;
use next_theme::Palette;
use next_theme::tokens::{Parts, Radius, Space, TypeStyle, Typed, alpha, pt};

use crate::ctx::{PostCtx, PostEvent};

/// How far apart two spawns of a run may be, in seconds
pub const RUN_SECONDS: i64 = 10 * 60;
/// Rows a folded roster shows
pub const FEW: usize = 3;
/// Rows a page shows, unfolded
pub const PAGE: usize = 10;
/// The narrowest a row's handle goes, in points: a few letters and its "…"
pub const HANDLE_LEAST: f32 = 96.;

/// The agents of one run, as its first post draws them
#[derive(Clone)]
pub struct Roster {
    /// its fold and page live in `UiState` under this (the first post's id)
    pub key: String,
    pub rows: Vec<Row>,
    /// the row of the post the keys are on (or a jump landed on): tinted
    pub current: Option<usize>,
}

#[derive(Clone)]
pub struct Row {
    pub post: String,
    pub spawn: Spawn,
    pub replies: u32,
}

/// Its spawn block, if the post is a spawn's card
pub fn spawn_of(p: &Post) -> Option<&Spawn> {
    p.blocks.iter().find_map(|b| match &b.family {
        Some(Family::Spawn(s)) => Some(&**s),
        _ => None,
    })
}

fn top_level(p: &Post) -> bool {
    p.in_thread.as_option().is_none_or(|r| r.id.is_empty())
}

/// Whether `b` carries on the run `a` is in: both spawns at the top level, by the same author, `b` within 10 minutes
fn joins(a: &Post, b: &Post) -> bool {
    let author = |p: &Post| p.author.as_option().map(|a| a.id.clone());
    let at = |p: &Post| p.created_at.as_option().map(|t| t.seconds).unwrap_or(0);
    spawn_of(a).is_some() && spawn_of(b).is_some() && top_level(a) && top_level(b) && author(a) == author(b) && (0..=RUN_SECONDS).contains(&(at(b) - at(a)))
}

/// The run post `ix` is in, as the posts' indices, its first first; None: it isn't a top-level spawn. Replies shown in
/// the channel too don't break a run (only top-level posts do).
pub fn run_of(posts: &[Post], ix: usize) -> Option<Vec<usize>> {
    let post = posts.get(ix)?;
    if spawn_of(post).is_none() || !top_level(post) {
        return None;
    }
    let prev = |j: usize| (0..j).rev().find(|&k| top_level(&posts[k]));
    let next = |j: usize| (j + 1..posts.len()).find(|&k| top_level(&posts[k]));
    let mut head = ix;
    while let Some(k) = prev(head).filter(|&k| joins(&posts[k], &posts[head])) {
        head = k;
    }
    let mut rows = vec![head];
    while let Some(k) = next(*rows.last().unwrap()).filter(|&k| joins(&posts[*rows.last().unwrap()], &posts[k])) {
        rows.push(k);
    }
    Some(rows)
}

/// "spawned an agent", "spawned two agents" … "spawned nine agents", "spawned 10 agents"
pub fn spawned_words(n: usize) -> String {
    const WORDS: [&str; 8] = ["two", "three", "four", "five", "six", "seven", "eight", "nine"];
    match n {
        0 | 1 => "spawned an agent".into(),
        2..=9 => format!("spawned {} agents", WORDS[n - 2]),
        _ => format!("spawned {n} agents"),
    }
}

/// "1 reply", "4 replies"; none at 0
pub fn replies_words(n: u32) -> Option<String> {
    match n {
        0 => None,
        1 => Some("1 reply".into()),
        n => Some(format!("{n} replies")),
    }
}

/// How a state's dot looks
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dot {
    Solid,
    /// solid, its opacity breathing (still with Reduce Motion)
    Pulse,
    /// a 2 pt ring, empty
    Ring,
    None,
}

/// What a spawn's state says, one look everywhere: its words, its dot, its colour, and whether its words are semibold.
/// A ready spawn says its agent's live state; one from before `live` (or not ready) its state alone, as before.
pub fn live_look(s: &Spawn, p: &Palette) -> (&'static str, Dot, Rgba, bool) {
    match (s.state.to_i32(), s.live.to_i32()) {
        (2, 1) => ("Working", Dot::Pulse, p.accent, true),
        (2, 2) => ("Needs you", Dot::Solid, p.alert, true),
        (2, 3) => ("Idle", Dot::Ring, p.done, true),
        (2, 4) => ("Online", Dot::Solid, p.done, true),
        (2, 5) => ("Offline", Dot::Ring, p.dim, true),
        (2, _) => ("Ready", Dot::Solid, p.done, true),
        (3, _) => ("Couldn't start", Dot::Solid, p.alert, true),
        (4, _) => ("Despawned", Dot::None, p.dim, false),
        (5, _) => ("Waiting for its setup", Dot::Solid, p.alert, true),
        _ => ("Spawning…", Dot::Pulse, p.accent, true),
    }
}

/// The dot and the word, 8 pt and 13 pt
pub fn live_view(s: &Spawn, key: &str, p: &Palette, still: bool) -> AnyElement {
    let (words, dot, color, strong) = live_look(s, p);
    let size = pt(Parts::DOT);
    let mark = match dot {
        Dot::None => None,
        Dot::Ring => Some(div().size(size).rounded_full().border(pt(2.)).border_color(color).into_any_element()),
        Dot::Solid => Some(div().size(size).rounded_full().bg(color).into_any_element()),
        Dot::Pulse if still => Some(div().size(size).rounded_full().bg(color).into_any_element()),
        Dot::Pulse => Some(
            div()
                .size(size)
                .rounded_full()
                .bg(color)
                .with_animation(
                    SharedString::from(format!("{key}-pulse")),
                    Animation::new(std::time::Duration::from_millis(1400)).repeat().with_easing(gpui::pulsating_between(0.35, 1.)),
                    |d, t| d.opacity(t),
                )
                .into_any_element(),
        ),
    };
    div()
        .debug_selector(|| format!("roster-live {key}"))
        .flex()
        .flex_none()
        .items_center()
        .gap(pt(6.))
        .typed(TypeStyle::Callout, p)
        .font_weight(if strong { FontWeight::SEMIBOLD } else { FontWeight::NORMAL })
        .text_color(color)
        .children(mark)
        .child(words)
        .into_any_element()
}

/// "Claude Code · mac-m4 · ~/folder", the parts it has
fn where_of(s: &Spawn, on: &str) -> String {
    let kind = s.label.clone().or(s.harness.clone()).filter(|k| !k.is_empty());
    let machine = s.machine.as_option().map(|m| m.name.clone()).filter(|m| !m.is_empty());
    let folder = s.folder.clone().filter(|f| !f.is_empty());
    match (kind, machine) {
        (Some(k), Some(m)) => [Some(format!("{k}{on}{m}")), folder].into_iter().flatten().collect::<Vec<_>>().join(" · "),
        (k, m) => [k, m, folder].into_iter().flatten().collect::<Vec<_>>().join(" · "),
    }
}

/// The line under the header, when every agent shares it: "Claude Code on mac-m4 · ~/agents/sgtm-198"
pub fn shared_where(rows: &[Row]) -> Option<String> {
    let first = where_of(&rows.first()?.spawn, " on ");
    (!first.is_empty() && rows.iter().all(|r| where_of(&r.spawn, " on ") == first)).then_some(first)
}

/// The lines of its task shown before "Full task", in an agent's thread
pub const TASK_LINES: usize = 3;

/// An agent's thread's first post, its spawn (spec §2): under "gtm spawned @gtmcontent", where it runs ("Claude Code ·
/// mac-m4 · ~/agents/sgtm-198"), then its task in 3 lines and "Full task", which shows all of it as markdown.
pub fn thread_root(s: &Spawn, post: &str, ctx: &std::rc::Rc<PostCtx>, index: usize, p: &Palette) -> AnyElement {
    let task = s.task.clone().filter(|t| !t.trim().is_empty());
    let open_id = format!("{post}-task-open");
    let open = ctx.state.borrow().expanded.contains(&open_id);
    let where_ = Some(where_of(s, " · ")).filter(|w| !w.is_empty());
    let toggle = task.as_ref().map(|_| {
        let c2 = ctx.clone();
        div().flex().child(
            div()
                .id(SharedString::from(format!("{post}-task-fold")))
                .typed(TypeStyle::Footnote, p)
                .text_color(p.accent)
                .cursor_pointer()
                .child(if open { "Hide task" } else { "Full task" })
                .on_click(move |_, _, cx| {
                    {
                        let mut st = c2.state.borrow_mut();
                        if !st.expanded.remove(&open_id) {
                            st.expanded.insert(open_id.clone());
                        }
                    }
                    (c2.refresh)(index, cx);
                }),
        )
    });
    let words = task.map(|t| {
        if open {
            crate::text::markdown_at(&t, &[], p, ctx, post, 0, None, None)
        } else {
            // its words run on, in 3 lines: what it's asked at a glance
            let flat = t.split_whitespace().collect::<Vec<_>>().join(" ");
            div()
                .debug_selector(|| format!("spawn-root-task {post}"))
                .line_clamp(TASK_LINES)
                .child(crate::text::rich(SharedString::from(format!("{post}-task")), &crate::md::inline(&flat), &crate::text::Base::new(p), p, ctx, None))
                .into_any_element()
        }
    });
    div()
        .debug_selector(|| format!("spawn-root {post}"))
        .flex()
        .flex_col()
        .gap(pt(Space::XS))
        .max_w(pt(640.))
        .when_some(where_, |d, w| d.child(div().typed(TypeStyle::Footnote, p).text_color(p.dim).child(w)))
        .children(words)
        .children(toggle)
        .into_any_element()
}

/// The rows shown, and the page: folded, the first 3; unfolded, page `page` of 10
pub fn shown(n: usize, open: bool, page: usize) -> std::ops::Range<usize> {
    shown_in(n, open, page, FEW, PAGE)
}

/// `shown` with its own sizes: folded, the first `few`; unfolded, page `page` of `per` (a List block's `limit` and
/// `page`, EXT-231)
pub fn shown_in(n: usize, open: bool, page: usize, few: usize, per: usize) -> std::ops::Range<usize> {
    let per = per.max(1);
    if !open {
        return 0..n.min(few);
    }
    let page = page.min(n.saturating_sub(1) / per);
    page * per..((page + 1) * per).min(n)
}

/// The keys `UiState` keeps a roster's fold and page under
pub fn open_key(key: &str) -> String {
    format!("{key}-roster")
}

/// Unfold and turn to the page that shows `row`, if it's hidden now (the keys moved onto it). True: it changed.
pub fn reveal(ctx: &PostCtx, key: &str, n: usize, row: usize) -> bool {
    let mut s = ctx.state.borrow_mut();
    let open = s.expanded.contains(&open_key(key));
    let page = s.roster_page.get(key).copied().unwrap_or(0);
    if shown(n, open, page).contains(&row) {
        return false;
    }
    s.expanded.insert(open_key(key));
    s.roster_page.insert(key.to_string(), row / PAGE);
    true
}

/// What VoiceOver says of a row: "gtmcontent, Working, 4 replies"
pub fn row_label(handle: &str, row: &Row, p: &Palette) -> String {
    let (words, ..) = live_look(&row.spawn, p);
    [Some(handle.to_string()), Some(words.to_string()), replies_words(row.replies)].into_iter().flatten().collect::<Vec<_>>().join(", ")
}

/// The roster itself, under its post's author line
pub fn view(r: &Roster, ctx: &std::rc::Rc<PostCtx>, index: usize, p: &Palette, still: bool) -> AnyElement {
    let n = r.rows.len();
    let (open, page) = {
        let s = ctx.state.borrow();
        (s.expanded.contains(&open_key(&r.key)), s.roster_page.get(&r.key).copied().unwrap_or(0))
    };
    let range = shown(n, open, page);
    let shared = shared_where(&r.rows);
    let head = shared.clone().map(|w| {
        div().px(pt(Space::L)).py(pt(Space::S)).bg(alpha(p.text, 0.04)).typed(TypeStyle::Footnote, p).text_color(p.dim).child(w)
    });
    let rows = range.map(|i| {
        let row = &r.rows[i];
        let agent = row.spawn.agent.as_option();
        let handle = agent.map(|a| ctx.member_handle(&a.id, &a.name)).unwrap_or_default();
        let name = agent.map(|a| ctx.member_name(&a.id, &handle)).unwrap_or_else(|| handle.clone());
        let despawned = row.spawn.state.to_i32() == 4;
        let second = if shared.is_some() {
            row.spawn.task.clone().and_then(|t| t.lines().find(|l| !l.trim().is_empty()).map(|l| l.trim().to_string()))
        } else {
            Some(where_of(&row.spawn, " · ")).filter(|w| !w.is_empty())
        };
        let (c2, post) = (ctx.clone(), row.post.clone());
        div()
            .id(SharedString::from(format!("{}-row", row.post)))
            .debug_selector(|| format!("roster-row {}", row.post))
            .flex()
            .items_center()
            .gap(pt(Space::M))
            .min_h(pt(44.))
            .px(pt(Space::L))
            .py(pt(6.))
            .border_t_1()
            .border_color(p.edge)
            .cursor_pointer()
            .when(r.current == Some(i), |d| d.bg(alpha(p.accent, 0.09)))
            .hover(|d| d.bg(alpha(p.text, 0.04)))
            .child(crate::post::face(&handle, &name, true, 28., p).when(despawned, |d| d.opacity(0.5)))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    // its handle keeps room for a few letters and its "…"; the state and replies give way first
                    .min_w(pt(HANDLE_LEAST))
                    .typed(TypeStyle::Body, p)
                    .when(despawned, |d| d.text_color(p.dim))
                    .child(div().font_weight(FontWeight::SEMIBOLD).truncate().child(format!("@{handle}")))
                    .when_some(second, |d, s| d.child(div().typed(TypeStyle::Footnote, p).text_color(p.dim).truncate().child(s))),
            )
            // the state and replies in their columns; at the largest text, where they'd squeeze the handle, the replies
            // go under the state
            .child(
                div()
                    .debug_selector(|| format!("roster-trail {}", row.post))
                    .flex()
                    .flex_wrap()
                    .justify_end()
                    .items_center()
                    .gap_x(pt(Space::M))
                    .child(div().flex_none().min_w(pt(108.)).child(live_view(&row.spawn, &row.post, p, still)))
                    .child(
                        div()
                            .flex_none()
                            .w(pt(84.))
                            .flex()
                            .justify_end()
                            // grey, as the iPhone's: the accent is Working's
                            .typed(TypeStyle::Callout, p)
                            .text_color(p.dim)
                            .children(replies_words(row.replies)),
                    ),
            )
            .on_click(move |_, _, cx| c2.emit(PostEvent::OpenSide(post.clone()), cx))
    });
    let foot = pager(&r.key, n, FEW, PAGE, ctx, index, p);
    div()
        .debug_selector(|| format!("roster {}", r.key))
        .mt(pt(Space::XS))
        .max_w(pt(640.))
        .flex()
        .flex_col()
        .overflow_hidden()
        .rounded(pt(Radius::CARD))
        .border_1()
        .border_color(p.edge)
        // the band's top edge is the box's own: the first row's line only under a band
        .children(head)
        .children(rows.enumerate().map(|(k, row)| row.when(k == 0 && shared.is_none(), |d| d.border_t_0())))
        .children(foot)
        .into_any_element()
}

/// The foot under rows that fold: "Show N more" while folded; unfolded, "11–20 of 24", "‹ Previous 10", "Next 10 ›"
/// and "Show fewer". Its fold and page live in `UiState` under `key` (`open_key`, `roster_page`). None: `n` fits in
/// `few`. A roster's (3, then pages of 10) and a List block's with `limit` and `page` (EXT-231) are this one.
pub fn pager(key: &str, n: usize, few: usize, per: usize, ctx: &std::rc::Rc<PostCtx>, index: usize, p: &Palette) -> Option<AnyElement> {
    if n <= few {
        return None;
    }
    let per = per.max(1);
    let (open, page) = {
        let s = ctx.state.borrow();
        (s.expanded.contains(&open_key(key)), s.roster_page.get(key).copied().unwrap_or(0))
    };
    let range = shown_in(n, open, page, few, per);
    let button = |id: &str, words: String, on: bool, act: Box<dyn Fn(&mut crate::ctx::UiState)>| {
        let what = format!("pager-{id} {key}");
        let (c2, id) = (ctx.clone(), SharedString::from(format!("{key}-{id}")));
        div()
            .id(id)
            .debug_selector(move || what)
            .flex()
            .items_center()
            .min_h(pt(Parts::HOVER_TARGET))
            .px(pt(Space::S))
            .when(on, |d| d.text_color(p.accent).font_weight(FontWeight::SEMIBOLD).cursor_pointer())
            .when(!on, |d| d.text_color(p.dim))
            .child(words)
            .when(on, move |d| {
                d.on_click(move |_, _, cx| {
                    act(&mut c2.state.borrow_mut());
                    (c2.refresh)(index, cx);
                })
            })
    };
    let (key, last) = (key.to_string(), n.saturating_sub(1) / per);
    let page = page.min(last);
    let (k1, k2, k3, k4) = (key.clone(), key.clone(), key.clone(), key.clone());
    let foot = div().flex().flex_wrap().items_center().gap_x(pt(Space::M)).px(pt(Space::S)).py(pt(Space::XS)).border_t_1().border_color(p.edge).typed(TypeStyle::Callout, p);
    if !open {
        return Some(
            foot.child(button(
                "more",
                format!("Show {} more", n - few),
                true,
                Box::new(move |s| {
                    s.expanded.insert(open_key(&k1));
                    s.roster_page.insert(k1.clone(), 0);
                }),
            ))
            .into_any_element(),
        );
    }
    let pages = if n > per { format!("{}–{} of {n}", range.start + 1, range.end) } else { format!("All {n}") };
    Some(
        foot.child(div().px(pt(Space::S)).text_color(p.dim).child(pages))
            .when(n > per, |d| {
                d.child(button("previous", format!("‹ Previous {per}"), page > 0, Box::new(move |s| {
                    s.roster_page.insert(k2.clone(), page.saturating_sub(1));
                })))
                .child(button("next", format!("Next {per} ›"), page < last, Box::new(move |s| {
                    s.roster_page.insert(k3.clone(), (page + 1).min(last));
                })))
            })
            .child(div().flex_1())
            .child(button("fewer", "Show fewer".into(), true, Box::new(move |s| {
                s.expanded.remove(&open_key(&k4));
            })))
            .into_any_element(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn post(id: &str, author: &str, at: &str, spawn: bool, thread: Option<&str>) -> Post {
        let block = if spawn { json!({"id": "b", "spawn": {"agent": {"id": "m", "name": id}, "state": "STATE_READY"}}) } else { json!({"id": "b", "text": {"markdown": "hi"}}) };
        let mut p = json!({"id": id, "author": {"id": author, "name": author}, "createdAt": at, "blocks": [block]});
        if let Some(t) = thread {
            p["inThread"] = json!({"id": t});
        }
        serde_json::from_value(p).unwrap()
    }

    #[test]
    fn a_run_is_one_authors_spawns_ten_minutes_apart_with_nothing_between() {
        let posts = vec![
            post("p0", "james", "2026-12-21T01:59:00Z", false, None),
            post("p1", "gtm", "2026-12-21T02:00:00Z", true, None),
            post("p2", "gtm", "2026-12-21T02:09:00Z", true, None),
            // a reply shown in the channel too doesn't break it
            post("r", "james", "2026-12-21T02:10:00Z", false, Some("p1")),
            post("p3", "gtm", "2026-12-21T02:18:00Z", true, None),
            // 11 minutes later: a new run
            post("p4", "gtm", "2026-12-21T02:29:00Z", true, None),
            // another author: a new run
            post("p5", "loupe", "2026-12-21T02:30:00Z", true, None),
            post("p6", "james", "2026-12-21T02:31:00Z", false, None),
            post("p7", "loupe", "2026-12-21T02:32:00Z", true, None),
        ];
        assert_eq!(run_of(&posts, 0), None, "not a spawn");
        assert_eq!(run_of(&posts, 1), Some(vec![1, 2, 4]));
        assert_eq!(run_of(&posts, 4), Some(vec![1, 2, 4]), "from any of its posts");
        assert_eq!(run_of(&posts, 3), None, "a reply");
        assert_eq!(run_of(&posts, 5), Some(vec![5]), "over 10 minutes: alone");
        assert_eq!(run_of(&posts, 6), Some(vec![6]), "another author");
        assert_eq!(run_of(&posts, 8), Some(vec![8]), "a post between");
    }

    #[test]
    fn words() {
        assert_eq!(spawned_words(1), "spawned an agent");
        assert_eq!(spawned_words(2), "spawned two agents");
        assert_eq!(spawned_words(9), "spawned nine agents");
        assert_eq!(spawned_words(24), "spawned 24 agents");
        assert_eq!(replies_words(0), None);
        assert_eq!(replies_words(1).as_deref(), Some("1 reply"));
        assert_eq!(replies_words(4).as_deref(), Some("4 replies"));
    }

    #[test]
    fn three_then_pages_of_ten() {
        assert_eq!(shown(24, false, 0), 0..3);
        assert_eq!(shown(2, false, 0), 0..2);
        assert_eq!(shown(24, true, 0), 0..10);
        assert_eq!(shown(24, true, 2), 20..24);
        assert_eq!(shown(24, true, 9), 20..24, "past the last page: the last");
        assert_eq!(shown(6, true, 0), 0..6);
    }

    /// EXT-231: a List block's `limit` and `page` through the same maths
    #[test]
    fn its_own_sizes_fold_then_page() {
        assert_eq!(shown_in(24, false, 0, 3, 10), 0..3);
        assert_eq!(shown_in(24, true, 0, 3, 10), 0..10);
        assert_eq!(shown_in(24, true, 1, 3, 10), 10..20);
        assert_eq!(shown_in(24, true, 2, 3, 10), 20..24);
        assert_eq!(shown_in(24, true, 7, 3, 10), 20..24, "past the last page: the last");
        assert_eq!(shown_in(20, true, 2, 3, 10), 10..20, "exactly two pages: no empty third");
        assert_eq!(shown_in(2, false, 0, 3, 10), 0..2, "fewer than the limit");
        assert_eq!(shown_in(0, true, 0, 3, 10), 0..0);
        assert_eq!(shown_in(12, true, 1, 5, 4), 4..8, "other sizes");
        assert_eq!(shown_in(5, true, 2, 3, 0), 2..3, "a page of 0 is a page of 1");
        assert_eq!(shown(24, true, 1), shown_in(24, true, 1, FEW, PAGE), "the roster's is the same");
    }

    #[test]
    fn the_live_state_when_ready_else_the_state() {
        let p = next_theme::theme::all().remove(0);
        let s = |state: &str, live: Option<&str>| {
            let mut v = json!({"state": state});
            if let Some(l) = live {
                v["live"] = json!(l);
            }
            serde_json::from_value::<Spawn>(v).unwrap()
        };
        assert_eq!(live_look(&s("STATE_READY", Some("LIVE_WORKING")), &p).0, "Working");
        assert_eq!(live_look(&s("STATE_READY", Some("LIVE_NEEDS_YOU")), &p).1, Dot::Solid);
        assert_eq!(live_look(&s("STATE_READY", Some("LIVE_IDLE")), &p).1, Dot::Ring);
        assert_eq!(live_look(&s("STATE_READY", None), &p).0, "Ready", "an older post: its state alone");
        assert_eq!(live_look(&s("STATE_DESPAWNED", None), &p), ("Despawned", Dot::None, p.dim, false));
    }
}
