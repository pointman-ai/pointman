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

use std::cell::RefCell;
use std::rc::Rc;

use next_board::FixtureBoard;

/// The window on `board` with Today's panel open (VEL-208), and the key monitor the app's window has (`monitor_keys`, as
/// main.rs installs it): without it a typed key never reaches the window's own keys.
fn today(board: SharedBoard, cx: &mut TestAppContext) -> (Entity<Root>, &mut VisualTestContext) {
    cx.update(|cx| {
        next_theme::install(cx, "day");
        next_ui::text_input::bind_keys(cx);
    });
    let (root, cx) = cx.add_window_view(|window, cx| {
        next_ui::a11y::attach_untethered(window, cx, next_ui::APP_NAME);
        Root::new(board, Settings::default(), window, cx)
    });
    cx.update(|window, cx| {
        a11y::add_screen(cx, &root);
        window.focus(&root.read(cx).focus);
        crate::monitor_keys(root.clone(), window.window_handle().window_id(), cx).detach();
        window.draw(cx).clear();
    });
    root.update_in(cx, |r, window, cx| r.open_side_panel(crate::sidebar::SidePanel::Today, window, cx));
    cx.update(|window, cx| window.draw(cx).clear());
    assert!(root.read_with(cx, |r, _| r.today_tile().is_some()), "Today's panel");
    (root, cx)
}

/// Waiting on you's threads, as Today's cards are.
fn cards(root: &Entity<Root>, cx: &mut VisualTestContext) -> Vec<String> {
    root.read_with(cx, |r, _| r.board.borrow().needs_you().iter().map(|t| t.id.clone()).collect())
}

/// A card's link as core writes it (today.py's needs_you): its channel and its post, by number.
fn card_link(thread: &str, post: &str) -> String {
    format!("messageboard://channel/{}?post={}", thread.trim_start_matches("ch_"), post.trim_start_matches("post_"))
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
        assert!(r.today_tile().is_some(), "Today stays");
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
        assert!(r.today_tile().is_some(), "Today stays");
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
        assert!(r.today_tile().is_some(), "Today stays");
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
        assert!(r.today_tile().is_some(), "Today stays");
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
        assert_eq!(r.status, "Couldn't find post 1 in this channel");
        assert_eq!(r.current_thread().as_deref(), Some(thread.as_str()), "its thread still open");
    });
}

/// Needs you's ring opens the Needs you panel (Swift's openList(.needsYou)), and Asked's the Inbox, Today's panel
/// staying; a decision's row there in a side thread opens that side thread at it. They opened a list of threads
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
    assert!(root.read_with(cx, |r, _| r.today_tile().is_some()), "Today stays");
    assert_eq!(shown(&root, cx), ["needs you"], "Needs you's ring: its panel");
    click_card(&root, cx, "messageboard://asked");
    assert_eq!(shown(&root, cx), ["inbox", "needs you"], "Asked's: the Inbox's");
    assert!(root.read_with(cx, |r, _| r.today_tile().is_some()));
    // the decision's row, as Needs you draws one for it (notify.rs's PanelRow::of): its post and its side thread
    let row = RowItem {
        id: ask.clone(),
        open: Open::Post { thread: thread.clone(), post: ask.clone(), in_thread: Some(side_root.clone()) },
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

/// VEL-160: a decision stays waiting on you once its thread is read, as core keeps it (only answering it, or Done,
/// takes it off): its card on Today, its row in Needs you and the counts stay, and its card, clicked again after
/// another thread, goes the card's way, Today staying. They all went as its thread opened, so a read thread's card
/// went the link's way, which swaps Today for the thread's channel when the thread isn't the open one. Answered, they go.
#[gpui::test]
fn a_decision_stays_waiting_on_you_once_its_thread_is_read_until_its_answered(cx: &mut TestAppContext) {
    let (mut thread, mut ask) = (String::new(), String::new());
    let board = next_board::fixture_with(|b| {
        // Needs you's row is the DM's decision (notify_needs): Waiting on you's second card
        thread = b.needs_you()[1].id.clone();
        ask = b.add_ask(&thread, "loupe", "Which build goes on the m4 tonight?", &["This one", "Wait"]);
    });
    let before = board.borrow().counts();
    let (root, cx) = today(board, cx);
    let first = cards(&root, cx)[0].clone();
    // Today opened its first card's thread as it started, which read it: it's still waiting on you
    let waiting = |root: &Entity<Root>, cx: &mut VisualTestContext, t: &str| {
        root.read_with(cx, |r, _| r.board.borrow().needs_you().iter().any(|x| x.id == t))
    };
    assert!(waiting(&root, cx, &first), "the first card's thread, read as Today opened it, still waits on you");
    // its card: its thread opens at the decision, which reads it
    click_card(&root, cx, &card_link(&thread, &ask));
    assert_eq!(root.read_with(cx, |r, _| r.current_thread()).as_deref(), Some(thread.as_str()));
    root.read_with(cx, |r, _| {
        let b = r.board.borrow();
        let t = b.channel(&thread).expect("its channel");
        assert_eq!((t.unread, t.mentions), (0, 0), "read");
        let now = b.counts();
        assert_eq!((now.needs_you, now.today_waiting), (before.needs_you, before.today_waiting), "the counts waiting on you stay");
        assert!(b.needs_items().iter().any(|i| i.post == ask), "its row in Needs you stays");
    });
    assert!(waiting(&root, cx, &thread), "it still waits on you");
    // the window's lists drawn again from the board, as any change does: both cards stay
    root.update(cx, |r, cx| r.sync_board(cx));
    assert!(cards(&root, cx).contains(&thread) && cards(&root, cx).contains(&first), "both cards on Today");
    // another card, then this one again: the card's way, Today staying, at the decision
    click_card(&root, cx, &format!("messageboard://channel/{}", first.trim_start_matches("ch_")));
    assert_eq!(root.read_with(cx, |r, _| r.current_thread()).as_deref(), Some(first.as_str()));
    click_card(&root, cx, &card_link(&thread, &ask));
    root.read_with(cx, |r, _| {
        assert!(r.today_tile().is_some(), "Today stays");
        assert_eq!(r.current_thread().as_deref(), Some(thread.as_str()));
        let ix = r.board.borrow().posts(&thread).iter().position(|p| p.id == ask);
        assert_eq!((r.post_ix, r.area), (ix, Area::Thread), "the decision selected, the keys in the posts");
        assert_eq!(r.status, "");
    });
    // answered: off Needs you, its card, its row and one from the counts
    root.update(cx, |r, _| r.board.borrow_mut().answer_ask(&ask, Some(1), None)).expect("answered");
    root.update(cx, |r, cx| r.sync_board(cx));
    assert!(!waiting(&root, cx, &thread), "answered: no longer waiting on you");
    assert!(!cards(&root, cx).contains(&thread), "its card goes");
    root.read_with(cx, |r, _| {
        let b = r.board.borrow();
        assert!(b.needs_items().iter().all(|i| i.thread != thread), "its row goes");
        assert_eq!(b.counts().needs_you, before.needs_you - 1);
    });
}

// ---- VEL-170: a decision's options clicked when the board learned late who you are

/// The state of the decision `ask` in `thread` (its side thread under `side_root`, if it's in one), and its choice.
fn ask_state(fixture: &Rc<RefCell<FixtureBoard>>, thread: &str, side_root: Option<&str>, ask: &str) -> (i32, Option<i32>) {
    let b = fixture.borrow();
    let posts = match side_root {
        Some(r) => b.side_posts(thread, r),
        None => b.posts(thread),
    };
    let p = posts.into_iter().find(|p| p.id == ask).expect("the decision");
    let a = next_board::posts::ask_of(&p).expect("its ask").clone();
    (a.state.to_i32(), a.answer.as_option().and_then(|x| x.choice))
}

/// Its option `n` (from 0) clicked with the pointer where the card draws it (its ask is the post's second block), then
/// the frames after it drawn. Clicked only once two frames draw it in the same place, as a person clicks what's on the
/// screen: gpui keeps each frame's debug bounds from two frames back where a cached view isn't painted again, so one
/// read can be where the option was before the card changed (VEL-170: a click aimed at option 1 answered option 2 on
/// the Air). Panics: the option wasn't drawn, or it was still moving. Gives where it was clicked.
fn click_option(cx: &mut VisualTestContext, ask: &str, n: usize) -> gpui::Bounds<gpui::Pixels> {
    let sel: &'static str = Box::leak(format!("ask-button {ask}-b1-o{n}").into_boxed_str());
    let mut seen = Vec::new();
    for _ in 0..2 {
        cx.update(|window, cx| window.draw(cx).clear());
        seen.push(cx.debug_bounds(sel).unwrap_or_else(|| panic!("{sel}: drawn")));
    }
    assert_eq!(seen[0], seen[1], "{sel}: drawn in the same place on two frames");
    let at = seen[1].center();
    cx.simulate_click(at, gpui::Modifiers::none());
    cx.run_until_parked();
    for _ in 0..2 {
        cx.update(|window, cx| window.draw(cx).clear());
    }
    seen[1]
}

/// VEL-170 (James, thread 1018 [70067]: "I can't click on choice cards"): a board that hasn't learned who you are (its
/// first load failed while core answered 500: `me` and `me_id` empty) draws the decision as someone else's, and a click
/// sends nothing. Once a load gets through, the same card, still open, answers on a click, with no thread opened again:
/// the card reads who you are as it draws. Before, it kept the name from when the thread opened, and the board never
/// asked again (next-live's `me_again` now does).
#[gpui::test]
fn a_decisions_option_clicks_once_the_board_knows_who_you_are_in_the_main_stream(cx: &mut TestAppContext) {
    let fixture = Rc::new(RefCell::new(FixtureBoard::new()));
    let (thread, ask) = {
        let mut b = fixture.borrow_mut();
        b.me_unknown = true;
        let thread = b.needs_you()[0].id.clone();
        let ask = b.add_ask(&thread, "loupe", "Once SKILL-359 is checked, may I promote production?", &["Yes, promote when it's checked", "No, wait for me"]);
        (thread, ask)
    };
    let (root, cx) = today(fixture.clone(), cx);
    click_card(&root, cx, &card_link(&thread, &ask));
    assert_eq!(root.read_with(cx, |r, cx| r.posts_view.as_ref().and_then(|v| v.read(cx).selected().map(|i| v.read(cx).posts()[i].id.clone()))), Some(ask.clone()), "the decision, in the main stream");
    let before = click_option(cx, &ask, 0);
    assert_eq!(ask_state(&fixture, &thread, None, &ask), (1, None), "not known who you are: the click sends nothing");
    // a load gets through: the board's version moves, and the window's poll draws the posts again
    fixture.borrow_mut().learn_me();
    root.update(cx, |r, cx| r.sync_board(cx));
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear());
    let after = click_option(cx, &ask, 0);
    // once drawn, a card's options don't move: who you are arriving fills the card's held Other… line, it doesn't grow
    // the card (the Air's run: option 1 drawn 23px from where it was, under a click aimed at it)
    assert_eq!(before, after, "option 1 where it was drawn before the board knew who you are");
    assert_eq!(ask_state(&fixture, &thread, None, &ask), (2, Some(1)), "known now: the click answers it, with its first option");
}

/// The same in a side thread: the card opens its side thread at the decision (VEL-156), and its option answers on a
/// click once the board knows who you are, through the side thread's own handler (sides.rs).
#[gpui::test]
fn a_decisions_option_clicks_once_the_board_knows_who_you_are_in_a_side_thread(cx: &mut TestAppContext) {
    let fixture = Rc::new(RefCell::new(FixtureBoard::new()));
    let (thread, side_root, ask) = {
        let mut b = fixture.borrow_mut();
        b.me_unknown = true;
        let thread = b.needs_you()[0].id.clone();
        let side_root = b.posts(&thread)[0].id.clone();
        let ask = b.add_side_ask(&thread, &side_root, "loupe", "Once SKILL-359 is checked, may I promote production?", &["Yes, promote when it's checked", "No, wait for me"]);
        (thread, side_root, ask)
    };
    let (root, cx) = today(fixture.clone(), cx);
    click_card(&root, cx, &card_link(&thread, &ask));
    assert_eq!(sides(&root, cx), [(side_root.clone(), Some(ask.clone()))], "its side thread, at the decision");
    let before = click_option(cx, &ask, 1);
    assert_eq!(ask_state(&fixture, &thread, Some(&side_root), &ask), (1, None), "not known who you are: the click sends nothing");
    // a load gets through: the board's version moves, and the window's poll draws the posts again
    fixture.borrow_mut().learn_me();
    root.update(cx, |r, cx| r.sync_board(cx));
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear());
    let after = click_option(cx, &ask, 1);
    assert_eq!(before, after, "option 2 where it was drawn before the board knew who you are");
    assert_eq!(ask_state(&fixture, &thread, Some(&side_root), &ask), (2, Some(2)), "known now: the click answers it, with its second option");
}

// ---- VEL-158: a decision answered from the keyboard, in a thread and in a side thread

/// The option picked by key in `view`, if any.
fn picked(view: &Entity<next_posts::ThreadView>, cx: &mut VisualTestContext) -> Option<(String, i32)> {
    view.read_with(cx, |v, _| v.picked())
}

/// Keys typed, then the frames after them drawn.
fn keys(cx: &mut VisualTestContext, k: &str) {
    cx.simulate_keystrokes(k);
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear());
}

/// VEL-158 (loupe, thread 1018 [66372]: James's keyboard-only rule): with the keys on a decision's post in the thread,
/// its option's number picks it, drawn picked; Esc lets go; ↩ sends the pick as a click does. A number past its options
/// picks nothing, and in the reply box a number is typed, not picked.
#[gpui::test]
fn a_decisions_number_picks_and_return_sends_it_in_the_thread(cx: &mut TestAppContext) {
    let fixture = Rc::new(RefCell::new(FixtureBoard::new()));
    let (thread, ask) = {
        let mut b = fixture.borrow_mut();
        let thread = b.needs_you()[0].id.clone();
        let ask = b.add_ask(&thread, "loupe", "Once SKILL-359 is checked, may I promote production?", &["Yes, promote when it's checked", "No, wait for me"]);
        (thread, ask)
    };
    let (root, cx) = today(fixture.clone(), cx);
    click_card(&root, cx, &card_link(&thread, &ask));
    let view = root.read_with(cx, |r, _| r.posts_view.clone()).expect("the thread's posts");
    assert_eq!(view.read_with(cx, |v, _| v.selected().map(|i| v.posts()[i].id.clone())), Some(ask.clone()), "the decision selected");
    keys(cx, "3");
    assert_eq!(picked(&view, cx), None, "3: past its two options, nothing picked");
    keys(cx, "2");
    assert_eq!(picked(&view, cx), Some((ask.clone(), 2)), "2 picks its second option");
    assert_eq!(root.read_with(cx, |r, _| r.status.clone()), "Option 2 picked: ↩ to send it, ⎋ to let go");
    assert_eq!(ask_state(&fixture, &thread, None, &ask), (1, None), "picked, not sent");
    keys(cx, "escape");
    assert_eq!(picked(&view, cx), None, "Esc lets go");
    assert_eq!(ask_state(&fixture, &thread, None, &ask), (1, None), "nothing sent");
    keys(cx, "1");
    keys(cx, "enter");
    assert_eq!(ask_state(&fixture, &thread, None, &ask), (2, Some(1)), "↩ sends option 1, as its click does");
    // answered: a number is the posts' again, and in the reply box it's typed
    keys(cx, "i");
    keys(cx, "2");
    assert_eq!(picked(&view, cx), None);
    assert_eq!(root.read_with(cx, |r, cx| r.reply.read(cx).text(cx)), "2", "typed in the reply box");
}

/// The same in a side thread: the card opens it at the decision with the keys on it (VEL-156), and the number and ↩
/// answer it there.
#[gpui::test]
fn a_decisions_number_picks_and_return_sends_it_in_a_side_thread(cx: &mut TestAppContext) {
    let fixture = Rc::new(RefCell::new(FixtureBoard::new()));
    let (thread, side_root, ask) = {
        let mut b = fixture.borrow_mut();
        let thread = b.needs_you()[0].id.clone();
        let side_root = b.posts(&thread)[0].id.clone();
        let ask = b.add_side_ask(&thread, &side_root, "loupe", "Once SKILL-359 is checked, may I promote production?", &["Yes, promote when it's checked", "No, wait for me"]);
        (thread, side_root, ask)
    };
    let (root, cx) = today(fixture.clone(), cx);
    click_card(&root, cx, &card_link(&thread, &ask));
    assert!(keys_in_side(&root, cx, &side_root), "the keys in the side thread's posts");
    let view = root.read_with(cx, |r, _| {
        let held = r.panels.held.values().filter_map(|p| match p {
            Panel::Side(s) => Some(s),
            _ => None,
        });
        r.panels.inside.values().chain(held).find(|s| s.root == side_root).map(|s| s.posts.clone())
    });
    let view = view.expect("its side thread");
    keys(cx, "2");
    assert_eq!(picked(&view, cx), Some((ask.clone(), 2)), "2 picks its second option");
    assert_eq!(ask_state(&fixture, &thread, Some(&side_root), &ask), (1, None), "picked, not sent");
    keys(cx, "enter");
    assert_eq!(ask_state(&fixture, &thread, Some(&side_root), &ask), (2, Some(2)), "↩ sends it");
}

// ---- MB-944: a closed ask says why and when, and a tap that loses the race with its close says so on the card

/// Whether the card of `ask` (its ask in block `b`) draws `what` ("ask-refused", "ask-status").
fn drawn(cx: &mut VisualTestContext, what: &str, ask: &str, b: usize) -> bool {
    let sel: &'static str = Box::leak(format!("{what} {ask}-b{b}").into_boxed_str());
    cx.debug_bounds(sel).is_some()
}

/// MB-944 (James, Design Skill [70286]: "I clicked yes but then the choice disappeared immediately after, seeming to
/// be unselected"): loupe's Bash permission prompt [70277] closed (STATE_GONE) as he tapped Yes. Core turns the answer
/// down; the card now shows the prompt closed, "Closed: the request ended before an answer", and says in place that
/// the answer didn't go. Before, it went back to open Yes/No with the reason only on the status line.
#[gpui::test]
fn a_permission_prompt_that_closes_as_you_tap_says_so_on_its_card(cx: &mut TestAppContext) {
    let fixture = Rc::new(RefCell::new(FixtureBoard::new()));
    let (thread, ask) = {
        let mut b = fixture.borrow_mut();
        let thread = b.needs_you()[0].id.clone();
        let ask = b.add_permission_question(&thread, "loupe", "Bash command\n rm -f $S/$w/node_modules\n Do you want to proceed?", &["Yes", "No"]);
        b.closes_before_answer(&ask);
        (thread, ask)
    };
    let (root, cx) = today(fixture.clone(), cx);
    click_card(&root, cx, &card_link(&thread, &ask));
    assert!(!drawn(cx, "ask-refused", &ask, 0), "nothing turned down yet");
    // Yes, its first option, as James tapped it
    let at = cx.debug_bounds(Box::leak(format!("ask-button {ask}-b0-q0").into_boxed_str())).expect("Yes, drawn").center();
    cx.simulate_click(at, gpui::Modifiers::none());
    cx.run_until_parked();
    root.update(cx, |r, cx| r.sync_board(cx));
    for _ in 0..2 {
        cx.update(|window, cx| window.draw(cx).clear());
    }
    assert_eq!(ask_state(&fixture, &thread, None, &ask).0, 5, "closed as core has it: gone");
    assert_eq!(fixture.borrow().answer_refused(&ask).as_deref(), Some(next_board::posts::ANSWER_LATE));
    assert!(drawn(cx, "ask-refused", &ask, 0), "the card says the answer didn't go");
    assert!(drawn(cx, "ask-status", &ask, 0), "and why it closed");
    let a = fixture.borrow().posts(&thread).into_iter().find(|p| p.id == ask).and_then(|p| next_board::posts::ask_of(&p).cloned()).expect("its ask");
    assert_eq!(next_board::posts::closed_why(&a, |m| m.name.clone()), Some(("Closed: the request ended before an answer".into(), None)));
}

/// MB-944 (loupe [70337]): a decision asked again ([70013], settled at 05:01:32 when [70069] replaced it) says
/// "Closed: asked again below, <time>"; its options send nothing and nothing is said turned down.
#[gpui::test]
fn a_decision_asked_again_says_so_and_its_options_send_nothing(cx: &mut TestAppContext) {
    let fixture = Rc::new(RefCell::new(FixtureBoard::new()));
    let (thread, ask) = {
        let mut b = fixture.borrow_mut();
        let thread = b.needs_you()[0].id.clone();
        let ask = b.add_ask(&thread, "loupe", "Once SKILL-359 is checked, may I promote production?", &["Yes, promote when it's checked", "No, wait for me"]);
        b.asked_again(&ask, "2026-11-18T05:01:32Z");
        (thread, ask)
    };
    let (root, cx) = today(fixture.clone(), cx);
    click_card(&root, cx, &card_link(&thread, &ask));
    click_option(cx, &ask, 0);
    assert_eq!(ask_state(&fixture, &thread, None, &ask), (3, None), "still settled: the click sends nothing");
    assert!(fixture.borrow().answer_refused(&ask).is_none() && !drawn(cx, "ask-refused", &ask, 1), "nothing turned down");
    assert!(drawn(cx, "ask-status", &ask, 1), "its closed line");
    let a = fixture.borrow().posts(&thread).into_iter().find(|p| p.id == ask).and_then(|p| next_board::posts::ask_of(&p).cloned()).expect("its ask");
    assert_eq!(next_board::posts::closed_why(&a, |m| m.name.clone()), Some(("Closed: asked again below".into(), Some(1_794_978_092))));
}
