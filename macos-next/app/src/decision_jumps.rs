//! VEL-156: a decision clicked from Today lands on its post, as the Swift app's Today does (TodayView.follow, then
//! ThreadView's notHere): a Waiting on you card whose post is in a side thread opens that side thread at it, with the
//! keys on it; one in the main stream is selected there; one core can't place opens its thread and the status line
//! says why. Needs you's and Asked's rings open their panels (openList), whose rows open at their posts, a side
//! thread's included. The card dropped a side thread's post and opened the thread at its end; the rings opened a
//! list of threads, whose rows carry no post.
//!
//! A child module of root.rs, so it reaches the window's own fields.

use gpui::{Entity, TestAppContext, VisualTestContext};
use next_board::Board as _;

use next_board::notify::{Open, Tone};

use super::notify::RowItem;
use super::panels::Panel;
use super::*;

/// The window on `board`, at Today (where it opens), the window's handle with the keys.
fn today(board: SharedBoard, cx: &mut TestAppContext) -> (Entity<Root>, &mut VisualTestContext) {
    cx.update(|cx| {
        next_theme::install(cx, "day");
        next_ui::text_input::bind_keys(cx);
    });
    let (root, cx) = cx.add_window_view(|window, cx| {
        next_ui::a11y::attach_untethered(window, cx, "Pointman Next");
        Root::new(board, Settings::default(), window, cx)
    });
    cx.update(|window, cx| {
        a11y::add_screen(cx, &root);
        window.focus(&root.read(cx).focus);
        window.draw(cx).clear();
    });
    assert_eq!(root.read_with(cx, |r, _| r.place.clone()), Place::Today);
    (root, cx)
}

/// Waiting on you's threads, as Today's cards are.
fn cards(root: &Entity<Root>, cx: &mut VisualTestContext) -> Vec<String> {
    root.read_with(cx, |r, _| r.items.iter().filter_map(|i| i.thread.clone()).collect())
}

/// A card's link as core writes it (today.py's needs_you): its thread and its post, by number.
fn card_link(thread: &str, post: &str) -> String {
    format!("messageboard://thread/{}?post={}", thread.trim_start_matches("thr_"), post.trim_start_matches("post_"))
}

/// A Today card clicked (TodayEvent::Open, as the card's click sends it), then a frame drawn.
fn click_card(root: &Entity<Root>, cx: &mut VisualTestContext, link: &str) {
    let link = link.to_string();
    root.update_in(cx, |r, window, cx| r.today_event(&next_today::TodayEvent::Open(link), window, cx));
    // a side thread opens as the frame draws (side_wanted); the next draws it with its post selected
    for _ in 0..2 {
        cx.update(|window, cx| window.draw(cx).clear());
    }
}

/// Every side thread open in the window: its root, and the post selected in it.
fn sides(root: &Entity<Root>, cx: &mut VisualTestContext) -> Vec<(String, Option<String>)> {
    root.read_with(cx, |r, cx| {
        let held = r.panels.held.values().filter_map(|p| match p {
            Panel::Side(s) => Some(s),
            _ => None,
        });
        r.panels
            .inside
            .values()
            .chain(held)
            .map(|s| {
                let v = s.posts.read(cx);
                (s.root.clone(), v.selected().map(|i| v.posts()[i].id.clone()))
            })
            .collect()
    })
}

/// Whether the keys are in the posts of the side thread under `root` (the post selected there is theirs): it's the
/// keyed side thread, and its posts have the focus.
fn keys_in_side(root: &Entity<Root>, cx: &mut VisualTestContext, side_root: &str) -> bool {
    let keyed = root.read_with(cx, |r, _| r.keyed_side().map(|(_, s)| s.root.clone()));
    assert_eq!(keyed.as_deref(), Some(side_root), "the keyed side thread");
    cx.update(|window, cx| {
        let r = root.read(cx);
        let held = r.panels.held.values().filter_map(|p| match p {
            Panel::Side(s) => Some(s),
            _ => None,
        });
        r.panels.inside.values().chain(held).any(|s| s.root == side_root && s.posts.focus_handle(cx).is_focused(window))
    })
}

/// A Waiting on you card whose decision is in a side thread opens its thread with that side thread open at the
/// decision, the decision selected and the keys on it, and Today stays; nothing is said. It opened the thread alone.
#[gpui::test]
fn a_cards_decision_in_a_side_thread_opens_the_side_thread_at_it(cx: &mut TestAppContext) {
    let (mut thread, mut side_root, mut ask) = (String::new(), String::new(), String::new());
    let board = next_board::fixture_with(|b| {
        thread = b.needs_you()[0].id.clone();
        side_root = b.posts(&thread)[0].id.clone();
        b.add_side(&thread, &side_root, 2, "velocity", |i| format!("reply {i}"));
        ask = b.add_side_ask(&thread, &side_root, "loupe", "Which build goes on the m4?", &["This one", "Wait"]);
    });
    let (root, cx) = today(board, cx);
    assert_eq!(cards(&root, cx).first(), Some(&thread), "its card is Waiting on you's first");
    assert!(root.read_with(cx, |r, _| r.board.borrow().posts(&thread).iter().all(|p| p.id != ask)), "not in the main stream");
    click_card(&root, cx, &card_link(&thread, &ask));
    root.read_with(cx, |r, _| {
        assert_eq!(r.place, Place::Today, "Today stays");
        assert_eq!(r.current_thread().as_deref(), Some(thread.as_str()), "the card's thread beside it");
        assert_eq!(r.status, "", "nothing to say");
        assert_eq!(r.area, Area::Thread);
    });
    assert_eq!(sides(&root, cx), [(side_root.clone(), Some(ask.clone()))], "its side thread, at the decision");
    assert!(keys_in_side(&root, cx, &side_root), "the keys on it, in the side thread's posts");
}

/// The same from a card whose thread isn't open yet (Waiting on you's second: Today opens its first as it starts, and
/// reading it takes it out of Waiting on you): its thread opens in place of the open one, with the side thread at the
/// decision and the keys on it, and Today stays.
#[gpui::test]
fn a_card_for_a_thread_not_open_yet_opens_it_at_its_side_threads_decision(cx: &mut TestAppContext) {
    let (mut thread, mut side_root, mut ask) = (String::new(), String::new(), String::new());
    let board = next_board::fixture_with(|b| {
        thread = b.needs_you()[1].id.clone();
        side_root = b.posts(&thread)[0].id.clone();
        b.add_side(&thread, &side_root, 2, "velocity", |i| format!("reply {i}"));
        ask = b.add_side_ask(&thread, &side_root, "loupe", "Which build goes on the m4?", &["This one", "Wait"]);
    });
    let (root, cx) = today(board, cx);
    let first = cards(&root, cx)[0].clone();
    assert_ne!(first, thread, "a card after the first");
    assert!(cards(&root, cx).contains(&thread), "its card is on Today");
    assert_eq!(root.read_with(cx, |r, _| r.current_thread()), Some(first), "the first card's thread is the open one");
    click_card(&root, cx, &card_link(&thread, &ask));
    root.read_with(cx, |r, _| {
        assert_eq!(r.place, Place::Today, "Today stays");
        assert_eq!(r.current_thread().as_deref(), Some(thread.as_str()), "the card's thread beside it, in place of the first's");
        assert_eq!(r.status, "", "nothing to say");
        assert_eq!(r.area, Area::Thread);
    });
    assert_eq!(sides(&root, cx), [(side_root.clone(), Some(ask.clone()))], "its side thread, at the decision");
    assert!(keys_in_side(&root, cx, &side_root), "the keys on it, in the side thread's posts");
}

/// A card whose decision is in the main stream: its thread open with the decision selected, the keys on it, and no
/// side thread. A post not yet in the thread's posts (a live board still reading them) waits for them, then lands.
#[gpui::test]
fn a_cards_decision_in_the_main_stream_is_selected_there(cx: &mut TestAppContext) {
    let (root, cx) = today(next_board::fixture(), cx);
    // a card's thread with posts to land among, the second's when it has (the first is open already: Today opens it)
    let all = cards(&root, cx);
    let thread = root
        .read_with(cx, |r, _| all.iter().skip(1).chain(all.first()).find(|t| r.board.borrow().posts(t).len() >= 2).cloned())
        .expect("a card's thread with two posts or more");
    let posts = root.read_with(cx, |r, _| r.board.borrow().posts(&thread));
    // not its newest, where the thread opens by itself
    let (ix, post) = (0usize, posts[0].id.clone());
    click_card(&root, cx, &card_link(&thread, &post));
    root.read_with(cx, |r, _| {
        assert_eq!(r.place, Place::Today, "Today stays");
        assert_eq!(r.current_thread().as_deref(), Some(thread.as_str()));
        assert_eq!((r.post_ix, r.area), (Some(ix), Area::Thread), "the decision selected, the keys in the posts");
        assert_eq!(r.status, "");
    });
    let view = root.read_with(cx, |r, _| r.posts_view.clone()).expect("the posts view");
    assert_eq!(view.read_with(cx, |v, _| v.selected()), Some(ix), "selected in the posts view");
    assert!(sides(&root, cx).is_empty(), "no side thread");
}

/// A card's post core can't place (deleted, or not yours to see): its thread still opens, Today stays, and the status
/// line says why in the Mac app's words. A miss was silent.
#[gpui::test]
fn a_cards_post_core_cant_place_opens_its_thread_and_says_why(cx: &mut TestAppContext) {
    // post_5401: the fixture's gone post (add_jump_threads), as GetPost refusing it leaves a live board
    let board = next_board::fixture_with(|b| b.add_jump_threads());
    let (root, cx) = today(board, cx);
    let thread = cards(&root, cx)[0].clone();
    click_card(&root, cx, &card_link(&thread, "post_5401"));
    root.read_with(cx, |r, _| {
        assert_eq!(r.place, Place::Today, "Today stays");
        assert_eq!(r.current_thread().as_deref(), Some(thread.as_str()), "its thread open");
        assert_eq!(r.status, "Post 5401 isn't there: it was deleted, or isn't yours to see");
        assert!(r.pending_link.is_none(), "not waiting on it");
    });
    // one core never says anything of (a live board's GetPost that doesn't answer): it waits, then says so, of the post
    // in this thread, not of the thread that's open
    click_card(&root, cx, &card_link(&thread, "post_1"));
    assert!(root.read_with(cx, |r, _| r.pending_link.is_some()), "waiting for core");
    root.update(cx, |r, cx| {
        r.pending_link.as_mut().unwrap().1 -= PENDING_LINK + std::time::Duration::from_millis(1);
        r.sync_board(cx);
    });
    root.read_with(cx, |r, _| {
        assert_eq!(r.status, "Couldn't find post 1 in this thread");
        assert_eq!(r.current_thread().as_deref(), Some(thread.as_str()), "its thread still open");
    });
}

/// Needs you's ring opens the Needs you panel (Swift's openList(.needsYou)), and Asked's the Inbox, Today staying in the
/// middle column; a decision's row there in a side thread opens that side thread at it. They opened a list of threads
/// in the middle column, whose rows opened each thread at its end.
#[gpui::test]
fn the_rings_open_their_panels_whose_rows_open_at_the_post(cx: &mut TestAppContext) {
    let (mut thread, mut side_root, mut ask) = (String::new(), String::new(), String::new());
    let board = next_board::fixture_with(|b| {
        thread = b.needs_you()[0].id.clone();
        side_root = b.posts(&thread)[0].id.clone();
        ask = b.add_side_ask(&thread, &side_root, "loupe", "Which build goes on the m4?", &["This one", "Wait"]);
    });
    let (root, cx) = today(board, cx);
    let shown = |root: &Entity<Root>, cx: &mut VisualTestContext| {
        root.read_with(cx, |r, _| {
            let mut kinds: Vec<&str> = r
                .panels
                .held
                .values()
                .filter_map(|p| match p {
                    Panel::NeedsYou => Some("needs you"),
                    Panel::Inbox => Some("inbox"),
                    _ => None,
                })
                .collect();
            kinds.sort();
            kinds.into_iter().map(String::from).collect::<Vec<_>>()
        })
    };
    click_card(&root, cx, "messageboard://inbox");
    assert_eq!(root.read_with(cx, |r, _| r.place.clone()), Place::Today, "Today stays");
    assert_eq!(shown(&root, cx), ["needs you"], "Needs you's ring: its panel");
    click_card(&root, cx, "messageboard://asked");
    assert_eq!(shown(&root, cx), ["inbox", "needs you"], "Asked's: the Inbox's");
    assert_eq!(root.read_with(cx, |r, _| r.place.clone()), Place::Today);
    // the decision's row, as Needs you draws one for it (notify.rs's PanelRow::of): its post and its side thread
    let row = RowItem {
        id: ask.clone(),
        open: Open::Post { thread: thread.clone(), post: ask.clone(), side_of: Some(side_root.clone()) },
        label: "Decision".into(),
        symbol: "questionmark.circle",
        tone: Tone::NeedsYou,
        record: None,
    };
    root.update(cx, |r, cx| r.open_row_item(&row, cx));
    for _ in 0..2 {
        cx.update(|window, cx| window.draw(cx).clear());
    }
    assert_eq!(root.read_with(cx, |r, _| r.current_thread()).as_deref(), Some(thread.as_str()));
    assert_eq!(sides(&root, cx), [(side_root.clone(), Some(ask))], "its side thread, at the decision");
    assert!(keys_in_side(&root, cx, &side_root), "the keys on it");
    assert_eq!(root.read_with(cx, |r, _| r.status.clone()), "");
}
