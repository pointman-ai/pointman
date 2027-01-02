//! The scenarios. Each test is named for the SwiftUI keys-smoke's own name for it: a numbered section of its default
//! run (`s02_…` for "// 2." in main.swift), or a `KEYS_SMOKE_ONLY=<name>` group (`g_<name>_…`). SCENARIOS.md has the
//! table: the key, where the focus starts, what must happen, and why an ignored one is.
//!
//! A scenario that needs a screen or an action Next doesn't have yet is ignored with what it needs; a scenario Next has
//! only part of is split, the part it has here, the rest ignored.

use std::time::Instant;

use gpui::{AppContext as _, ClipboardItem, TestAppContext, VisualTestContext};
use next_actions::{Outcome, Stroke};

use crate::harness::{self, Area, Place};
use next_ui::accesskit::Role;

/// What a scenario needs that Next doesn't have yet: an ignored test that says so (and fails so under
/// `--include-ignored`).
macro_rules! needs {
    ($($(#[$doc:meta])* $name:ident => $why:literal;)*) => {$(
        $(#[$doc])*
        #[test]
        #[ignore = $why]
        fn $name() {
            panic!("{}", $why);
        }
    )*};
}

// ---- 1. the reply box (main.swift:4121)

/// 1. letters type in the reply box, none of them a key of the window's or the posts'
#[gpui::test]
fn s01_letters_type_in_the_reply_box(cx: &mut TestAppContext) {
    let mut s = harness::open(cx);
    s.a_channel();
    s.press("opt+cmd+r");
    assert!(s.typing(), "⌥⌘R gives the reply box the keys");
    let (place, item) = (s.place(), s.read(|r| r.item_ix));
    s.type_text("jkgdyiohl/?");
    assert_eq!(s.reply_text(), "jkgdyiohl/?", "every letter typed");
    assert!(s.typing(), "and the box keeps the keys");
    assert_eq!((s.place(), s.read(|r| r.item_ix)), (place, item), "no list key acted");
}

/// 1. ⌃W then a letter: the ⌃W is dropped and the letter typed
#[gpui::test]
fn s01_ctrl_w_then_a_letter_types_the_letter(cx: &mut TestAppContext) {
    let mut s = harness::open(cx);
    s.a_channel();
    s.press("opt+cmd+r");
    s.press("ctrl+w");
    s.type_text("x");
    assert_eq!(s.reply_text(), "x", "the letter is typed");
    assert!(s.typing(), "the reply box keeps the keys");
    assert!(s.read(|r| r.keys.pending.is_none()), "no ⌃W waits");
}

/// 1 and 1f. ⇧↩ and ⌥↩ break the line at the caret and don't send
#[gpui::test]
fn s01_shift_enter_and_opt_enter_break_the_line(cx: &mut TestAppContext) {
    let mut s = harness::open(cx);
    s.a_channel();
    s.press("opt+cmd+r");
    let posts = s.read(|r| r.posts.len());
    s.type_text("a");
    s.press("shift+enter");
    s.type_text("b");
    s.press("opt+enter");
    assert_eq!(s.reply_text(), "a\nb\n", "two new lines");
    assert_eq!(s.read(|r| r.posts.len()), posts, "nothing sent");
}

/// 1b (vim on). Esc goes to normal mode, the cursor a block on the last letter, and the box keeps the keys; b d w u 0 c w y w p edit as Vim does; ↩ sends from
/// normal mode
#[gpui::test]
fn s01b_vim_keys_in_the_reply_box(cx: &mut TestAppContext) {
    use next_reply::vim::Mode;
    let mut s = harness::open(cx);
    s.settings("[compose]\nvim = true");
    s.a_channel();
    s.press("opt+cmd+r");
    let mode = |s: &mut harness::Smoke| {
        let reply = s.read(|r| r.reply.clone());
        s.cx.read_entity(&reply, |r, _| r.vim_mode())
    };
    assert_eq!(mode(&mut s), Some(Mode::Insert), "the box opens typing");
    s.type_text("hello big world");
    let selection = |s: &mut harness::Smoke| {
        let reply = s.read(|r| r.reply.clone());
        let input = s.cx.read_entity(&reply, |r, _| r.input().clone());
        s.cx.read_entity(&input, |i, _| i.selection())
    };
    assert_eq!(selection(&mut s), 15..15, "insert mode: a line at the end");
    s.press("escape");
    assert_eq!(mode(&mut s), Some(Mode::Normal), "Esc: normal mode");
    assert_eq!(selection(&mut s), 14..15, "a block: the last letter, the d, selected");
    assert!(s.typing(), "and the box keeps the keys");
    s.press("b d w");
    assert_eq!(s.reply_text(), "hello big ", "b then dw: the last word gone");
    s.press("u");
    assert_eq!(s.reply_text(), "hello big world", "u: back");
    s.press("0 c w");
    assert_eq!(mode(&mut s), Some(Mode::Insert), "cw: typing in its place");
    s.type_text("howdy");
    assert_eq!(s.reply_text(), "howdy big world");
    s.press("escape 0 y w p");
    assert_eq!(s.reply_text(), "hhowdy owdy big world", "yw then p: the word and its space put after the cursor's letter, as Vim does");
    let posts = s.read(|r| r.posts.len());
    s.press("enter");
    assert_eq!(s.reply_text(), "", "↩ from normal mode sends, and the box empties");
    assert_eq!(s.read(|r| r.posts.len()), posts + 1, "the post is in the thread");
}

/// 1b (vim off). Esc in the reply box gives the keys to the posts, the draft kept
#[gpui::test]
fn s01b_esc_leaves_the_reply_box(cx: &mut TestAppContext) {
    let mut s = harness::open(cx);
    s.a_channel();
    s.press("opt+cmd+r");
    s.type_text("draft");
    s.press("escape");
    assert!(!s.typing(), "Esc leaves the reply box");
    assert_eq!(s.area(), Area::Thread, "for the posts");
    assert_eq!(s.reply_text(), "draft", "the draft is kept");
}

/// 1d. a paste goes in whole, at once
#[gpui::test]
fn s01d_a_paste_goes_in_whole(cx: &mut TestAppContext) {
    let mut s = harness::open(cx);
    s.a_channel();
    s.press("opt+cmd+r");
    let line = "a line of a long paste, with some words in it and a [link](https://example.com)\n";
    let big: String = line.repeat(2_000);
    s.cx.write_to_clipboard(ClipboardItem::new_string(big.clone()));
    let t = Instant::now();
    s.press("cmd+v");
    let took = t.elapsed();
    assert_eq!(s.reply_text().len(), big.len(), "the paste is in whole");
    assert!(took.as_secs_f64() < 3.0, "and in under 3 s: {took:?}");
    s.type_text("z");
    assert!(s.reply_text().ends_with('z'), "typing goes on after it");
}

/// A post in the API's own JSON, by `who`, at the end of `thread` (as the stream would bring it).
fn post_json(id: &str, thread: &str, who: (&str, &str), blocks: serde_json::Value) -> next_board::Post {
    serde_json::from_value(serde_json::json!({"id": id, "channel": {"id": thread}, "author": {"id": who.0, "name": who.1},
        "createdAt": "2026-11-07T09:30:00Z", "blocks": blocks}))
    .expect("a post")
}

/// 1c. "Show more" (James, thread 1018 [6780]: a click on it did nothing while the thread changed around it): a long post
/// opened with Show more stays open with its decision answered (the post edited in place), the agent's status and
/// next post arriving, and the thread opened again; Show less then folds it. Open, its last step shows and the post is
/// that much taller; folded again, it's as short as before. Opened as agent-desktop presses it: its `fold-post` button
#[gpui::test]
fn s01c_show_more_stays_open(cx: &mut TestAppContext) {
    let mut s = harness::open(cx);
    s.inbox_with(2);
    s.update(|r, _| r.open_item(0));
    let thread = s.thread().expect("a thread");
    let (james, agent) = (("mem_2", "james"), ("mem_20901", "configurate"));
    let table = "| Provider | Models | Access | Time |\n|---|---|---|---|\n".to_string()
        + &(1..=6).map(|i| format!("| P{i} | model-{i}a, model-{i}b | key exists | ~10–60 s |")).collect::<Vec<_>>().join("\n");
    let plan_body = format!("**Plan: Text to Image node**\n\nNote: two providers.\n\n{table}\n\n")
        + &(1..=8).map(|i| format!("Step {i}: a line about the plan, long enough to take a line of its own in the thread.")).collect::<Vec<_>>().join("\n\n");
    let ask = |state: &str, answer: serde_json::Value| {
        serde_json::json!({"id": "block_plan_ask", "ask": {"state": state, "asker": {"id": agent.0, "name": agent.1},
            "decides": [{"id": james.0, "name": james.1}], "answer": answer,
            "choice": {"options": ["Qwen-Image", "Z-Image Turbo", "Skip RunPod for now"], "pick": 1}}})
    };
    let plan = |state: &str, answer: serde_json::Value| {
        post_json("post_plan", &thread, agent, serde_json::json!([{"id": "block_plan", "text": {"markdown": plan_body}}, ask(state, answer)]))
    };
    let question = serde_json::json!([{"id": "block_q", "text": {"markdown": "Can you plan the image node?"}}]);
    s.fixture.borrow_mut().arrive(post_json("post_q", &thread, james, question));
    s.fixture.borrow_mut().arrive(plan("STATE_OPEN", serde_json::Value::Null));
    s.update(|r, cx| r.sync_board(cx));
    s.draw();

    // the post's last step on screen (only past the fold), and the post's height, from the tree as VoiceOver has it
    let shows = |s: &mut harness::Smoke| -> bool {
        let view = s.read(|r| r.posts_view()).expect("the posts view");
        s.cx.read_entity(&view, |v, _| v.ctx().text_regions().iter().any(|t| t.post == "post_plan" && t.text.contains("Step 8:")))
    };
    let height = |s: &mut harness::Smoke| -> f64 {
        s.nodes()
            .into_iter()
            .find(|(_, n)| n.role() == Role::ListItem && n.label().is_some_and(|l| l.contains("Plan: Text to Image node")))
            .and_then(|(_, n)| n.bounds())
            .map_or(-1.0, |b| b.y1 - b.y0)
    };
    // the plan's own Show more / Show less (every long post's is `fold-post`, as Swift's): its node, its words
    let plan_fold = |s: &mut harness::Smoke| -> Option<(u64, String)> {
        let nodes = s.nodes();
        let (_, plan) = nodes.iter().find(|(_, n)| n.role() == Role::ListItem && n.label().is_some_and(|l| l.contains("Plan: Text to Image node")))?;
        let kids: Vec<u64> = plan.children().iter().map(|k| k.0).collect();
        nodes
            .iter()
            .find(|(id, n)| kids.contains(id) && n.author_id() == Some("fold-post"))
            .map(|(id, n)| (*id, n.label().unwrap_or_default().to_string()))
    };
    // from the post's top down to its decision's last option: answering takes the card's Other… row away under that
    // (Swift draws it only while the card is yours to answer, DecisionCard.swift:75, so its 1c's post shrinks too, made up
    // there by the 👀 its edit adds), and leaves all of this as tall while the post stays open
    let to_options = |s: &mut harness::Smoke| -> f64 {
        let nodes = s.nodes();
        let Some((_, plan)) = nodes.iter().find(|(_, n)| n.role() == Role::ListItem && n.label().is_some_and(|l| l.contains("Plan: Text to Image node")))
        else {
            return -1.0;
        };
        let Some(top) = plan.bounds().map(|b| b.y0) else { return -1.0 };
        let kids: Vec<u64> = plan.children().iter().map(|k| k.0).collect();
        nodes
            .iter()
            .find(|(id, n)| kids.contains(id) && n.label() == Some("Skip RunPod for now"))
            .and_then(|(_, n)| n.bounds())
            .map_or(-1.0, |b| b.y1 - top)
    };
    let fold_label = |s: &mut harness::Smoke| plan_fold(s).map(|f| f.1);
    // a click on it, as agent-desktop's (AXPress)
    let press_fold = |s: &mut harness::Smoke| {
        let (id, _) = plan_fold(s).expect("the plan's Show more");
        let click = next_ui::accesskit::ActionRequest {
            action: next_ui::accesskit::Action::Click,
            target_tree: next_ui::accesskit::TreeId::ROOT,
            target_node: next_ui::accesskit::NodeId(id),
            data: None,
        };
        s.cx.update(|window, cx| next_ui::a11y::perform(cx, window, click));
        s.draw();
    };
    let folded = height(&mut s);
    assert!(folded > 0.0, "the long post is drawn");
    assert!(!shows(&mut s), "folded: its last step isn't shown");
    assert_eq!(fold_label(&mut s).as_deref(), Some("Show more"));

    press_fold(&mut s);
    let opened = height(&mut s);
    assert!(shows(&mut s), "Show more: its last step shows");
    assert_eq!(fold_label(&mut s).as_deref(), Some("Show less"));
    let steps = opened - folded;
    assert!(steps > 150.0, "opening it added its steps: {folded} → {opened}");
    let options = to_options(&mut s);
    assert!(options > 0.0, "its decision's options are in the tree");

    // its decision answered: the post edited in place
    s.fixture.borrow_mut().edit(plan("STATE_ANSWERED", serde_json::json!({"by": {"id": james.0, "name": james.1}, "choice": 1})));
    s.update(|r, cx| r.sync_board(cx));
    s.draw();
    let after_edit = height(&mut s);
    assert!(shows(&mut s), "still open after the edit");
    let options_after = to_options(&mut s);
    assert!(options_after >= options - 1.0, "and as tall down to its options: {options} → {options_after}");
    // only the Other… row went, no more: the card's 0.4 rem gap and one callout line, never a fold's steps
    assert!(after_edit >= opened - 30.0, "and the post as tall, less its Other… row: {opened} → {after_edit}");

    // the agent's status and its next post arriving
    let working: next_board::StatusLine = serde_json::from_value(serde_json::json!({"member": {"id": agent.0, "name": agent.1},
        "state": "STATE_WORKING", "doing": "Reading", "since": "2026-11-07T09:30:00Z"}))
    .unwrap();
    s.fixture.borrow_mut().set_status(&thread, vec![working]);
    let next = serde_json::json!([{"id": "block_next", "text": {"markdown": "On it: Qwen-Image."}}]);
    s.fixture.borrow_mut().arrive(post_json("post_next", &thread, agent, next));
    s.update(|r, cx| r.sync_board(cx));
    s.draw();
    let after_post = height(&mut s);
    assert!(shows(&mut s), "still open as the agent posts");
    assert!(after_post >= after_edit - 1.0, "and as tall: {after_edit} → {after_post}");

    // the thread left and opened again
    s.update(|r, _| r.open_item(1));
    assert_ne!(s.thread().as_deref(), Some(thread.as_str()), "another thread");
    // (read, it has left the Inbox: back by its own place)
    s.update(|r, _| r.open_place(Place::Channel(thread.clone())));
    s.draw();
    assert_eq!(s.thread().as_deref(), Some(thread.as_str()), "back");
    // the reopened thread opens at its newest: the plan, two posts up, brought into view to read its height
    let view = s.read(|r| r.posts_view()).expect("the posts view");
    let ix = s.cx.read_entity(&view, |v, _| v.posts().iter().position(|p| p.id == "post_plan")).expect("the plan");
    s.cx.update(|_, cx| view.update(cx, |v, cx| v.select(Some(ix), cx)));
    s.draw();
    let after_reopen = height(&mut s);
    assert!(shows(&mut s), "still open, the thread opened again");

    press_fold(&mut s);
    let closed = height(&mut s);
    assert!(!shows(&mut s), "Show less folds it");
    assert_eq!(fold_label(&mut s).as_deref(), Some("Show more"));
    assert!((after_reopen - closed - steps).abs() < 40.0, "as short as before: open {after_reopen}, folded {closed}, the steps {steps}");
}

/// 1g. VEL-158: with the keys on an open decision's post, its option's number picks it (the status line says which), Esc
/// lets go of it, ↩ sends it as a click does; the same in a side thread
#[gpui::test]
fn s01g_decision_number_keys(cx: &mut TestAppContext) {
    let mut s = harness::open(cx);
    let (thread, ask, side_root, side_ask) = {
        let mut b = s.fixture.borrow_mut();
        let thread = next_board::Board::needs_you(&*b)[0].id.clone();
        let ask = b.add_ask(&thread, "loupe", "Ship it?", &["Yes", "No"]);
        let side_root = next_board::Board::posts(&*b, &thread)[0].id.clone();
        let side_ask = b.add_side_ask(&thread, &side_root, "loupe", "And the docs?", &["Now", "Later"]);
        (thread, ask, side_root, side_ask)
    };
    s.update(|r, cx| r.sync_board(cx));
    let link = |p: &str| format!("messageboard://channel/{}?post={}", thread.trim_start_matches("ch_"), p.trim_start_matches("post_"));
    let state = |s: &mut harness::Smoke, root: Option<&str>, id: &str| {
        let b = s.fixture.borrow();
        let posts = match root {
            Some(r) => next_board::Board::side_posts(&*b, &thread, r),
            None => next_board::Board::posts(&*b, &thread),
        };
        let a = next_board::posts::ask_of(posts.iter().find(|p| p.id == id).expect("the decision")).expect("its ask").clone();
        (a.state.to_i32(), a.answer.as_option().and_then(|x| x.choice))
    };
    tap_link(&mut s, &link(&ask));
    assert!(landed(&mut s, &ask), "the decision selected, the keys on it");
    s.press("2");
    assert_eq!(s.read(|r| r.status.clone()), "Option 2 picked: ↩ to send it, ⎋ to let go");
    s.press("escape");
    assert_eq!(s.read(|r| r.status.clone()), "Nothing picked");
    assert_eq!(state(&mut s, None, &ask), (1, None), "nothing sent");
    s.press("1 enter");
    assert_eq!(state(&mut s, None, &ask), (2, Some(1)), "↩ sends option 1");
    tap_link(&mut s, &link(&side_ask));
    s.press("2 enter");
    assert_eq!(state(&mut s, Some(&side_root), &side_ask), (2, Some(2)), "in its side thread: 2, ↩ sends option 2");
}

needs! {
    /// 1e. a click on a decision card's Other… opens its field, not the picture under it; a face opens the profile
    s01e_decision_card_other_click => "needs decision cards' Other… field and profiles";
    /// 1f. own words on a decision card take ⇧↩ and ⌥↩ as new lines
    s01f_decision_card_own_words_newlines => "needs decision cards' Other… field";
}

// ---- 2. the thread list (main.swift:4446)

/// 2. l (and →) on the thread list goes into the thread's posts, on its newest
#[gpui::test]
fn s02_l_goes_into_the_posts(cx: &mut TestAppContext) {
    let mut s = harness::open(cx);
    s.inbox_with(2);
    s.press("g g");
    let thread = s.thread();
    s.press("l");
    let last = s.read(|r| r.posts.len().checked_sub(1));
    assert_eq!((s.area(), s.thread(), s.read(|r| r.post_ix)), (Area::Thread, thread.clone(), last), "l: its newest post");
    s.press("opt+cmd+left");
    assert_eq!(s.area(), Area::List);
    s.update(|r, _| r.post_ix = None);
    s.press("right");
    assert_eq!((s.area(), s.read(|r| r.post_ix)), (Area::Thread, last), "→ too");
}

/// 2. j and k move, ⇧G to the bottom, gg to the top, with nothing typed
#[gpui::test]
fn s02_thread_list_keys(cx: &mut TestAppContext) {
    let mut s = harness::open(cx);
    s.inbox_with(3);
    s.update(|r, _| r.open_item(0));
    assert_eq!(s.area(), Area::List, "the list has the keys");
    s.press("j");
    assert_eq!(s.read(|r| r.item_ix), Some(1), "j moves down a thread");
    s.press("k k");
    assert_eq!(s.read(|r| r.item_ix), Some(0), "k moves up (and stops at the top)");
    s.press("shift+g");
    let last = s.read(|r| r.items.len() - 1);
    assert_eq!(s.read(|r| r.item_ix), Some(last), "⇧G goes to the bottom");
    s.press("g>g");
    assert_eq!(s.read(|r| r.item_ix), Some(0), "gg goes to the top");
    assert!(!s.typing(), "nothing is typed");
}

/// 2. ↩ on the thread list goes to the reply box, with nothing typed
#[gpui::test]
fn s02_enter_on_the_list_replies(cx: &mut TestAppContext) {
    let mut s = harness::open(cx);
    s.inbox_with(2);
    s.update(|r, _| r.open_item(0));
    s.press("enter");
    assert!(s.typing(), "↩ on the list gives the reply box the keys");
    assert_eq!(s.reply_text(), "", "and types nothing");
}

needs! {
    /// 8b. raised panels in the window's header: buttons clear, a title click selects, no window drag
    s08b_panels_in_the_header => "needs panels raised into the window's title bar (a test window has none)";
    /// 8c. the title bar's drag region leaves out raised panels
    s08c_title_bar_drag_region => "needs panels raised into the window's title bar (a test window has none)";
    /// 8e. 4 picks Terminal with a terminal panel open; two terminal panels draw their own shells
    s08e_many_terminal_panels => "needs terminals as panels of their own: Next's one terminal sits beside the panels (vel29/term2's), not in a tile, so What goes here?'s 4 can't place one";
    /// 9. app.links.open: a web link opens a page panel beside the thread, or the browser
    s09_links_open_in_a_page_panel => "needs the page panel (a native web view in a panel)";
}

/// 10. Today by keys (main.swift's 10): ⌃⌘N goes to Today's panel (VEL-208) and puts the typing in Add a todo; what's typed and Return
/// goes to core as `add`; ⇧⌘Y opens the todos' history, and Esc closes it
#[gpui::test]
fn s10_today_by_keys(cx: &mut TestAppContext) {
    let mut s = harness::open(cx);
    s.inbox_with(2);
    let today_focused = |s: &mut harness::Smoke| s.read(|r| matches!(r.panels.focused_panel(), Some(Panel::Today(_))));
    assert!(!today_focused(&mut s), "somewhere else first");
    s.press("ctrl+cmd+n");
    assert!(today_focused(&mut s) && s.today_typing(), "⌃⌘N goes to Today's panel and puts the typing in Add a todo");
    assert_eq!(s.focused().0, next_today::A_ADD, "the tree's focus: Add a todo");
    s.type_text("milk");
    s.press("enter");
    assert_eq!(s.today_sent(), ["todos/todos add milk"], "typed and Return: the todo goes to core");
    assert!(s.nodes().iter().any(|(_, n)| n.role() == Role::CheckBox && n.label() == Some("milk")), "and shows");
    s.press("shift+cmd+y");
    let history = |s: &mut harness::Smoke| s.nodes().iter().any(|(id, n)| *id == next_today::A_HISTORY && n.role() == Role::Dialog);
    assert!(history(&mut s), "⇧⌘Y opens the todos' history");
    s.press("escape");
    assert!(!history(&mut s), "Esc closes it");
    assert!(today_focused(&mut s), "Today's panel keeps the keys");
}

/// updates (Updates.swift:9): a build that's out waits while a reply is half typed, and for a quiet moment after the
/// last key; then its prompt shows with the keys; ↩ and Esc wait a moment after it shows, then Esc closes it (Swift's
/// Later; Next has no Restart Now: it checks and prompts only); ⌃⌘U checks at once and shows how it ended, ↩ (OK)
/// closes it. This build is 202611061200; the fixture's list has Next's 202611071030 and the Mac app's newer
/// 202611071500, and the prompt names Next's.
#[gpui::test]
fn g_updates_prompt(cx: &mut TestAppContext) {
    use pointman_next::root::updates::A_UPDATE;
    use std::time::Duration;
    let mut s = harness::open(cx);
    s.update(|r, _| {
        r.updater = next_updates::Updater::new(next_updates::Channel::Next, Some("202611061200".into()), "0.0.0", next_updates::Feed::Fixture);
    });
    let shown = |s: &mut harness::Smoke| s.nodes().iter().any(|(id, n)| *id == A_UPDATE && n.role() == Role::Dialog);
    let quiet = |s: &mut harness::Smoke| s.update(|r, _| r.last_key = Instant::now() - next_updates::QUIET_FOR);
    let offer = |s: &mut harness::Smoke| s.with_window(|r, window, cx| r.offer_if_quiet(window, cx));
    let armed = |s: &mut harness::Smoke| s.update(|r, _| r.update_shown = Some(Instant::now() - next_updates::ARM_AFTER - Duration::from_millis(1)));

    // a reply half typed: the build that's out waits past the quiet time, until it's cleared and the keys are quiet
    s.a_channel();
    s.press("opt+cmd+r");
    s.type_text("hi");
    s.with_window(|r, window, cx| {
        let feed = r.updater.begin_by_itself(jiff::Timestamp::now()).expect("a numbered build checks");
        r.updates_read(feed.read(), window, cx);
    });
    quiet(&mut s);
    offer(&mut s);
    let held_while_typed = !shown(&mut s);
    s.press("backspace backspace");
    let cleared = s.reply_text().is_empty();
    offer(&mut s);
    let held_after_keys = !shown(&mut s);
    quiet(&mut s);
    offer(&mut s);
    assert!(
        held_while_typed && cleared && held_after_keys && shown(&mut s),
        "a build that's out isn't offered while a reply is half typed, nor just after a key; then its prompt shows: held while typed {held_while_typed}, cleared {cleared}, held after keys {held_after_keys}"
    );
    assert_eq!(s.focused().0, A_UPDATE, "the prompt has the keys");
    let title = s.nodes().into_iter().find(|(id, _)| *id == A_UPDATE).and_then(|(_, n)| n.label().map(str::to_string));
    assert_eq!(title.as_deref(), Some("Pointman 202611071030 is out"), "Next's newest, not the Mac app's");

    // its keys wait a moment after it shows (↩ did nothing); then Esc closes it
    s.press("enter");
    let early_ignored = shown(&mut s);
    armed(&mut s);
    s.press("escape");
    assert!(early_ignored && !shown(&mut s), "↩ just after it shows did nothing ({early_ignored}); then Esc closed it");
    assert_eq!(s.read(|r| r.updater.seen.clone()).as_deref(), Some("202611071030"), "and it isn't offered again by itself");

    // ⌃⌘U, Check for Updates…: asked, the prompt shows at once and says how it ended; ↩ (OK) closes it
    s.press("ctrl+cmd+u");
    assert!(shown(&mut s), "⌃⌘U shows the prompt at once");
    assert!(s.read(|r| matches!(r.updater.state, next_updates::State::Out(_))), "the check ended: Next's build is out");
    armed(&mut s);
    s.press("enter");
    assert!(!shown(&mut s) && !s.read(|r| r.updater.prompting), "↩ (OK) closes it");
}

/// control (the banner, ControlledBanner.swift; the Mac app's keys-smoke Control.swift:230): core's `pane.controlled`
/// for this Mac opens the banner's window, its words as the Mac app's, without taking the keys from the main window;
/// another Mac's shows nothing, nor does any where no node is set up; two grants say "(and 1 more)"; Stop ends the
/// grant at once (ControlPane with no grant) and the banner goes, and one core turns down brings it back saying why;
/// core's word that a grant ended takes the banner away.
#[gpui::test]
fn g_controlled_banner(cx: &mut TestAppContext) {
    use next_board::controlled::fixture_grant;
    use next_ui::a11y::Screen as _;
    use pointman_next::root::banner::{A_BANNER_PROBLEM, A_BANNER_STOP, A_BANNER_WORDS, STOP_HELP};
    let mut s = harness::open(cx);
    let windows = |s: &mut harness::Smoke| s.cx.update(|_, cx| cx.windows().len());
    let now = next_board::unix_now();
    let hear = |s: &mut harness::Smoke, machine: &str, pane: &str, holds: bool| {
        let mut said = fixture_grant(machine, pane, now + 3600);
        if !holds {
            said.until = Default::default(); // core's word that nobody controls it now
        }
        s.fixture.borrow_mut().controlled.take(&said, now);
        s.update(|r, cx| r.sync_board(cx));
    };
    s.update(|r, _| r.machine_here = Some("smoke-mac".into()));
    let keys_before = s.focused();

    // another Mac's: nothing
    hear(&mut s, "mac-m4", "pane_1", true);
    assert!(windows(&mut s) == 1 && s.read(|r| r.banner_line.is_none()), "another Mac's grant shows no banner");

    // this Mac's: the banner, its own window, and the keys stay where they were
    hear(&mut s, "smoke-mac", "pane_31", true);
    assert_eq!(windows(&mut s), 2, "this Mac's grant opens the banner's window");
    assert_eq!(s.read(|r| r.banner_line.clone()).as_deref(), Some("James is controlling this Mac from James's iPad"));
    assert_eq!(s.focused(), keys_before, "the banner doesn't take the keys");
    let banner = s.read(|r| r.banner).expect("the banner's window");
    let nodes = s.cx.update(|_, cx| banner.read(cx).map(|b| b.fragment(cx).nodes)).expect("the banner's view");
    let node = |id: u64| nodes.iter().find(|(n, _)| n.0 == id).map(|(_, n)| n.clone()).expect("a banner node");
    assert_eq!(node(A_BANNER_WORDS).label(), Some("James is controlling this Mac from James's iPad"));
    let stop = node(A_BANNER_STOP);
    assert!(!stop.is_disabled() && stop.description() == Some(STOP_HELP), "Stop is there to press");
    assert_eq!(stop.author_id(), Some("controlled-stop"), "the Mac app's identifier");
    let press_stop = |s: &mut harness::Smoke| {
        let banner = s.read(|r| r.banner).expect("the banner's window");
        let acted = s.cx.update(|_, cx| {
            banner.update(cx, |b, _, cx| {
                let req = next_ui::accesskit::ActionRequest {
                    action: next_ui::accesskit::Action::Click,
                    target_tree: next_ui::accesskit::TreeId::ROOT,
                    target_node: next_ui::accesskit::NodeId(A_BANNER_STOP),
                    data: None,
                };
                b.act(&req, cx)
            })
        });
        assert_eq!(acted.ok(), Some(true), "Stop takes the press");
        s.cx.run_until_parked();
    };
    // Stop, turned down: the banner goes at once, and comes back at the next poll saying why
    s.fixture.borrow_mut().refuse_writes(Some("Pointman isn't open on that machine"));
    press_stop(&mut s);
    assert!(windows(&mut s) == 1 && s.read(|r| r.banner.is_none()), "at once: the banner goes");
    s.update(|r, cx| r.sync_board(cx));
    assert_eq!(windows(&mut s), 2, "turned down: the grant holds, the banner's back");
    let banner = s.read(|r| r.banner).expect("the banner's window");
    let nodes = s.cx.update(|_, cx| banner.read(cx).map(|b| b.fragment(cx).nodes)).expect("the banner's view");
    let why = nodes.iter().find(|(n, _)| n.0 == A_BANNER_PROBLEM).and_then(|(_, n)| n.label().map(str::to_string));
    assert_eq!(why.as_deref(), Some("Couldn't stop it: Pointman isn't open on that machine"), "under its words");
    // Stop, taken: ControlPane for its pane with no grant, the banner gone and staying gone
    s.fixture.borrow_mut().refuse_writes(None);
    press_stop(&mut s);
    s.update(|r, cx| r.sync_board(cx));
    assert!(windows(&mut s) == 1 && s.read(|r| r.banner.is_none()), "Stop: the banner goes");
    assert_eq!(s.fixture.borrow().acts(), ["ControlPane pane_31 stop", "ControlPane pane_31 stop"]);

    // a grant here again, and a second: counted
    hear(&mut s, "smoke-mac", "pane_31", true);
    hear(&mut s, "smoke-mac", "pane_40", true);
    assert_eq!(s.read(|r| r.banner_line.clone()).as_deref(), Some("James is controlling this Mac from James's iPad (and 1 more)"));
    assert_eq!(windows(&mut s), 2, "still one banner");

    // core says each ended: the banner goes
    hear(&mut s, "smoke-mac", "pane_31", false);
    hear(&mut s, "smoke-mac", "pane_40", false);
    assert!(windows(&mut s) == 1 && s.read(|r| r.banner.is_none()), "ended: the banner's window closes");

    // no node set up here: never, whatever the grant names
    s.update(|r, _| r.machine_here = None);
    hear(&mut s, "smoke-mac", "pane_31", true);
    assert_eq!(windows(&mut s), 1, "no node here: no banner");
}

// ---- 3 to 8: panels (main.swift:4473)

use pointman_next::root::panels::{self, Panel};

/// The focused panel's task card, by its task's ref (VEL-86's task panels): None when the focused panel is no card.
fn card_focused(s: &mut harness::Smoke) -> Option<String> {
    s.update(|r, cx| match r.panels.focused_panel() {
        Some(Panel::Card(panels::task_panels::Card::Item(v, _))) => v.read(cx).task().map(|t| t.r#ref.clone()),
        _ => None,
    })
}

/// The focused panel's profile, by handle (VEL-86's profile panels): None when the focused panel is no profile.
fn profile_focused(s: &mut harness::Smoke) -> Option<String> {
    s.update(|r, cx| match r.panels.focused_panel() {
        Some(Panel::Card(panels::task_panels::Card::Profile(v))) => Some(v.read(cx).handle.clone()),
        _ => None,
    })
}

/// Closes the focused panel and gives the keys back to the thread's posts, as ⌘W then a click on them would.
fn close_focused_panel(s: &mut harness::Smoke) {
    s.with_window(|r, window, cx| {
        r.close_panel(None, window, cx);
        r.area = Area::Thread;
        window.focus(&r.focus);
    });
    s.draw();
}

/// The Workflows panel is the focused one, with the keys (VEL-191).
fn on_workflows(s: &mut harness::Smoke) {
    let tile = s.focused_panel();
    assert_eq!((panel_kind(s, tile), s.area()), ("workflows", Area::Thread), "the Workflows panel has the keys");
}

/// The Workflows panel has the keys, in a window wide enough for a workflow beside its list (VEL-191: one column under
/// 696 points; half a 1920 window beside a thread is less).
fn on_wide_workflows(s: &mut harness::Smoke) {
    s.cx.simulate_resize(gpui::size(gpui::px(2400.), gpui::px(1080.)));
    s.draw();
    on_workflows(s);
    let drawn = |s: &mut harness::Smoke, id: u64| s.nodes().iter().any(|(i, _)| *i == id);
    assert!(drawn(s, 170_001) && drawn(s, 170_003), "two columns: the list, a workflow beside it");
}

/// The kind of what a panel holds: "picker" for What goes here?, else its panel's.
fn panel_kind(s: &mut harness::Smoke, tile: u64) -> &'static str {
    s.read(|r| match r.panels.key_of(tile).and_then(|k| r.panels.held.get(&k)) {
        None => "picker",
        Some(Panel::Thread(_)) => "thread",
        Some(Panel::Project(_)) => "project",
        Some(Panel::Workflows(_)) => "workflows",
        Some(Panel::Today(_)) => "today",
        Some(Panel::Todos(_)) => "todos",
        Some(Panel::Traces(_)) => "traces",
        Some(Panel::Trace(_, _)) => "trace",
        Some(Panel::Extensions(_)) => "extensions",
        Some(Panel::Pane(..)) => "pane",
        Some(Panel::Settings(_)) => "settings",
        Some(Panel::Terminal(..)) => "terminal",
        Some(Panel::Pinned(_)) => "pinned",
        Some(Panel::Machines(_)) => "machines",
        Some(Panel::Telemetry(_)) => "telemetry",
        Some(Panel::Inbox) => "inbox",
        Some(Panel::NeedsYou) => "needs_you",
        Some(Panel::Side(_)) => "side",
        Some(Panel::Page(_)) => "page",
        Some(Panel::Card(_)) => "card",
        Some(Panel::Kept(_)) => "kept",
    })
}

/// sidebar's Pinned and Machines (MainWindow.swift's panel rows, Panels.openList): j only points at Pinned; l opens its
/// panel with the keys, and again brings that one forward rather than another; ↩ on Machines opens its panel, and once
/// you've looked its red count drops the failed runs you've seen
#[gpui::test]
fn g_sidebar_panel_rows(cx: &mut TestAppContext) {
    let mut s = harness::open(cx);
    s.press("g>g");
    for _ in 0..3 {
        if s.sidebar_row() != "Needs you" {
            s.press("j");
        }
    }
    let (place, n) = (s.place(), s.panels().len());
    s.press("j");
    assert_eq!(s.sidebar_row(), "Pinned");
    assert_eq!((s.place(), s.panels().len()), (place, n), "j only points at it");
    let side = pointman_next::root::A_SIDE_ROW..pointman_next::root::A_THREADS;
    assert_eq!(s.selected_in(side.clone()).as_deref(), Some("Pinned"), "the row the keys are on reads as selected");
    s.press("l");
    let pinned = s.focused_panel();
    assert_eq!((s.panels().len(), panel_kind(&mut s, pinned)), (n + 1, "pinned"), "l: a Pinned panel");
    assert_eq!(s.area(), Area::Thread, "with the keys");
    s.press("opt+cmd+1");
    assert_eq!(s.sidebar_row(), "Pinned");
    s.press("l");
    assert_eq!((s.panels().len(), s.focused_panel()), (n + 1, pinned), "again: that one, brought forward");
    // (j on from here would open Files, which a test window can't show)
    s.sidebar_to("Machines");
    let count = |s: &mut harness::Smoke| s.selected_in(side.clone()).unwrap_or_default();
    assert_eq!(count(&mut s), "Machines, 3", "nixos offline, 2 machines waiting for approval, 2 runs failed today");
    s.press("enter");
    let machines = s.focused_panel();
    assert_eq!((s.panels().len(), panel_kind(&mut s, machines)), (n + 2, "machines"), "↩: a Machines panel");
    s.update(|r, cx| r.sync_board(cx));
    s.press("opt+cmd+1");
    assert_eq!(count(&mut s), "Machines, 2", "looked at: the failed run no longer counts");
}

/// A thread's posts have the keys, in a channel with `n` threads, the first open.
fn in_the_posts(s: &mut harness::Smoke, n: usize) {
    s.inbox_with(n);
    s.update(|r, _| r.open_item(0));
    s.press("opt+cmd+up");
    assert_eq!(s.area(), Area::Thread, "⌥⌘↑: the posts have the keys");
}

/// ⌥H and ⌥L as yours, from your settings in core (`app.keys.<id>`, as the Swift app keeps them)
const OPT_H_L: [(&str, &[&str]); 2] = [("panels.focus_left", &["opt+h"]), ("panels.focus_right", &["opt+l"])];

/// 3. ⌃W v adds a panel and gives it the keys; ⌃W h moves them to the panel on the left
#[gpui::test]
fn s03_ctrl_w_v_and_h_panels(cx: &mut TestAppContext) {
    let mut s = harness::open(cx);
    in_the_posts(&mut s, 1);
    let one = s.panels();
    s.press("ctrl+w>v");
    let two = s.panels();
    assert_eq!(two.len(), one.len() + 1, "⌃W v splits");
    assert_eq!(s.focused_panel(), two[1], "the new panel, on the right, has the keys");
    assert_eq!(panel_kind(&mut s, two[1]), "picker", "and asks what goes here");
    s.press("ctrl+w>h");
    assert_eq!(s.focused_panel(), two[0], "⌃W h: the panel on the left");
    assert_eq!(s.area(), Area::Thread);
    assert!(s.read(|r| r.keys.pending.is_none()), "no ⌃W waits");
}

/// 4. ⌘D opens a panel
#[gpui::test]
fn s04_cmd_d_new_panel(cx: &mut TestAppContext) {
    let mut s = harness::open(cx);
    in_the_posts(&mut s, 1);
    let n = s.panels().len();
    s.press("cmd+d");
    assert_eq!(s.panels().len(), n + 1, "⌘D opens a panel");
    let new = s.focused_panel();
    assert_eq!(panel_kind(&mut s, new), "picker", "the new one has the keys, asking what goes here");
    s.press("cmd+d");
    assert_eq!(s.panels().len(), n + 2, "and again from its picker");
}

/// 6. your keys: New Panel on ⌘E, and ⌘D no longer; the menu shows ⌘E
#[gpui::test]
fn s06_your_key_for_new_panel(cx: &mut TestAppContext) {
    let mut s = harness::open(cx);
    in_the_posts(&mut s, 1);
    s.your_keys(&[("panels.new", &["cmd+e"])]);
    let n = s.panels().len();
    s.press("cmd+e");
    let with_e = s.panels().len();
    s.press("ctrl+w>h");
    s.press("cmd+d");
    assert_eq!((with_e, s.panels().len()), (n + 1, n + 1), "⌘E opens a panel, ⌘D doesn't");
    assert_eq!(s.read(|r| r.keys.menu_key("panels.new").map(|k| k.gpui())).as_deref(), Some("cmd-e"), "the menu's key is ⌘E");
}

/// 7. ⌥H ⌥L as yours move the keys across the panels, and from a reply box without typing there
#[gpui::test]
fn s07_your_opt_h_opt_l_move_the_keys(cx: &mut TestAppContext) {
    let mut s = harness::open(cx);
    s.your_keys(&OPT_H_L);
    assert_eq!(s.read(|r| r.keys.keys("panels.focus_left").iter().map(|k| k.text()).collect::<Vec<_>>()), ["opt+h"], "your ⌥H");
    in_the_posts(&mut s, 2);
    s.press("ctrl+w>v");
    s.press("1");
    s.update(|r, _| r.open_item(1));
    let row = s.panels();
    assert_eq!(panel_kind(&mut s, row[1]), "thread", "1: a thread panel");
    s.press("opt+h");
    let left = s.focused_panel();
    s.press("opt+l");
    assert_eq!((left, s.focused_panel()), (row[0], row[1]), "⌥H and ⌥L move the keys across the panels");
    s.press("opt+cmd+r");
    assert!(s.typing(), "the right panel's reply box has the keys");
    let right_box = s.read(|r| r.reply.clone());
    s.type_text("hi");
    s.press("opt+h");
    assert_eq!(s.focused_panel(), row[0], "⌥H moves the keys from the reply box");
    assert_eq!(s.cx.read_entity(&right_box, |r, cx| r.text(cx)), "hi", "and isn't typed there");
}

/// 8. two threads side by side: ⌥H from the right one's reply box lands in the left one's (its own box), from its
/// posts in the left one's posts
#[gpui::test]
fn s08_typing_goes_with_the_focus(cx: &mut TestAppContext) {
    let mut s = harness::open(cx);
    s.your_keys(&OPT_H_L);
    in_the_posts(&mut s, 2);
    let (west_thread, east_thread) = s.read(|r| (r.items[0].thread.clone(), r.items[1].thread.clone()));
    s.press("ctrl+w>v");
    s.press("1");
    s.update(|r, _| r.open_item(1));
    let row = s.panels();
    let (west, east) = (row[0], row[1]);
    assert_eq!(s.thread(), east_thread, "the right panel has the second thread");
    s.press("opt+cmd+r");
    let right_box = s.read(|r| r.reply.entity_id());
    s.press("opt+h");
    let left_box = s.read(|r| r.reply.entity_id());
    assert_eq!((s.focused_panel(), s.thread()), (west, west_thread.clone()), "⌥H from a reply box: the left thread");
    assert!(s.typing() && left_box != right_box, "typing goes on in the left thread's own reply box");
    s.type_text("w");
    assert_eq!(s.reply_text(), "w");
    s.press("opt+l");
    assert_eq!((s.focused_panel(), s.thread()), (east, east_thread), "⌥L: back to the right one's reply box");
    assert!(s.typing() && s.read(|r| r.reply.entity_id()) == right_box);
    s.press("escape");
    assert!(!s.typing() && s.area() == Area::Thread, "Esc: the right thread's posts have the keys");
    s.press("opt+h");
    assert_eq!((s.focused_panel(), s.thread()), (west, west_thread), "⌥H from the posts: the left thread");
    assert!(!s.typing() && s.area() == Area::Thread, "its posts have the keys, nothing typed");
    s.press("j");
    assert!(s.read(|r| r.post_ix).is_some(), "and its posts take j");
}

/// 8 (the tree), by keys alone, as keys-smoke-ax.sh presses them: a new thread panel (1) holds the window's views,
/// empty, until the list opens a thread into it. ⌃W h from it would pass the panel on its left, which takes them back,
/// so it moves to the left first (⌃⇧⌘←); ⌃W h then reaches the list, and gg j opens the second thread in it. Both
/// threads' posts are then in the tree, each list named for its own.
#[gpui::test]
fn s08_two_thread_panels_by_keys(cx: &mut TestAppContext) {
    let mut s = harness::open(cx);
    in_the_posts(&mut s, 2);
    let titles = s.read(|r| [r.items[0].title.clone(), r.items[1].title.clone()]);
    s.press("ctrl+w>v 1 ctrl+shift+cmd+left ctrl+w>h g>g j");
    assert_eq!(s.area(), Area::List, "the list has the keys");
    let row = s.panels();
    assert_eq!(row.iter().map(|t| panel_kind(&mut s, *t)).collect::<Vec<_>>(), ["thread", "thread"]);
    let mut lists: Vec<String> = s
        .nodes()
        .into_iter()
        .filter_map(|(_, n)| n.label().filter(|l| l.starts_with("Posts in ")).map(str::to_string))
        .collect();
    lists.sort();
    let mut want = titles.map(|t| format!("Posts in {t}")).to_vec();
    want.sort();
    assert_eq!(lists, want, "both threads' posts, each list named for its own");
}

/// 8 (the tree). two thread panels side by side: both threads' posts and both reply boxes are in the tree at once, each
/// list named for its thread and its posts named, at ids scoped by its panel; a click on the left one's post, from the
/// tree, selects it in the left panel and nowhere else
#[gpui::test]
fn s08_two_thread_panels_both_in_the_tree(cx: &mut TestAppContext) {
    use next_ui::a11y::{self, SCOPE};
    use next_ui::accesskit::{Action, ActionRequest, NodeId, Role, TreeId};
    let mut s = harness::open(cx);
    in_the_posts(&mut s, 2);
    let titles = s.read(|r| [r.items[0].title.clone(), r.items[1].title.clone()]);
    s.press("ctrl+w>v");
    s.press("1");
    s.update(|r, _| r.open_item(1));
    let row = s.panels();
    assert_eq!(row.iter().map(|t| panel_kind(&mut s, *t)).collect::<Vec<_>>(), ["thread", "thread"]);
    let scopes = s.read(|r| row.iter().map(|t| r.scope_of(*t)).collect::<Vec<_>>());
    assert!(scopes.iter().all(|k| *k > 0) && scopes[0] != scopes[1], "a scope each: {scopes:?}");

    let nodes = s.nodes();
    let node = |id: u64| nodes.iter().find(|(n, _)| *n == id).map(|(_, n)| n.clone());
    for (k, title) in scopes.iter().zip(&titles) {
        let list = node(k * SCOPE + 100_000).unwrap_or_else(|| panic!("the posts of {title} at scope {k}"));
        assert_eq!(list.role(), Role::List);
        assert_eq!(list.label(), Some(format!("Posts in {title}").as_str()), "the list is named for its thread");
        assert!(!list.children().is_empty(), "{title} has posts in the tree");
        for c in list.children() {
            assert!(c.0 / SCOPE == *k, "its posts are in its scope");
            assert!(node(c.0).and_then(|n| n.label().map(|l| !l.is_empty())).unwrap_or(false), "each post of {title} has a name");
        }
        let input = node(k * SCOPE + 110_001).unwrap_or_else(|| panic!("the reply box of {title}"));
        assert!(input.label().is_some(), "its reply box's field has a name");
    }
    assert!(!nodes.iter().any(|(id, _)| (100_000..120_000).contains(id)), "no thread view left at the window's own ids");

    // a click from the tree on the left panel's first drawn post (one off screen has another id once it's drawn): it's
    // selected there, and the right one has none selected
    let drawn = |id: &NodeId| (100_100..109_000).contains(&(id.0 % SCOPE));
    let first = *node(scopes[0] * SCOPE + 100_000).unwrap().children().iter().find(|c| drawn(c)).expect("a drawn post on the left");
    let click = ActionRequest { action: Action::Click, target_tree: TreeId::ROOT, target_node: first, data: None };
    s.cx.update(|window, cx| a11y::perform(cx, window, click));
    s.draw();
    let nodes = s.nodes();
    let selected = |k: u64| nodes.iter().filter(|(id, n)| id / SCOPE == k && n.role() == Role::ListItem && n.is_selected() == Some(true)).map(|(id, _)| NodeId(*id)).collect::<Vec<_>>();
    assert_eq!(selected(scopes[0]), [first], "the left panel's post is selected");
    assert!(selected(scopes[1]).is_empty(), "nothing in the right panel");

    // one panel again: the thread is back at the window's own ids
    s.press("cmd+w");
    assert_eq!(s.panels().len(), 1);
    let nodes = s.nodes();
    assert!(nodes.iter().any(|(id, _)| *id == 100_000), "the posts at 100_000");
    assert!(!nodes.iter().any(|(id, _)| *id >= SCOPE), "no scoped ids with one panel");
}

/// paneldrag: every kind of panel (an empty one, a thread, Project, Workflows, Traces), opened right of the thread and
/// picked up by its bar, lands on the thread's left half; Esc mid-drag leaves the panels as they were
#[gpui::test]
fn g_paneldrag_every_panel(cx: &mut TestAppContext) {
    use gpui::{Modifiers, MouseButton, point, px};
    let mut s = harness::open(cx);
    in_the_posts(&mut s, 1);
    let kinds = |s: &mut harness::Smoke| s.panels().into_iter().map(|t| panel_kind(s, t)).collect::<Vec<_>>();
    let rect = |s: &mut harness::Smoke, t: u64| {
        s.read(|r| r.rects.borrow().get(&panels::panel_node(t, panels::P_PANEL)).copied()).expect("the panel is drawn")
    };
    // from the middle of the dragged panel's bar to the left edge of the thread's
    let drag = |s: &mut harness::Smoke, moved: u64, onto: u64, esc: bool| {
        let (m, o) = (rect(s, moved), rect(s, onto));
        let from = point(m.center().x, m.top() + px(8.));
        let to = point(o.left() + px(12.), o.center().y);
        let none = Modifiers::default();
        s.cx.simulate_mouse_down(from, MouseButton::Left, none);
        s.cx.simulate_mouse_move(point(from.x - px(10.), from.y + px(2.)), Some(MouseButton::Left), none);
        s.draw();
        s.cx.simulate_mouse_move(to, Some(MouseButton::Left), none);
        s.draw();
        if esc {
            s.press("escape");
        }
        s.cx.simulate_mouse_up(to, MouseButton::Left, none);
        s.draw();
    };
    for (pick, kind) in [("", "picker"), ("1", "thread"), ("2", "project"), ("w o r k enter", "workflows"), ("t r a enter", "traces")] {
        s.press("ctrl+w>v");
        if !pick.is_empty() {
            s.press(pick);
        }
        let row = s.panels();
        assert_eq!(kinds(&mut s), ["thread", kind], "{kind} opened right of the thread");
        drag(&mut s, row[1], row[0], false);
        assert_eq!(kinds(&mut s), [kind, "thread"], "{kind}, dragged by its bar, landed on the thread's left");
        assert_eq!(s.read(|r| r.panels.drop_at), None);
        s.update(|r, _| r.panels.tiles.focus(row[1]));
        s.press("cmd+w");
        assert_eq!(kinds(&mut s), ["thread"], "{kind} closed");
    }
    s.press("ctrl+w>v");
    let row = s.panels();
    drag(&mut s, row[1], row[0], true);
    assert_eq!(kinds(&mut s), ["thread", "picker"], "Esc mid-drag: nothing moved");
}

/// 8d. full screen: ⌃⌘F puts the window in full screen and back (the View menu's Toggle Full Screen). Several panels go
/// up into the window's header, but not in full screen: there they stay under the toolbar's band, and go up again after
/// (MainWindow.swift's panelsReachTop; the Swift keys-smoke's 8d checks the same)
#[gpui::test]
fn s08d_full_screen_panels(cx: &mut TestAppContext) {
    let mut s = harness::open(cx);
    in_the_posts(&mut s, 1);
    s.press("ctrl+w>v");
    let row = s.panels();
    let tops = |s: &mut harness::Smoke| {
        row.iter()
            .map(|t| s.read(|r| r.rects.borrow().get(&panels::panel_node(*t, panels::P_PANEL)).map(|b| f32::from(b.top()))).expect("drawn"))
            .collect::<Vec<_>>()
    };
    let full = |s: &mut harness::Smoke| s.cx.update(|window, _| window.is_fullscreen());
    let before = tops(&mut s);
    assert!(!full(&mut s));
    s.press("ctrl+cmd+f");
    assert!(full(&mut s), "⌃⌘F: full screen");
    let band = next_theme::tokens::Shell::TOOLBAR;
    let in_full = tops(&mut s);
    assert!(in_full.iter().zip(&before).all(|(t, b)| (t - (b + band)).abs() < 1.), "in full screen, under the band: {in_full:?}, before {before:?}");
    s.press("ctrl+cmd+f");
    assert!(!full(&mut s), "⌃⌘F again: back");
    assert_eq!(tops(&mut s), before, "and after");
}

/// 8c (2). an empty panel moves as any other: ⌃⇧⌘← from its picker; a click on its bar's × closes it
#[gpui::test]
fn s08c_empty_panel_moves(cx: &mut TestAppContext) {
    let mut s = harness::open(cx);
    in_the_posts(&mut s, 1);
    s.press("ctrl+w>v");
    let blank = s.focused_panel();
    assert_eq!(s.focused().0, panels::panel_node(blank, panels::P_FIELD), "its picker's field has the keys");
    let kinds = |s: &mut harness::Smoke| s.panels().into_iter().map(|t| panel_kind(s, t)).collect::<Vec<_>>();
    assert_eq!(kinds(&mut s), ["thread", "picker"]);
    s.press("ctrl+shift+cmd+left");
    assert_eq!(kinds(&mut s), ["picker", "thread"], "⌃⇧⌘← moved it left");
    let moved = s.focused_panel();
    assert_eq!(panel_kind(&mut s, moved), "picker", "the keys went with it");
    let x = s.read(|r| r.rects.borrow().get(&panels::panel_node(moved, panels::P_CLOSE)).copied()).expect("its bar's × is drawn");
    s.cx.simulate_click(x.center(), gpui::Modifiers::none());
    s.draw();
    assert_eq!(kinds(&mut s), ["thread"], "its × closed it");
}

/// 8d (2). a picker's numbers pick its rows: 5 is Project as it opens; 1 is Thread with the keys back in the panel
#[gpui::test]
fn s08d_picker_numbers(cx: &mut TestAppContext) {
    let mut s = harness::open(cx);
    in_the_posts(&mut s, 1);
    s.press("ctrl+w>v");
    let numbered = s.focused_panel();
    s.press("5");
    assert_eq!(panel_kind(&mut s, numbered), "project", "5: Project (VEL-212's order)");
    s.press("cmd+w");
    assert_eq!(s.panels().len(), 1, "⌘W closes it");
    s.press("ctrl+w>v");
    let again = s.focused_panel();
    s.press("ctrl+w>h");
    s.press("ctrl+w>l");
    assert_eq!(s.focused_panel(), again, "the keys back in the empty panel");
    s.press("1");
    assert_eq!(panel_kind(&mut s, again), "thread", "1: Thread");
}

// ---- 5, 7, 8, 8f, 11: the terminal beside the thread (vel29/term2's: Next's terminal is beside the panels, on the
// window's right, as the SwiftUI app's terminal panel is beside the thread)

/// Show Terminal (⌃`) in the open thread: the terminal beside it, with the keys.
#[cfg(target_os = "macos")]
fn terminal_beside(s: &mut harness::Smoke) -> gpui::Entity<next_terminal::TerminalPane> {
    s.press("ctrl+`");
    s.cx.update(|window, cx| next_terminal::focused(window, cx)).expect("⌃`: the terminal beside the thread has the keys")
}

#[cfg(target_os = "macos")]
fn terminal_has_keys(s: &mut harness::Smoke) -> bool {
    s.cx.update(|window, cx| next_terminal::focused(window, cx)).is_some()
}

/// 5. a terminal with the keys keeps ⌃W and ⌃C, and ⌘D still splits
#[cfg(target_os = "macos")]
#[gpui::test]
fn s05_terminal_keeps_ctrl_w_and_ctrl_c(cx: &mut TestAppContext) {
    let mut s = harness::open(cx);
    in_the_posts(&mut s, 1);
    terminal_beside(&mut s);
    let n = s.panels().len();
    s.press("ctrl+w");
    assert!(s.read(|r| r.keys.pending.is_none()), "⌃W is the shell's: no ⌃W waits in the window");
    s.press("v");
    s.press("ctrl+c");
    assert_eq!(s.panels().len(), n, "⌃W v opened no panel");
    assert!(terminal_has_keys(&mut s), "the terminal keeps the keys through ⌃W and ⌃C");
    s.press("cmd+d");
    assert_eq!(s.panels().len(), n + 1, "⌘D still opens a panel");
}

/// 5b (Next's own, VEL-174). a terminal typed in, then Done: it lets go of the keys, and the reply box types again.
/// (The window's AppKit half, where the keys went to the window itself, needs a real window: next-terminal's mac demo
/// self-test, step 12.)
#[cfg(target_os = "macos")]
#[gpui::test]
fn s05b_typing_after_a_terminal_is_done(cx: &mut TestAppContext) {
    let mut s = harness::open(cx);
    in_the_posts(&mut s, 1);
    let pane = terminal_beside(&mut s);
    s.type_text("ls");
    assert!(terminal_has_keys(&mut s) && !s.typing(), "the terminal has the keys while it's typed in");
    s.with_window(|r, window, cx| r.run("terminal.done", window, cx));
    s.draw();
    assert_eq!(s.cx.read_entity(&pane, |p, _| p.phase().clone()), next_terminal::Phase::Done);
    assert!(!terminal_has_keys(&mut s), "Done: the terminal let go of the keys");
    s.press("opt+cmd+r");
    assert!(s.typing(), "⌥⌘R: the reply box has the keys");
    s.type_text("hi");
    assert_eq!(s.reply_text(), "hi", "and typing goes in it");
}

/// 7 (the terminal's part). your ⌥H from the terminal moves the keys to the panel left of it, and isn't the
/// terminal's; ⌃W stays the shell's
#[cfg(target_os = "macos")]
#[gpui::test]
fn s07_your_opt_h_from_a_terminal(cx: &mut TestAppContext) {
    let mut s = harness::open(cx);
    s.your_keys(&OPT_H_L);
    in_the_posts(&mut s, 1);
    let thread = s.thread();
    let pane = terminal_beside(&mut s);
    s.press("ctrl+w");
    assert!(terminal_has_keys(&mut s) && s.read(|r| r.keys.pending.is_none()), "⌃W stays the shell's");
    s.press("escape");
    let keys_before = s.cx.read_entity(&pane, |p, _| p.stats.keys.len());
    s.press("opt+h");
    assert!(!terminal_has_keys(&mut s), "⌥H took the keys from the terminal");
    assert_eq!((s.area(), s.thread()), (Area::Thread, thread), "to the thread's panel, left of the terminal");
    assert!(!s.typing(), "its posts, as the keys came from them");
    assert_eq!(s.cx.read_entity(&pane, |p, _| p.stats.keys.len()), keys_before, "⌥H wasn't the terminal's");
    s.press("j");
    assert!(s.read(|r| r.post_ix).is_some(), "the posts take j again");
}

/// 8 (the terminal's part). two threads side by side, the right one's reply box typing; the terminal takes the keys,
/// then ⌥H from it: typing goes on in the reply box of the thread left of the terminal
#[cfg(target_os = "macos")]
#[gpui::test]
fn s08_from_a_terminal_to_the_left_reply_box(cx: &mut TestAppContext) {
    let mut s = harness::open(cx);
    s.your_keys(&OPT_H_L);
    in_the_posts(&mut s, 2);
    s.press("ctrl+w>v");
    s.press("1");
    s.update(|r, _| r.open_item(1));
    let east = s.panels()[1];
    let east_thread = s.thread();
    s.press("opt+cmd+r");
    s.type_text("a");
    let east_box = s.read(|r| r.reply.entity_id());
    terminal_beside(&mut s);
    assert!(!s.typing(), "the terminal has the keys, not the reply box");
    s.press("opt+h");
    assert!(!terminal_has_keys(&mut s));
    assert_eq!((s.focused_panel(), s.thread()), (east, east_thread), "the thread left of the terminal");
    assert!(s.typing() && s.read(|r| r.reply.entity_id()) == east_box, "its reply box has the keys again");
    s.type_text("b");
    assert_eq!(s.reply_text(), "ab", "typing goes on where it was");
}

/// 8f. an agent's terminal from its thread: velocity posts in Planning, so Show Terminal opens their session beside
/// it, read-only, with Take over; Take over gives it your keys, Give back takes them away again
#[cfg(target_os = "macos")]
#[gpui::test]
fn s08f_agent_terminal_beside_its_thread(cx: &mut TestAppContext) {
    let mut s = harness::open(cx);
    s.update(|r, _| {
        let ch = "ch_28818".to_string();
        r.open_place(Place::Channel(ch));
        let ix = r.items.iter().position(|i| i.thread.as_deref() == Some("ch_28818")).expect("Planning");
        r.open_item(ix);
        r.area = Area::List;
    });
    let pane = terminal_beside(&mut s);
    let (kind, on, title) = s.cx.read_entity(&pane, |p, _| (p.kind(), p.keys_on(), p.title()));
    assert_eq!((kind, on), (next_terminal::Kind::Session, false), "an agent's session, read-only");
    assert_eq!(title, "@velocity's session");
    let button = |s: &mut harness::Smoke, name: &str| s.nodes().into_iter().any(|(id, n)| (140_000..150_000).contains(&id) && n.label() == Some(name));
    assert!(button(&mut s, "Take over") && !button(&mut s, "Give back"), "its header offers Take over");
    s.with_window(|r, window, cx| r.run("terminal.take_over", window, cx));
    assert!(s.cx.read_entity(&pane, |p, _| p.keys_on()), "Take over: your keys go to the session");
    assert!(button(&mut s, "Give back"), "and the header offers Give back");
    s.with_window(|r, window, cx| r.run("terminal.give_back", window, cx));
    assert!(!s.cx.read_entity(&pane, |p, _| p.keys_on()), "Give back: read-only again");
}

/// 11. ⌘= ⌘- ⌘0 in a terminal size its font, not the window
#[cfg(target_os = "macos")]
#[gpui::test]
fn s11_terminal_font_zoom(cx: &mut TestAppContext) {
    let mut s = harness::open(cx);
    in_the_posts(&mut s, 1);
    let pane = terminal_beside(&mut s);
    let zoom = s.read(|r| r.zoom);
    for (k, own) in [("cmd+=", "terminal.font_bigger"), ("cmd+-", "terminal.font_smaller"), ("cmd+0", "terminal.font_reset")] {
        s.press(k);
        assert_eq!(s.cx.read_entity(&pane, |p, _| p.stats.last_action.clone()).as_deref(), Some(own), "{k} is the terminal's");
        assert_eq!(s.read(|r| r.zoom), zoom, "{k}: the window's zoom stays");
    }
}

#[cfg(not(target_os = "macos"))]
needs! {
    /// 5. a terminal with the keys keeps ⌃W and ⌃C, and ⌘D still splits
    s05_terminal_keeps_ctrl_w_and_ctrl_c => "the terminal is the Mac's (Ghostty's view)";
    /// 7 (the terminal's part). ⌥H from a terminal moves the keys and isn't typed there; ⌃W stays the shell's
    s07_your_opt_h_from_a_terminal => "the terminal is the Mac's (Ghostty's view)";
    /// 8 (the terminal's part). ⌥H from a terminal: typing goes on in the left thread's reply box
    s08_from_a_terminal_to_the_left_reply_box => "the terminal is the Mac's (Ghostty's view)";
    /// 8f. an agent's terminal from its thread is read-only with Take over / Give back
    s08f_agent_terminal_beside_its_thread => "the terminal is the Mac's (Ghostty's view)";
    /// 11. ⌘= ⌘0 in a terminal size its font, not the app
    s11_terminal_font_zoom => "the terminal is the Mac's (Ghostty's view)";
}

// ---- refs: Open a Reference… (⌥⌘L), its thread and channel parts (Refs.swift)

/// refs (1). ⌥⌘L on a row of the Inbox lists what it names, its channel, once; the picker's field has the keys and the
/// tree's focus; ↩ opens the channel, the keys in its posts
#[gpui::test]
fn g_refs_row_names_its_channel_once(cx: &mut TestAppContext) {
    use pointman_next::root::refs::{A_REFS, A_REFS_FIELD, A_REFS_ROW0, Level, Target};
    let mut s = harness::open(cx);
    s.inbox_with(2);
    s.press("g g");
    let row_thread = s.thread().expect("the row's thread is open");
    assert_eq!(s.area(), Area::List);
    s.press("opt+cmd+l");
    let refs = s.read(|r| r.refs.clone()).expect("⌥⌘L: the picker is up");
    assert_eq!(refs.level, Level::Row);
    assert_eq!(refs.targets.iter().map(|t| t.target.clone()).collect::<Vec<_>>(), [Target::Channel(row_thread.clone())], "its channel, once");
    // the tree: a dialog named for the row, its field with the focus, its rows named
    let nodes = s.nodes();
    let label = |id: u64| nodes.iter().find(|(n, _)| *n == id).and_then(|(_, n)| n.label().map(str::to_string));
    assert_eq!(label(A_REFS), Some(format!("Open a Reference: {}", refs.title)));
    assert_eq!(s.focused().0, A_REFS_FIELD, "its field has the keys");
    assert_eq!(label(A_REFS_ROW0), Some(format!("1 {}, Channel", refs.targets[0].title)));
    // keys in the picker aren't the list's: j is typed, ⌫ takes it back
    let item = s.read(|r| r.item_ix);
    s.press("j");
    assert_eq!((s.read(|r| r.refs.as_ref().map(|x| x.query.clone())), s.read(|r| r.item_ix)), (Some("j".to_string()), item), "j is typed in its field");
    s.press("backspace");
    s.press("enter");
    assert!(s.read(|r| r.refs.is_none()), "↩ closed the picker");
    assert_eq!((s.place(), s.thread(), s.area()), (Place::Channel(row_thread.clone()), Some(row_thread), Area::Thread), "and opened it, the keys in its posts");
}

/// refs (3). a selected post's machine: ⌥⌘L on it is "<author>'s post", its author first (whose profile isn't in Next
/// yet: its row says so, and ↩ on it leaves the picker up), then its machine; typing the machine's name and ↩ opens the
/// Machines panel at it
#[gpui::test]
fn g_refs_post_machine_opens_machines_at_it(cx: &mut TestAppContext) {
    use pointman_next::root::refs::{A_REFS_ROW0, Level, Target};
    let mut s = harness::open(cx);
    // Updates, whose agents post from mac-m4
    let thread = "ch_17421";
    let ix = s.update(|r, _| {
        let ch = thread.to_string();
        r.open_place(Place::Channel(ch));
        let item = r.items.iter().position(|i| i.thread.as_deref() == Some(thread)).expect("Updates in its channel");
        r.open_item(item);
        r.board.borrow().posts(thread).iter().position(|p| p.machine.as_option().is_some_and(|m| m.name == "mac-m4")).expect("a post from mac-m4")
    });
    s.update(|r, _| {
        r.post_ix = Some(ix);
        r.area = Area::Thread;
    });
    s.draw();
    let author = s.read(|r| r.board.borrow().posts(thread)[ix].author.as_option().map(|a| a.name.clone())).expect("its author");
    s.press("opt+cmd+l");
    let refs = s.read(|r| r.refs.clone()).expect("⌥⌘L on a selected post: the picker is up");
    assert_eq!((refs.level, refs.title.as_str()), (Level::Post, format!("{author}'s post").as_str()));
    assert!(matches!(&refs.targets[0].target, Target::Member(_)), "its author first: {:?}", refs.targets);
    assert_eq!(refs.targets[1].target, Target::Machine("mac-m4".into()), "then its machine");
    let row = s.nodes().into_iter().find(|(id, _)| *id == A_REFS_ROW0).and_then(|(_, n)| n.label().map(str::to_string));
    assert_eq!(row, Some(format!("1 {author}, Profile")), "the author's row opens their profile (someones_profile_opens_beside_the_thread)");
    for k in ["m", "a", "c"] {
        s.press(k);
    }
    assert_eq!(s.read(|r| r.refs.as_ref().map(|x| x.rows().len())), Some(1), "mac finds its machine");
    s.press("enter");
    assert!(s.read(|r| r.refs.is_none()), "↩ closed the picker");
    let at = s.update(|r, cx| match r.panels.focused_panel() {
        Some(panels::Panel::Machines(v)) => Some(v.read(cx).at.clone()),
        _ => None,
    });
    assert_eq!(at, Some(Some(next_machines::Stop::Machine("mac-m4".into()))), "the Machines panel has the keys, at mac-m4");
    assert_eq!(s.area(), Area::Thread, "in the panels");
}

/// refs (5). no post selected, the reply box with the keys: ⌥⌘L lists the thread's header, its channel first; Esc gives
/// the keys back to the reply box; ↩ opens the channel, the keys in its posts
#[gpui::test]
fn g_refs_header_names_its_channel_first(cx: &mut TestAppContext) {
    use pointman_next::root::refs::{Level, Target};
    let mut s = harness::open(cx);
    s.inbox_with(2);
    s.update(|r, _| r.open_item(1));
    let channel = s.thread().expect("the second one, open");
    s.press("opt+cmd+r");
    assert!(s.typing());
    s.press("opt+cmd+l");
    let refs = s.read(|r| r.refs.clone()).expect("⌥⌘L from the reply box: the picker is up");
    assert_eq!(refs.level, Level::Header);
    assert_eq!(refs.targets[0].target, Target::Channel(channel.clone()), "the header's channel first");
    assert!(!s.typing(), "the picker has the keys, not the reply box");
    s.press("escape");
    assert!(s.read(|r| r.refs.is_none()) && s.typing(), "Esc: the reply box has the keys again");
    s.press("opt+cmd+l");
    s.press("enter");
    assert!(s.read(|r| r.refs.is_none()), "↩ closed the picker");
    assert_eq!((s.place(), s.thread(), s.area()), (Place::Channel(channel.clone()), Some(channel), Area::Thread), "the channel, the keys in its posts");
}

/// refs (typing and numbers). typed words find a reference by its words or kind, its number kept; a number with
/// nothing typed opens that row
#[gpui::test]
fn g_refs_typed_words_and_numbers(cx: &mut TestAppContext) {
    use pointman_next::root::refs::Target;
    let mut s = harness::open(cx);
    let channel = s.inbox_with(2);
    s.press("g g");
    s.press("opt+cmd+l");
    s.press("c h a n");
    let rows = s.read(|r| r.refs.as_ref().map(|x| x.rows().into_iter().map(|(n, t)| (n, t.target.clone())).collect::<Vec<_>>()));
    assert_eq!(rows, Some(vec![(1, Target::Channel(channel.clone()))]), "chan finds the channel by its kind");
    s.press("escape");
    s.press("opt+cmd+l");
    s.press("1");
    assert_eq!((s.place(), s.thread()), (Place::Channel(channel.clone()), Some(channel)), "1 with nothing typed opened the channel");

    // a click from the tree on a row opens it too (agent-desktop's way in)
    let next = s.inbox_with(1);
    s.press("g g");
    s.press("opt+cmd+l");
    let click = next_ui::accesskit::ActionRequest {
        action: next_ui::accesskit::Action::Click,
        target_tree: next_ui::accesskit::TreeId::ROOT,
        target_node: next_ui::accesskit::NodeId(pointman_next::root::refs::A_REFS_ROW0),
        data: None,
    };
    s.cx.update(|window, cx| next_ui::a11y::perform(cx, window, click));
    s.draw();
    assert!(s.read(|r| r.refs.is_none()), "the click closed the picker");
    assert_eq!((s.place(), s.thread()), (Place::Channel(next.clone()), Some(next)), "and opened row 1, the channel");
}

/// refs (the rest). the sidebar's references (you, from its foot) need profiles: no picker, the status says why. A
/// selected post's open one (its author, whose row says profiles aren't here yet)
#[gpui::test]
fn g_refs_says_why_where_it_has_none(cx: &mut TestAppContext) {
    use pointman_next::root::refs::{Level, Target};
    let mut s = harness::open(cx);
    s.press("opt+cmd+l");
    assert!(s.read(|r| r.refs.is_none()), "the sidebar: no picker");
    assert!(s.read(|r| r.status.contains("profiles")), "the status says why: {}", s.read(|r| r.status.clone()));
    in_the_posts(&mut s, 1);
    s.press("j");
    assert!(s.read(|r| r.post_ix).is_some());
    s.press("opt+cmd+l");
    let refs = s.read(|r| r.refs.clone()).expect("a selected post: the picker is up");
    assert_eq!(refs.level, Level::Post);
    assert!(refs.targets.iter().all(|t| !matches!(t.target, Target::Channel(_))), "the post's own references");
}

// ---- 4. ⌘B (main.swift:4489)

/// 4. ⌘B hides the sidebar and shows it again, in the tree too. Every frame's tree goes through macOS's adapter's
/// consumer (the harness's `draw`): the one after ⌘B made it panic and the app abort, the hidden sidebar's nodes still
/// sent with nothing listing them.
#[gpui::test]
fn s04_cmd_b_hides_and_shows_the_sidebar(cx: &mut TestAppContext) {
    let mut s = harness::open(cx);
    let place = s.place();
    let sidebar = |s: &mut harness::Smoke| s.nodes().iter().any(|(_, n)| n.label() == Some("Sidebar"));
    assert!(s.read(|r| r.sidebar_shown));
    assert!(sidebar(&mut s), "the sidebar is in the tree");
    s.press("cmd+b");
    assert!(!s.read(|r| r.sidebar_shown), "⌘B hides the sidebar");
    assert!(!sidebar(&mut s), "and the tree has no sidebar");
    assert_ne!(s.area(), Area::Sidebar, "the keys leave the hidden sidebar");
    s.press("cmd+b");
    assert!(s.read(|r| r.sidebar_shown), "⌘B shows it again");
    assert!(sidebar(&mut s), "in the tree too");
    assert_eq!(s.place(), place, "and nothing else moved");
}

// ---- 11. the View menu as a browser's (main.swift:5007)

/// 11. its items in order, each with its title
#[gpui::test]
fn s11_the_view_menu(cx: &mut TestAppContext) {
    let _ = cx;
    let view = crate::menus::layout(&[], "Start a Call…").into_iter().find(|(t, _)| *t == "View").expect("a View menu").1;
    let groups: Vec<Vec<String>> = view.split(|i| i.is_none()).map(|g| g.iter().flatten().map(|(_, id)| id.clone()).collect()).collect();
    assert_eq!(
        groups,
        [
            vec!["view.refresh", "view.force_reload"],
            vec!["view.full_screen"],
            vec!["view.actual_size", "view.zoom_in", "view.zoom_out"],
            vec!["view.terminal", "terminal.let_agent", "terminal.take_back", "screen.control", "view.sidebar"],
        ]
        .map(|g| g.into_iter().map(String::from).collect::<Vec<_>>()),
        "Reload, Force Reload | Full Screen | Actual Size, Zoom In, Zoom Out | the terminal's, the sidebar"
    );
    let titles: Vec<&str> = view.iter().flatten().take(6).map(|(t, _)| t.as_str()).collect();
    assert_eq!(
        titles,
        ["Reload", "Force Reload", "Toggle Full Screen", "Actual Size", "Zoom In", "Zoom Out"],
        "its titles, as the Mac app's"
    );
}

/// 11. the keys that made room for it: ⇧⌘R force reloads, ⌃⌘F full screen, ⌘= ⇧⌘= ⌘- ⌘0 zoom, ⌥⌘R replies, ⇧⌘I inbox
#[gpui::test]
fn s11_the_view_keys(cx: &mut TestAppContext) {
    let mut s = harness::open(cx);
    let does = |s: &mut harness::Smoke, key: &str| -> String {
        let stroke = Stroke::parse(key).expect("a key");
        s.update(|r, _| match r.keys.feed(&stroke, "window", false, false, Instant::now()) {
            Outcome::Act(id) => id,
            _ => "nothing".into(),
        })
    };
    let ids: Vec<String> = ["shift+cmd+r", "ctrl+cmd+f", "cmd+=", "shift+cmd+=", "cmd+-", "cmd+0", "opt+cmd+r", "shift+cmd+i"]
        .iter()
        .map(|k| does(&mut s, k))
        .collect();
    assert_eq!(
        ids,
        [
            "view.force_reload",
            "view.full_screen",
            "view.zoom_in",
            "view.zoom_in",
            "view.zoom_out",
            "view.actual_size",
            "thread.reply",
            "go.inbox"
        ]
    );
}

/// 11. the whole app zooms by its steps: ⌘= ⇧⌘= ⌘- ⌘- ⌘0, then up to its biggest
#[gpui::test]
fn s11_zoom_steps(cx: &mut TestAppContext) {
    let mut s = harness::open(cx);
    s.update(|r, _| r.zoom = 1.0);
    let mut seen = vec![];
    for k in ["cmd+=", "shift+cmd+=", "cmd+-", "cmd+-", "cmd+0"] {
        s.press(k);
        seen.push(s.read(|r| r.zoom));
    }
    assert_eq!(seen, [1.125, 1.25, 1.125, 1.0, 1.0], "⌘= ⇧⌘= ⌘- ⌘- ⌘0");
    for _ in 0..8 {
        s.press("cmd+=");
    }
    assert_eq!(s.read(|r| r.zoom), 2.0, "it stops at 200%");
    s.press("cmd+0");
    assert_eq!(s.read(|r| r.zoom), 1.0, "⌘0 is Actual Size");
}

/// the lead of the last checks (clicks at a zoom). at 150% a click on a thread row's words opens it, and one on a
/// sidebar row opens its place: what's drawn and what's clicked agree. The sidebar row is the lowest one on screen with
/// another place: at 150% the sidebar's channels are under its foot, scrolled out of sight (its rows 28 pt apart, the
/// search field over them), and a click there isn't on anything drawn
#[gpui::test]
fn s13x_clicks_at_150(cx: &mut TestAppContext) {
    use pointman_next::root::{A_SIDE_MAC, A_SIDE_ROW, A_THREAD_ROW};
    let mut s = harness::open(cx);
    s.settings("zoom = 1.5\n");
    assert_eq!(s.read(|r| r.zoom), 1.5, "the window at 150%");
    s.inbox_with(3);
    let rect = |s: &mut harness::Smoke, id: u64| s.read(|r| r.rects.borrow().get(&id).copied());
    let row = rect(&mut s, A_THREAD_ROW + 2).expect("the third thread row is drawn");
    s.cx.simulate_click(row.center(), gpui::Modifiers::none());
    s.draw();
    assert_eq!(s.read(|r| r.item_ix), Some(2), "a click on the third row's words opened it");
    let here = s.place();
    // the foot's first line ("Mac online") is under the foot's hairline: a row ending over it is on screen
    let foot = rect(&mut s, A_SIDE_MAC).expect("the sidebar's foot is drawn");
    let places: Vec<(usize, Place)> = s.read(|r| r.rows.iter().enumerate().filter_map(|(i, x)| x.place().filter(|p| **p != here).map(|p| (i, p.clone()))).collect());
    let (place, side) = places
        .into_iter()
        .filter_map(|(i, p)| rect(&mut s, A_SIDE_ROW + i as u64).filter(|b| b.bottom() <= foot.top()).map(|b| (p, b)))
        .last()
        .expect("a sidebar row with another place, on screen");
    s.cx.simulate_click(side.center(), gpui::Modifiers::none());
    s.draw();
    assert_eq!(s.place(), place, "a click on a sidebar row opened its place");
}

/// 11. ⌥⌘R goes to the reply box from the list; ⇧⌘I opens the inbox
#[gpui::test]
fn s11_opt_cmd_r_replies_and_shift_cmd_i_is_the_inbox(cx: &mut TestAppContext) {
    let mut s = harness::open(cx);
    s.a_channel();
    s.press("opt+cmd+r");
    assert!(s.typing(), "⌥⌘R: the reply box has the keys");
    s.press("escape");
    s.press("shift+cmd+i");
    assert_eq!(s.place(), Place::Inbox, "⇧⌘I: the inbox");
}

needs! {
    /// 12. text in a post selects with the mouse and copies; y copies the post; a table copies tab-separated
    s12_select_and_copy_post_text => "needs text selection in posts and post.copy_text (y)";
    /// 13. Needs you's records: j through posts and records, ↩ presses a record's button, e keeps or dismisses
    s13_needs_you_records_by_keys => "needs Needs you's records (need records, needs.complete, list.done)";
    /// the lead of the last checks (the rest): the sidebar's look in a window behind others
    s13x_sidebar_look_behind_other_windows => "needs a window behind others and its look read from a frame (a test window is always in front): the Air's";
}

/// Needs you with the fixture's three approvals (a command, a read card, an upgrade card) and the keys (VEL-105).
fn needs_you_with_approvals(cx: &mut TestAppContext) -> harness::Smoke<'_> {
    let mut s = harness::open(cx);
    s.fixture.borrow_mut().approvals = next_board::approvals::FixtureApprovals::new(next_board::unix_now());
    s.with_window(|r, window, cx| r.open_side_panel(pointman_next::sidebar::SidePanel::NeedsYou, window, cx));
    s.update(|r, _| r.area = Area::Thread);
    s.draw();
    s
}

/// 14. an approval by keys (main.swift:5556): j onto its card in Needs you, ↩ approves it after the owner's check (the
/// fixture's stand-in, which keeps what it was asked), ⌫ denies the next with no check, e dismisses a decided one
#[gpui::test]
fn s14_approvals_by_keys(cx: &mut TestAppContext) {
    use next_board::Board as _;
    use next_board::approvals as rules;
    let mut s = needs_you_with_approvals(cx);
    s.press("j");
    s.press("enter");
    assert_eq!(s.fixture.borrow().approvals.decided, vec![(rules::FIXTURE_COMMAND.to_string(), true)], "↩ approves the newest");
    assert_eq!(
        s.fixture.borrow().approvals.checks,
        vec!["let mac-m4 run pm post ch_28818 \"Release 19 is out\" as you".to_string()],
        "after the owner's check"
    );
    s.press("j");
    s.press("delete");
    assert_eq!(s.fixture.borrow().approvals.decided.last(), Some(&(rules::FIXTURE_READ.to_string(), false)), "⌫ denies the next");
    assert_eq!(s.fixture.borrow().approvals.checks.len(), 1, "with no check");
    s.press("e");
    assert!(s.fixture.borrow().approvals.kept.get(rules::FIXTURE_READ).is_none(), "e dismisses the decided one");
    // (Swift's run ends with none waiting; the fixture's upgrade card still waits, as Next sends those to the Pointman
    // app for now)
    assert_eq!(s.fixture.borrow().approvals_waiting(), 1);
}

// ---- KEYS_SMOKE_ONLY groups

/// sidebar: gg j k ⇧G move on the sidebar and open what they land on (a panel's row they only point at); f folds a
/// heading; ⌥⌘1 takes the keys back
#[gpui::test]
fn g_sidebar_keys(cx: &mut TestAppContext) {
    let mut s = harness::open(cx);
    let home = s.place();
    s.press("g>g");
    assert_eq!(s.sidebar_row(), "Today", "gg: the top");
    s.press("j");
    // Inbox opens its list in a panel (MainWindow.swift:739, a panelRow): the keys only point at it
    assert_eq!((s.sidebar_row(), s.place()), ("Inbox".into(), home.clone()), "j moves down onto Inbox, which it only points at");
    s.press("k");
    assert_eq!((s.sidebar_row(), s.place()), ("Today".into(), home.clone()), "k moves up onto Today, a panel's row too");
    s.press("shift+g");
    let last = s.read(|r| crate::sidebar::last(&r.rows));
    assert_eq!(s.read(|r| r.cursor), last, "⇧G: the bottom");
    let board =
        s.read(|r| r.rows.iter().position(|row| matches!(row, crate::sidebar::Row::Heading { id, .. } if id == "board")).expect("Board"));
    let before = s.read(|r| r.rows.len());
    s.update(|r, _| r.cursor = board);
    s.press("f");
    assert!(s.read(|r| r.rows.len()) < before, "f folds Board");
    s.press("f");
    assert_eq!(s.read(|r| r.rows.len()), before, "f unfolds it");
    s.a_channel();
    s.press("opt+cmd+1");
    assert_eq!(s.area(), Area::Sidebar, "⌥⌘1: the sidebar has the keys");
    s.press("opt+cmd+2");
    assert_eq!(s.area(), Area::Thread, "⌥⌘2: a channel has no list (MB-821), so its posts have them");
    s.inbox_with(1);
    s.press("opt+cmd+1");
    s.press("opt+cmd+2");
    assert_eq!(s.area(), Area::List, "⌥⌘2: the Inbox's list has them");
}

/// navkeys (the columns' part): h from the Inbox's list to the sidebar, l into a channel's posts (it has no list); ⌥⌘↑ selects a post; Esc from the posts to the
/// reply box and Esc from the reply box back to the posts
#[gpui::test]
fn g_navkeys_columns(cx: &mut TestAppContext) {
    let mut s = harness::open(cx);
    let channel = s.inbox_with(1);
    s.press("h");
    assert_eq!(s.area(), Area::Sidebar, "h: from the list to the sidebar");
    s.update(|r, _| r.cursor = r.rows.iter().position(|row| row.place() == Some(&Place::Channel(channel.clone()))).unwrap());
    s.press("l");
    assert_eq!((s.area(), s.place()), (Area::Thread, Place::Channel(channel)), "l: into the channel's posts");
    s.press("opt+cmd+up");
    assert_eq!(s.area(), Area::Thread, "⌥⌘↑: a post is selected");
    let last = s.read(|r| r.posts.len().checked_sub(1));
    assert_eq!(s.read(|r| r.post_ix), last, "the newest");
    s.press("k");
    assert_eq!(s.read(|r| r.post_ix), last.map(|i| i.saturating_sub(1)), "k: the one before");
    s.press("escape");
    assert!(s.typing(), "Esc on a post: the reply box");
    s.press("escape");
    assert!(!s.typing() && s.area() == Area::Thread, "Esc in the reply box: back to the posts");
}

/// navkeys (the side threads' part, NavKeys.swift's 3, 5 and 6): ↩ on a post with a side thread opens it beside the
/// thread to read, its newest reply picked, and ↩ on that reply answers in its box; Esc in its box goes up to its posts,
/// k the newest; ↩ on a post with none starts one, typing; Esc lets a ring go and ↩ is the post's again (its side
/// thread); in a side thread l rings a reply's face, then the mention in its words, and ↩ opens it
#[gpui::test]
fn g_navkeys_side_threads(cx: &mut TestAppContext) {
    let mut s = harness::open(cx);
    every_block(&mut s);
    s.fixture.borrow_mut().add_side("ch_30003", "post_70001", 1, "james", |_| "@loupe can you look at the relay?".into());
    s.press("opt+cmd+up g>g enter");
    assert_eq!(side_inside(&mut s), Some(("ch_30003".into(), "post_70001".into())));
    assert_eq!(side_keys(&mut s), Some((true, false, Some(1), 2)), "↩: to read, its newest reply picked");
    let panels = s.panels().len();
    s.press("enter");
    assert_eq!(side_keys(&mut s).map(|k| (k.0, k.1)), Some((false, true)), "↩ on that reply: its side thread's box answers");
    assert_eq!((s.panels().len(), side_inside(&mut s).map(|x| x.1)), (panels, Some("post_70001".into())), "the same side thread, no new panel");
    s.press("escape");
    assert_eq!(side_keys(&mut s).map(|k| (k.0, k.1, k.2)), Some((true, false, None)), "Esc in its box: up to its posts, none picked");
    s.press("k");
    assert_eq!(side_keys(&mut s).map(|k| k.2), Some(Some(1)), "k: the newest");
    // ↩ on a post with no side thread: one starts, typing
    s.press("opt+cmd+left");
    s.press("g>g j j");
    let third = s.read(|r| r.board.borrow().posts("ch_30003")[2].id.clone());
    s.press("enter");
    assert_eq!(side_inside(&mut s).map(|x| x.1), Some(third), "↩ on a post with none: its side thread starts");
    assert_eq!(side_keys(&mut s).map(|k| k.1), Some(true), "its reply box typing");
    // the ring: Esc lets it go, and ↩ is the post's again
    s.press("escape opt+cmd+left g>g l");
    assert!(s.read(|r| r.status.ends_with(" of 7")), "l rings velocity's post: {}", s.read(|r| r.status.clone()));
    s.press("escape");
    assert_eq!(s.read(|r| r.status.clone()), "Back to the post");
    s.press("enter");
    assert_eq!(side_inside(&mut s).map(|x| x.1), Some("post_70001".into()), "↩ is the post's again: its side thread");
    assert_eq!(side_keys(&mut s).map(|k| (k.0, k.2)), Some((true, Some(1))), "to read, at its newest reply");
    // in the side thread: l rings the reply's face, then the mention in its words; ↩ opens it
    let mut said = vec![];
    for _ in 0..2 {
        s.press("l");
        said.push(s.read(|r| r.status.clone()));
    }
    assert!(said[0].ends_with("'s profile, 1 of 2") && said[1] == "@loupe, 2 of 2", "l in a side thread rings a reply's items: {said:?}");
    s.press("enter");
    assert_eq!(profile_focused(&mut s).as_deref(), Some("loupe"), "↩ opens the ringed one: @loupe's profile, beside the thread");
}

/// navkeys (the main thread's part): with a post selected, l rings its items one at a time, saying each (its author's
/// face, its chips, then the links and @names in its words), round to the face, and h goes back; the ringed one has a
/// ring and a node of its own in the tree; ↩ opens it as a click does; Esc lets it go; j moves on and the ring stays
/// behind; ⇧↩ and q quote the post over the reply box
#[gpui::test]
fn g_navkeys_post_items_and_quote(cx: &mut TestAppContext) {
    use next_posts::ring::RING_ID;
    let mut s = harness::open(cx);
    // the Every block thread: its first post, velocity's, about VEL-29 and VEL-2, linking a page, naming @james
    let channel = s.update(|r, _| {
        r.open_place(Place::Channel("ch_30003".into()));
        r.area = Area::Thread;
        Place::Channel("ch_30003".into())
    });
    s.press("opt+cmd+up g>g");
    assert_eq!((s.area(), s.read(|r| r.post_ix)), (Area::Thread, Some(0)), "the first post selected");
    let ring = |s: &mut harness::Smoke| {
        s.nodes().into_iter().find(|(_, n)| n.author_id() == Some(RING_ID)).map(|(_, n)| {
            (n.label().unwrap_or_default().to_string(), n.is_selected() == Some(true), n.bounds().is_some_and(|b| b.x1 > b.x0 && b.y1 > b.y0))
        })
    };
    let mut said = vec![];
    let mut drawn = vec![];
    for _ in 0..8 {
        s.press("l");
        said.push(s.read(|r| r.status.clone()));
        drawn.push(ring(&mut s));
    }
    s.press("h");
    said.push(s.read(|r| r.status.clone()));
    assert_eq!(
        said,
        [
            "Velocity's profile, 1 of 7",
            "Task VEL-29, In progress: Rewrite the Mac app on GPUI, 2 of 7",
            "Task VEL-2, Done: Mac app is sluggish, 3 of 7",
            "Link: spacesheep.dev/@james/vel-29-moving-the…, 4 of 7",
            "https://spacesheep.dev, 5 of 7",
            "@james, 6 of 7",
            "link, 7 of 7",
            "Velocity's profile, 1 of 7",
            "link, 7 of 7",
        ],
        "l rings each item, saying it: the face, the chips, then the words' links and @names in the order written, round to the face; h goes back"
    );
    for (i, d) in drawn.iter().enumerate() {
        assert_eq!(d.as_ref().map(|(l, sel, _)| (l.as_str(), *sel)), Some((said[i].as_str(), true)), "the ringed one in the tree, named as said");
        assert!(d.as_ref().is_some_and(|(_, _, b)| *b), "and its ring drawn where it is: {}", said[i]);
    }
    assert_eq!(s.read(|r| r.post_ix), Some(0), "h and l stay on the post");

    // ↩ opens the ringed one as a click does: @james's profile in a panel beside the thread, VEL-29's card
    // (the fixture's post names it task_1867, its project doesn't have it, so Next waits for it as it does on a click)
    s.press("h");
    assert_eq!(s.read(|r| r.status.clone()), "@james, 6 of 7");
    s.press("enter");
    assert_eq!(profile_focused(&mut s).as_deref(), Some("james"), "↩ on @james: their profile, beside the thread");
    assert_eq!(ring(&mut s), None, "and the ring goes");
    close_focused_panel(&mut s);
    assert_eq!((s.place(), s.area()), (channel.clone(), Area::Thread), "the thread and its posts stay");
    s.press("l l enter");
    assert_eq!(s.read(|r| r.status.clone()), "Opening task_1867…", "↩ on VEL-29's chip: its card, as its click asks");
    assert_eq!((ring(&mut s), s.read(|r| r.post_ix)), (None, Some(0)));

    // Esc lets it go, back to the post, and Esc is the post's again (to the reply box)
    s.press("l");
    assert!(ring(&mut s).is_some());
    s.press("escape");
    assert_eq!(s.read(|r| r.status.clone()), "Back to the post");
    assert_eq!((ring(&mut s), s.typing(), s.area(), s.read(|r| r.post_ix)), (None, false, Area::Thread, Some(0)), "Esc: the ring gone, the post still selected");
    s.press("escape");
    assert!(s.typing(), "Esc again: the post's own (to the reply box)");
    s.press("escape");
    // the ring is the selected post's: j moves on without it, and l on the next starts from its first
    s.press("g>g l j");
    assert_eq!((ring(&mut s), s.read(|r| r.post_ix)), (None, Some(1)), "j: the next post, no ring");

    // ⇧↩ and q: the post answered in the thread itself, its quote over the reply box, which has the keys
    let answers = |s: &mut harness::Smoke| {
        let reply = s.read(|r| r.reply.clone());
        s.cx.read_entity(&reply, |b, _| (b.target().reply_to.clone(), b.placeholder()))
    };
    s.press("g>g shift+enter");
    assert!(s.typing(), "⇧↩: the reply box has the keys");
    assert_eq!(answers(&mut s), (Some("post_70001".into()), "Reply to velocity".into()), "⇧↩ answers the post, its quote over the box");
    s.type_text("quoted");
    assert_eq!(s.reply_text(), "quoted", "what's typed is the answer's");
    s.press("escape");
    s.press("j q");
    assert!(s.typing(), "q: the same");
    let second = s.read(|r| r.board.borrow().posts("ch_30003")[1].id.clone());
    assert_eq!(answers(&mut s).0, Some(second), "q answers the selected post");
}

/// tracenav: j and k move the navigator's list; ↩ opens the trace with the keys; Esc gives them back; / searches
#[gpui::test]
fn g_tracenav_keys(cx: &mut TestAppContext) {
    let mut s = harness::open(cx);
    s.sidebar_to("Traces");
    s.press("l");
    let items = 160_100..161_000;
    let first = s.selected_in(items.clone());
    assert!(first.is_some(), "a trace is selected");
    assert!((160_000..161_000).contains(&s.focused().0), "the list has the keys: focused {:?}", s.focused());
    s.press("j");
    let second = s.selected_in(items.clone());
    assert_ne!(second, first, "j moves down");
    s.press("k");
    assert_eq!(s.selected_in(items.clone()), first, "k moves up");
    s.press("enter");
    let rows = 161_100..162_900;
    assert!(s.selected_in(rows.clone()).is_some(), "↩ opens the trace on the right");
    let before = s.nodes().iter().filter(|(id, _)| rows.contains(id)).count();
    s.press("l");
    let after = s.nodes().iter().filter(|(id, _)| rows.contains(id)).count();
    assert!(after > before, "with the keys: l unfolds its span ({before} rows, {after} after)");
    assert_eq!(s.selected_in(items.clone()), first, "and the list stays where it was");
    s.press("escape");
    s.press("j");
    assert_ne!(s.selected_in(items.clone()), first, "Esc gives the keys back to the list: j moves it");
    s.press("/");
    assert_eq!(s.focused().0, 160_001, "/ searches");
}

/// tracenav: while the open trace has the keys, the window's tree says so (agent-desktop reads where the keys are)
#[gpui::test]
fn g_tracenav_tree_follows_the_keys_into_the_trace(cx: &mut TestAppContext) {
    let mut s = harness::open(cx);
    s.sidebar_to("Traces");
    s.press("l");
    s.press("enter");
    let f = s.focused().0;
    assert!((161_000..165_000).contains(&f), "the focused node is the trace's: focused {f}");
}

/// trace: in an open trace l and h unfold and fold, j and k move, ↩ opens a span's card, Esc closes it, / filters
#[gpui::test]
fn g_trace_keys(cx: &mut TestAppContext) {
    let mut s = harness::open(cx);
    s.sidebar_to("Traces");
    s.press("l");
    s.press("enter");
    let rows = 161_100..162_900;
    let count = |s: &mut harness::Smoke| s.nodes().iter().filter(|(id, _)| rows.contains(id)).count();
    let first = s.selected_id_in(rows.clone());
    assert!(first.is_some(), "a span is selected in the open trace");
    let folded = count(&mut s);
    s.press("l");
    let unfolded = count(&mut s);
    assert!(unfolded > folded, "l unfolds: {folded} rows, {unfolded} after");
    s.press("j");
    let second = s.selected_id_in(rows.clone());
    assert_ne!(second, first, "j moves down");
    s.press("k");
    assert_eq!(s.selected_id_in(rows.clone()), first, "k moves up");
    s.press("h");
    assert_eq!(count(&mut s), folded, "h folds it again");
    s.press("enter");
    assert!(s.nodes().iter().any(|(id, _)| *id == 164_900), "↩ opens the span's card");
    s.press("escape");
    assert!(!s.nodes().iter().any(|(id, _)| *id == 164_900), "Esc closes it");
    s.press("/");
    s.type_text("web");
    let filter = s.nodes().into_iter().find(|(id, _)| *id == 161_001).and_then(|(_, n)| n.value().map(String::from));
    assert_eq!(filter.as_deref(), Some("web"), "/ filters: what's typed goes in the trace's filter");
}

/// workflows (the list's part): from the sidebar into Workflows, j and k move, ↩ opens one's editor
#[gpui::test]
fn g_workflows_list_keys(cx: &mut TestAppContext) {
    let mut s = harness::open(cx);
    s.sidebar_to("Workflows");
    s.press("enter");
    on_wide_workflows(&mut s);
    let rows = 170_100..171_000;
    let first = s.selected_in(rows.clone());
    assert!(first.is_some(), "a workflow is selected");
    s.press("j");
    assert_ne!(s.selected_in(rows.clone()), first, "j moves down");
    s.press("k");
    assert_eq!(s.selected_in(rows.clone()), first, "k moves up");
    assert!(s.nodes().iter().any(|(id, _)| *id == 170_003), "its steps beside the list");
    s.press("enter");
    assert!(s.nodes().iter().any(|(id, _)| *id == 178_000), "↩ opens its editor, a sheet over the list");
}

/// newest: the longest thread opens at its newest post, drawn (in sight), and it stays in sight through a resize; your
/// own new post comes into view. Read from the tree: a post on screen has its own nodes (100_100 up), one off screen a
/// single one at 1_000_000 + its index
#[gpui::test]
fn g_newest_post_in_sight(cx: &mut TestAppContext) {
    let mut s = harness::open(cx);
    let (channel, thread) = s.read(|r| {
        let b = r.board.borrow();
        b.channels().into_iter().map(|c| (c.id.clone(), c.id)).max_by_key(|(_, t)| b.posts(t).len()).expect("a channel")
    });
    s.update(|r, _| {
        r.open_place(Place::Channel(channel));
        let ix = r.items.iter().position(|i| i.thread.as_deref() == Some(thread.as_str())).expect("the long thread");
        r.open_item(ix);
    });
    let newest_in_sight = |s: &mut harness::Smoke| {
        let nodes = s.nodes();
        let list = nodes.iter().find(|(id, _)| *id == 100_000).map(|(_, n)| n.children().to_vec()).unwrap_or_default();
        let last = list.iter().rfind(|c| c.0 >= 100_100 && c.0 < 109_000 || c.0 >= 1_000_000).copied();
        (list.iter().any(|c| c.0 >= 1_000_000), last.is_some_and(|c| c.0 < 1_000_000))
    };
    let (some_off_screen, in_sight) = newest_in_sight(&mut s);
    assert!(some_off_screen, "the thread is long enough that its first posts are off screen");
    assert!(in_sight, "it opens on its newest post, drawn");
    s.cx.simulate_resize(gpui::size(gpui::px(900.), gpui::px(500.)));
    s.draw();
    assert!(newest_in_sight(&mut s).1, "still in sight, smaller");
    s.cx.simulate_resize(gpui::size(gpui::px(1400.), gpui::px(900.)));
    s.draw();
    assert!(newest_in_sight(&mut s).1, "and larger");
    let posts = s.read(|r| r.posts.len());
    s.press("opt+cmd+r");
    s.type_text("mine, the newest");
    s.press("enter");
    assert_eq!(s.read(|r| r.posts.len()), posts + 1, "sent");
    let nodes = s.nodes();
    let mine = nodes.iter().any(|(id, n)| (100_100..109_000).contains(id) && n.label().is_some_and(|l| l.contains("mine, the newest")));
    assert!(mine, "your new post is drawn, in sight");
}

/// workflows (⇧⌘E). Go to Workflows from the posts: the Workflows panel with its keys; j moves its list
#[gpui::test]
fn g_workflows_go_workflows_by_keys(cx: &mut TestAppContext) {
    let mut s = harness::open(cx);
    in_the_posts(&mut s, 1);
    s.press("shift+cmd+e");
    on_workflows(&mut s);
    assert_eq!(s.sidebar_row(), "Workflows", "the sidebar on its row");
    let rows = 170_100..171_000;
    let first = s.selected_in(rows.clone());
    assert!(first.is_some(), "a workflow is selected");
    s.press("j");
    assert_ne!(s.selected_in(rows), first, "j is the workflows' now");
}

/// workflows, the list's half (WorkflowKeys.swift:136, its Space and d d checks): Space on a row that's off asks first,
/// with every step it would do (a dry run of the file as switching would save it), and Esc leaves it off, nothing saved;
/// d d asks before deleting, and Return deletes it (DeleteWorkflow). The editor's half (its sheet, typing, ⌃⌘↩'s dry
/// run, ⌃⌘O and ⌘↩'s save, accepting a draft) is g_workflows_editor_keys.
#[gpui::test]
fn g_workflows_space_and_d_d_from_the_list(cx: &mut TestAppContext) {
    let mut s = harness::open(cx);
    // the canary is off (core's list says so): Space switches it on, so it asks with every step first
    next_board::Board::switch_workflow(&mut *s.fixture.borrow_mut(), "canary", false).unwrap();
    in_the_posts(&mut s, 1);
    s.press("shift+cmd+e");
    on_workflows(&mut s);
    let rows = 170_100..171_000;
    assert!(s.selected_in(rows.clone()).is_some_and(|l| l.starts_with("Canary fired") && l.contains(", off")), "{:?}", s.selected_in(rows.clone()));
    let acts = |s: &harness::Smoke| s.fixture.borrow().wf.acts.clone();
    let dialog = |s: &mut harness::Smoke| s.nodes().into_iter().find(|(id, _)| *id == 177_000).and_then(|(_, n)| n.label().map(String::from));
    s.press("space");
    assert_eq!(dialog(&mut s).as_deref(), Some("Switch on Canary fired?"), "Space on a row that's off asks first");
    let steps = s.nodes().into_iter().filter(|(id, _)| (177_100..177_200).contains(id)).count();
    assert!(steps > 0, "with every step it would do");
    assert_eq!(acts(&s).last().map(String::as_str), Some("TestWorkflow canary text(on=true)"), "a dry run of the file as it would be saved");
    s.press("escape");
    assert_eq!(dialog(&mut s), None, "Esc closes it");
    assert!(!acts(&s).iter().any(|a| a.starts_with("SaveWorkflow canary on=true")), "and leaves it off: nothing saved");
    assert!(s.selected_in(rows.clone()).is_some_and(|l| l.contains(", off")));
    s.press("d d");
    assert_eq!(dialog(&mut s).as_deref(), Some("Delete Canary fired?"), "d d asks before deleting");
    s.press("enter");
    assert_eq!(acts(&s).last().map(String::as_str), Some("DeleteWorkflow canary"), "Return deletes it");
    assert_eq!(dialog(&mut s), None);
    assert!(!s.selected_in(rows).is_some_and(|l| l.starts_with("Canary fired")), "gone from the list");
}

/// workflows' writes by keys (VEL-46), on the fixture, the rest of WorkflowKeys.swift's list checks: Space on a row
/// that's on asks "Switch off …?" and Return switches it off (SaveWorkflow, its on line false); Space again shows each
/// step it would do and Return switches it on. T tries the saved file (TestWorkflow, nothing saved): a dry run whose
/// only button is Close, the list's keys waiting while it's up, Esc closing it. A switch or a deletion core turns down
/// shows at once and is back at the next poll, the status saying why in core's words
#[gpui::test]
fn g_workflows_switch_test_and_refusals_by_keys(cx: &mut TestAppContext) {
    let mut s = harness::open(cx);
    in_the_posts(&mut s, 1);
    s.press("shift+cmd+e");
    on_workflows(&mut s);
    let rows = 170_100..171_000;
    let row = |s: &mut harness::Smoke| s.selected_in(170_100..171_000).unwrap_or_default();
    let acts = |s: &harness::Smoke| s.fixture.borrow().wf.acts.clone();
    let dialog = |s: &mut harness::Smoke| {
        s.nodes().into_iter().find(|(id, _)| *id == 177_000).map(|(_, n)| (n.label().unwrap_or_default().to_string(), n.description().unwrap_or_default().to_string()))
    };
    let button = |s: &mut harness::Smoke, id: u64| s.nodes().into_iter().find(|(i, _)| *i == id).and_then(|(_, n)| n.label().map(String::from));
    let steps = |s: &mut harness::Smoke| s.nodes().into_iter().filter(|(id, _)| (177_100..177_200).contains(id)).count();
    let first = row(&mut s);
    assert!(first.starts_with("Canary fired") && first.contains(", on,"), "{first}");

    // 1. Space on one that's on: asks, Return switches it off
    s.press("space");
    assert_eq!(dialog(&mut s).map(|d| d.0).as_deref(), Some("Switch off Canary fired?"), "Space on a row that's on asks first");
    assert_eq!(button(&mut s, 177_001).as_deref(), Some("Switch off"));
    s.press("enter");
    assert_eq!(dialog(&mut s), None, "Return: done");
    assert!(acts(&s).last().is_some_and(|a| a.starts_with("SaveWorkflow canary on=false")), "{:?}", acts(&s));
    assert!(row(&mut s).contains(", off,"), "off at once: {}", row(&mut s));

    // 2. Space again: each step it would do first, Return switches it on as you
    s.press("space");
    assert_eq!(dialog(&mut s).map(|d| d.0).as_deref(), Some("Switch on Canary fired?"));
    assert!(steps(&mut s) > 0, "with each step it would do");
    assert_eq!(button(&mut s, 177_001).as_deref(), Some("Switch on · runs as you"));
    s.press("enter");
    assert!(acts(&s).last().is_some_and(|a| a.starts_with("SaveWorkflow canary on=true")), "{:?}", acts(&s));
    assert!(row(&mut s).contains(", on,"), "on: {}", row(&mut s));

    // 3. T: a dry run of the saved file, nothing saved; the list's keys wait; Esc closes it
    let saves = acts(&s).iter().filter(|a| a.starts_with("SaveWorkflow")).count();
    s.press("t");
    assert_eq!(acts(&s).last().map(String::as_str), Some("TestWorkflow canary"), "T tries the file as it's saved");
    let (title, words) = dialog(&mut s).expect("the dry run");
    assert_eq!(title, "Test Canary fired");
    assert!(words.contains("Nothing was done."), "{words}");
    assert!(steps(&mut s) > 0, "each step's line");
    assert_eq!((button(&mut s, 177_001), button(&mut s, 177_002).as_deref()), (None, Some("Close")), "Close only");
    s.press("j");
    assert_eq!(row(&mut s), first, "j waits while it's up");
    s.press("escape");
    assert_eq!(dialog(&mut s), None, "Esc closes it");
    assert_eq!(acts(&s).iter().filter(|a| a.starts_with("SaveWorkflow")).count(), saves, "nothing saved");

    // 4. core turns them down: back at the next poll, saying why
    s.fixture.borrow_mut().wf.refuse = Some("it changed since you read it".into());
    s.press("space");
    s.press("enter");
    assert!(row(&mut s).contains(", off,"), "off at once");
    s.update(|r, cx| r.sync_board(cx));
    s.draw();
    assert!(row(&mut s).contains(", on,"), "back on: {}", row(&mut s));
    assert_eq!(s.read(|r| r.status.clone()), "Couldn't switch Canary fired off: it changed since you read it");
    s.press("d d");
    s.press("enter");
    assert!(!s.selected_in(rows.clone()).is_some_and(|l| l.starts_with("Canary fired")), "gone at once");
    s.update(|r, cx| r.sync_board(cx));
    s.draw();
    let back = s.nodes().into_iter().any(|(id, n)| rows.contains(&id) && n.label().is_some_and(|l| l.starts_with("Canary fired")));
    assert!(back, "back in the list");
    assert_eq!(s.read(|r| r.status.clone()), "Couldn't delete Canary fired: it changed since you read it");
}

/// workflows, the editor's half (WorkflowKeys.swift:136, its editor checks), on the fixture: ↩ on a row opens its
/// editor, a sheet over the list, the Name with the keys; what's typed goes into the file; ⌃⌘↩ is a dry run of the
/// file as typed (TestWorkflow with its text), nothing saved; ⌃⇥ ⌃⇥ back to Make; ⌃⌘O then ⌘↩ shows every step first,
/// and Return saves the file as typed, on, as you, from the revision read. Space on a row that's off asks first and
/// Esc leaves it off. An agent's draft opens beside the revision that runs (read by its revision), and ⌘↩ accepts the
/// draft's own text, from its revision. (Make's step cards and pickers are g_workflows_step_cards_and_pickers.)
#[gpui::test]
fn g_workflows_editor_keys(cx: &mut TestAppContext) {
    let mut s = harness::open(cx);
    in_the_posts(&mut s, 1);
    s.press("shift+cmd+e");
    on_wide_workflows(&mut s);
    let rows = 170_100..171_000;
    let label = |s: &mut harness::Smoke, id: u64| s.nodes().into_iter().find(|(i, _)| *i == id).and_then(|(_, n)| n.label().map(String::from));
    let saves = |s: &harness::Smoke| s.fixture.borrow().wf.saves.clone();
    // G k: spark-invoice-monthly, off; ↩ its editor, read from core
    s.press("shift+g k");
    assert!(s.selected_in(rows.clone()).is_some_and(|l| l.starts_with("spark-invoice-monthly") && l.contains(", off,")), "{:?}", s.selected_in(rows.clone()));
    s.press("enter");
    assert_eq!(label(&mut s, 178_000).as_deref(), Some("spark-invoice-monthly"), "↩ opens its editor as a sheet");
    assert_eq!(s.focused(), next_ui::accesskit::NodeId(178_010), "the Name has the keys");
    // typing: into the file
    s.type_text(" now");
    // ⌃⌘↩: a dry run of the file as typed, nothing saved
    s.press("ctrl+cmd+enter");
    let tried = s.fixture.borrow().wf.tried.last().cloned().unwrap_or_default();
    assert_eq!(tried.0, "spark-invoice-monthly", "⌃⌘↩ tries it");
    assert!(tried.1.starts_with("name = \"spark-invoice-monthly now\""), "the file as typed: {}", tried.1);
    assert!(saves(&s).is_empty(), "and nothing's saved");
    // ⌃⇥ to the Log, ⌃⇥ to Make; ⌃⌘O on, then ⌘↩: every step first; Return saves it on, as you, from revision 2
    s.press("ctrl+tab");
    s.press("ctrl+tab");
    s.press("ctrl+cmd+o");
    s.press("cmd+enter");
    assert_eq!(label(&mut s, 178_500).as_deref(), Some("Switch on spark-invoice-monthly now?"), "⌘↩: every step shows first");
    assert!(saves(&s).is_empty(), "not saved yet");
    s.press("enter");
    let (name, revision, text) = saves(&s).last().cloned().expect("Return saves it");
    assert_eq!((name.as_str(), revision), ("spark-invoice-monthly", 2), "from the revision read");
    assert!(text.contains("name = \"spark-invoice-monthly now\"") && text.contains("on = true"), "{text}");
    assert_eq!(label(&mut s, 178_000), None, "the sheet goes");
    assert!(s.selected_in(rows.clone()).is_some_and(|l| l.starts_with("spark-invoice-monthly") && l.contains(", on,")), "on in the list: {:?}", s.selected_in(rows.clone()));
    // Space on a row that's off: asks first, with every step; Esc leaves it off
    s.press("j");
    assert!(s.selected_in(rows.clone()).is_some_and(|l| l.starts_with("Spark PR cleanup") && l.contains(", off,")));
    s.press("space");
    assert!(label(&mut s, 177_000).is_some_and(|l| l.starts_with("Switch on Spark PR cleanup")), "asks first: {:?}", label(&mut s, 177_000));
    s.press("escape");
    assert_eq!(label(&mut s, 177_000), None);
    assert_eq!(saves(&s).len(), 1, "nothing saved");
    // gtm-traffic-refresh: an agent's draft beside the revision that runs; ⌘↩ accepts the draft's own text
    s.press("g>g j j j");
    assert!(s.selected_in(rows.clone()).is_some_and(|l| l.contains("draft waiting")), "{:?}", s.selected_in(rows.clone()));
    s.press("enter");
    let diff: Vec<String> = s.nodes().into_iter().filter(|(i, _)| (178_100..178_200).contains(i)).filter_map(|(_, n)| n.label().map(String::from)).collect();
    // core's diff of the two, as nodes and wires (Swift's WorkflowGraphDiffList)
    assert!(diff.iter().any(|l| l == "added: node tell (Post)") && diff.iter().any(|l| l == "removed: node log (Post)"), "the draft beside the revision that runs: {diff:?}");
    assert_eq!(label(&mut s, 178_022).as_deref(), Some("Accept · runs as you"));
    s.press("cmd+enter");
    s.press("enter");
    let (name, revision, text) = saves(&s).last().cloned().expect("accepted");
    assert_eq!((name.as_str(), revision, text.as_str()), ("gtm-traffic-refresh", 14, next_board::workflow_writes::GTM_DRAFT), "the draft's own text, from its revision");
    assert_eq!(label(&mut s, 178_000), None);
}

/// workflows, Make's fields (WorkflowSheet.swift's step cards, ⌥⌘A and ⌥⌘K's KeyPickers), on the fixture: the canary's
/// editor shows a card for each step; Tab goes from the Name into the first card; ⌥⌘A's picker, narrowed by typing,
/// adds a step whose id has the keys; ⌥⌘K's picks the trigger by its number; ⌥⌘E shows the file as text and back; ⌘↩ ↩
/// saves what the fields say, from the revision read
#[gpui::test]
fn g_workflows_step_cards_and_pickers(cx: &mut TestAppContext) {
    let mut s = harness::open(cx);
    in_the_posts(&mut s, 1);
    s.press("shift+cmd+e");
    on_wide_workflows(&mut s);
    let label = |s: &mut harness::Smoke, id: u64| s.nodes().into_iter().find(|(i, _)| *i == id).and_then(|(_, n)| n.label().map(String::from));
    s.press("enter");
    assert_eq!(label(&mut s, 178_000).as_deref(), Some("Canary fired"), "↩ opens the canary's editor");
    // Make opens on its graph; ⌥⌘G gives it the keys, and again shows the step cards
    assert_eq!(label(&mut s, 179_300), None, "the graph in the cards' place");
    s.press("alt+cmd+g alt+cmd+g");
    assert_eq!(label(&mut s, 179_300).as_deref(), Some("Step 1: Post, say"), "a card for each step");
    assert_eq!(label(&mut s, 179_340).as_deref(), Some("Step 2: Wake an agent, check"));
    s.press("tab");
    assert_eq!(s.focused(), next_ui::accesskit::NodeId(179_301), "Tab: the first step's id");
    // ⌥⌘A: Add a step, narrowed to Wait by typing; ↩ adds it, its id with the keys
    s.press("alt+cmd+a");
    assert_eq!(label(&mut s, 179_100).as_deref(), Some("Add a step"), "⌥⌘A's picker");
    s.press("w a i");
    assert_eq!(label(&mut s, 179_110).as_deref(), Some("Wait"));
    s.press("enter");
    assert_eq!(label(&mut s, 179_100), None, "picked, it goes");
    assert_eq!(label(&mut s, 179_380).as_deref(), Some("Step 3: Wait, wait"));
    assert_eq!(s.focused(), next_ui::accesskit::NodeId(179_381), "its id has the keys");
    // ⌥⌘K: the trigger; 4 is a board event
    s.press("alt+cmd+k");
    assert_eq!(label(&mut s, 179_100).as_deref(), Some("When this happens"));
    s.press("4");
    assert_eq!(s.focused(), next_ui::accesskit::NodeId(179_020), "the event's menu has the keys");
    // ⌥⌘E: the file as text, then the fields again
    s.press("alt+cmd+e");
    assert_eq!(s.focused(), next_ui::accesskit::NodeId(178_011), "⌥⌘E: the file's text");
    let text = s.nodes().into_iter().find(|(i, _)| *i == 178_011).and_then(|(_, n)| n.value().map(String::from)).unwrap_or_default();
    assert!(text.contains("[trigger]\nkind = \"event\"\n") && text.ends_with("[[step]]\nid = \"wait\"\nwait = {}\n"), "{text}");
    s.press("alt+cmd+e");
    assert_eq!(label(&mut s, 179_380).as_deref(), Some("Step 3: Wait, wait"), "⌥⌘E again: the cards");
    // ⌘↩ ↩: saved as the fields say, from revision 2
    s.press("cmd+enter");
    s.press("enter");
    let (name, revision, saved) = s.fixture.borrow().wf.saves.last().cloned().expect("saved");
    assert_eq!((name.as_str(), revision, saved), ("canary", 2, text));
    assert_eq!(label(&mut s, 178_000), None, "the sheet goes");
}

/// workflows, Make's graph, Filter and menus (WorkflowSheet.swift's WorkflowGraphSection, WorkflowFilterSection and
/// the trigger's Pickers), on the fixture: the canary's Make shows its graph in the sheet; ⌥⌘G gives it the keys (l
/// picks a node), again the step cards; release-push-checks' Filter shows the last push its trigger saw, Tab reaches it,
/// j j Space puts its branch in the `where`, matching that push; ⌥⌘K 1 makes it a webhook (a new trigger) whose
/// signature is a menu: Space opens it, 2 picks HMAC
#[gpui::test]
fn g_workflows_make_graph_filter_and_menus(cx: &mut TestAppContext) {
    let mut s = harness::open(cx);
    in_the_posts(&mut s, 1);
    s.press("shift+cmd+e");
    on_wide_workflows(&mut s);
    let label = |s: &mut harness::Smoke, id: u64| s.nodes().into_iter().find(|(i, _)| *i == id).and_then(|(_, n)| n.label().map(String::from));
    let file = |s: &mut harness::Smoke| s.nodes().into_iter().find(|(i, _)| *i == 178_011).and_then(|(_, n)| n.value().map(String::from));
    let rows = 170_100..171_000;
    // the canary: its graph in Make; ⌥⌘G: its keys, l picks a node; ⌥⌘G: the cards
    s.press("enter");
    assert!(label(&mut s, 170_004).is_some_and(|l| l.starts_with("Graph: ")), "Make shows the graph: {:?}", label(&mut s, 170_004));
    assert_eq!(label(&mut s, 178_990).as_deref(), Some("Show the graph"));
    s.press("alt+cmd+g");
    assert_eq!(s.focused(), next_ui::accesskit::NodeId(170_004), "⌥⌘G: the graph has the keys");
    s.press("l");
    let picked = s.nodes().into_iter().filter(|(i, _)| (171_000..172_000).contains(i)).any(|(_, n)| n.is_selected() == Some(true));
    assert!(picked, "l picks a node");
    s.press("alt+cmd+g");
    assert_eq!(label(&mut s, 179_300).as_deref(), Some("Step 1: Post, say"), "again: the step cards");
    s.press("escape");
    // release-push-checks: the Filter's event, Tab to it, j j Space: its branch
    for _ in 0..12 {
        if s.selected_in(rows.clone()).is_some_and(|l| l.contains("push")) {
            break;
        }
        s.press("j");
    }
    assert!(s.selected_in(rows.clone()).is_some_and(|l| l.contains("push")), "{:?}", s.selected_in(rows.clone()));
    s.press("enter");
    assert!(label(&mut s, 178_800).is_some_and(|l| l.starts_with("Filter: The last real one, ")), "{:?}", label(&mut s, 178_800));
    for _ in 0..8 {
        if s.focused() == next_ui::accesskit::NodeId(178_800) {
            break;
        }
        s.press("tab");
    }
    assert_eq!(s.focused(), next_ui::accesskit::NodeId(178_800), "Tab reaches the event");
    s.press("j j space");
    assert_eq!(label(&mut s, 179_080).as_deref(), Some("branch is, matches the event"), "Space: its branch in the filter");
    s.press("alt+cmd+e");
    let text = file(&mut s).unwrap_or_default();
    assert!(text.contains("kind = \"event\"\nwhere = [\n  { field = \"event.branch\", is = \"vel29/shell\" },\n]"), "{text}");
    s.press("alt+cmd+e");
    // ⌥⌘K 1: a webhook (a new trigger, its `where` with it, as Swift's); its signature's menu has the keys; Space
    // opens it, 2 picks HMAC
    s.press("alt+cmd+k 1");
    assert_eq!(s.focused(), next_ui::accesskit::NodeId(179_020));
    s.press("space");
    assert_eq!(label(&mut s, 179_100).as_deref(), Some("Signature"));
    s.press("2");
    assert_eq!(s.focused(), next_ui::accesskit::NodeId(179_020), "the keys back on the menu");
    s.press("alt+cmd+e");
    let text = file(&mut s).unwrap_or_default();
    assert!(text.contains("[trigger]\nkind = \"webhook\"\nverify = \"hmac-sha256\"\n"), "{text}");
}

/// workflows (round 27). gtm-traffic-refresh's draft is marked on Make's graph, a line over it saying what it changes;
/// a Filter field naming a thread: ⌥⌘L with the keys on it is its menu, and ↩ opens that thread in the window; a
/// machine's link opens the Machines panel at it
#[gpui::test]
fn g_workflows_filter_field_opens_and_draft_marks(cx: &mut TestAppContext) {
    let mut s = harness::open(cx);
    in_the_posts(&mut s, 1);
    s.press("shift+cmd+e");
    on_wide_workflows(&mut s);
    let label = |s: &mut harness::Smoke, id: u64| s.nodes().into_iter().find(|(i, _)| *i == id).and_then(|(_, n)| n.label().map(String::from));
    let rows = 170_100..171_000;
    let go = |s: &mut harness::Smoke, words: &str| {
        for k in ["g g"].into_iter().chain(std::iter::repeat_n("j", 14)) {
            if k == "j" && s.selected_in(rows.clone()).is_some_and(|l| l.to_lowercase().contains(words)) {
                return;
            }
            s.press(k);
        }
        panic!("no row with {words}: {:?}", s.selected_in(rows.clone()));
    };
    // the draft: marked on Make's graph
    go(&mut s, "traffic");
    s.press("enter");
    assert_eq!(label(&mut s, 170_004).as_deref(), Some("Graph: 4 nodes, 3 wires"), "the draft's, and the step it removed");
    assert_eq!(
        label(&mut s, 178_995).as_deref(),
        Some("The draft against revision 13: 1 node added, 1 changed, 1 removed · 1 wire added, 1 removed")
    );
    let marked: Vec<String> = s.nodes().into_iter().filter(|(i, _)| (171_000..172_000).contains(i)).filter_map(|(_, n)| n.label().map(String::from)).collect();
    assert!(marked.iter().any(|l| l == "log: Post, removed in the draft"), "{marked:?}");
    s.press("escape");

    // a field naming a channel: ⌥⌘L, ↩
    go(&mut s, "push");
    s.press("enter");
    let flows = s.read(|r| r.workflows_view()).expect("the Workflows panel");
    s.update(|_, cx| {
        flows.update(cx, |v, cx| {
            let e = v.editor.as_mut().expect("its editor");
            e.events.clear();
            e.tried_event = Some(serde_json::json!({"machine": "mac-m4", "place": "ch_17421"}));
            cx.notify();
        })
    });
    s.draw();
    for _ in 0..8 {
        if s.focused() == next_ui::accesskit::NodeId(178_800) {
            break;
        }
        s.press("tab");
    }
    assert_eq!(s.focused(), next_ui::accesskit::NodeId(178_800), "Tab reaches the event");
    s.press("shift+g");
    s.press("alt+cmd+l");
    assert_eq!(label(&mut s, 179_110).as_deref(), Some("Open ch_17421, a channel"), "⌥⌘L: the field's menu");
    assert!(s.read(|r| r.refs.is_none()), "not the window's picker");
    s.press("enter");
    assert_eq!(s.read(|r| r.current_thread()).as_deref(), Some("ch_17421"), "↩: the channel, in the window");

    // a machine's link: the Machines panel, at it
    s.update(|r, cx| {
        r.open_link("pm:machine:mac-m4", cx);
    });
    s.draw();
    let at = s.update(|r, cx| match r.panels.focused_panel() {
        Some(panels::Panel::Machines(v)) => Some(v.read(cx).at.clone()),
        _ => None,
    });
    assert_eq!(at, Some(Some(next_machines::Stop::Machine("mac-m4".into()))), "the Machines panel has the keys, at mac-m4");
}

/// workflows, one column (VEL-191): in a panel with no room for two, ↩ on a row shows the workflow in the list's place,
/// with the keys, ↩ again its editor (Make, its menu saying what shows), Esc goes back to the workflow and h to the list,
/// on its row. gtm-traffic-refresh: the revision that runs, and in its editor the draft, marked, as in two columns.
#[gpui::test]
fn g_workflows_one_column_keys(cx: &mut TestAppContext) {
    let mut s = harness::open(cx);
    in_the_posts(&mut s, 1);
    s.press("shift+cmd+e");
    s.cx.simulate_resize(gpui::size(gpui::px(1400.), gpui::px(900.)));
    s.draw();
    on_workflows(&mut s);
    let rows = 170_100..171_000;
    let drawn = |s: &mut harness::Smoke, id: u64| s.nodes().iter().any(|(i, _)| *i == id);
    let label = |s: &mut harness::Smoke, id: u64| s.nodes().into_iter().find(|(i, _)| *i == id).and_then(|(_, n)| n.label().map(String::from));
    // the list, the workflow, its editor: what the tree has of them
    let shown = |s: &mut harness::Smoke| (drawn(s, 170_001), drawn(s, 170_003), label(s, 178_000));
    let list: (bool, bool, Option<String>) = (true, false, None);
    let flow: (bool, bool, Option<String>) = (false, true, None);
    assert_eq!(shown(&mut s), list, "the list alone");
    assert!(s.selected_in(rows.clone()).is_some_and(|l| l.starts_with("Canary fired")), "{:?}", s.selected_in(rows.clone()));

    s.press("enter");
    assert_eq!(shown(&mut s), flow, "↩: the workflow in its place");
    assert_eq!(s.focused(), next_ui::accesskit::NodeId(170_003), "with the keys");
    assert!(drawn(&mut s, 170_008), "the chevron back");
    s.press("enter");
    assert_eq!(label(&mut s, 178_000).as_deref(), Some("Canary fired"), "↩ again: its editor");
    assert_eq!(s.focused(), next_ui::accesskit::NodeId(178_010), "the Name has the keys");
    assert_eq!(label(&mut s, 178_990).as_deref(), Some("Show the graph"));
    assert!(label(&mut s, 170_004).is_some_and(|l| l.starts_with("Graph: ")), "Make shows the graph: {:?}", label(&mut s, 170_004));
    s.press("escape");
    assert_eq!(shown(&mut s), flow, "Esc: the workflow again");
    assert_eq!(s.focused(), next_ui::accesskit::NodeId(170_003), "with the keys");
    s.press("h");
    assert_eq!(shown(&mut s), list, "h: the list");
    assert!(s.selected_in(rows.clone()).is_some_and(|l| l.starts_with("Canary fired")), "on its row: {:?}", s.selected_in(rows.clone()));

    // a draft: what runs, then in its editor the draft's own graph, marked
    s.press("g>g");
    for _ in 0..14 {
        if s.selected_in(rows.clone()).is_some_and(|l| l.contains("draft waiting")) {
            break;
        }
        s.press("j");
    }
    assert!(s.selected_in(rows.clone()).is_some_and(|l| l.contains("draft waiting")), "{:?}", s.selected_in(rows.clone()));
    s.press("enter");
    assert_eq!(shown(&mut s), flow);
    assert_eq!(label(&mut s, 170_004).as_deref(), Some("Graph: 3 nodes, 2 wires"), "the revision that runs");
    assert_eq!(label(&mut s, 178_995), None, "no marks on it");
    s.press("enter");
    assert_eq!(label(&mut s, 170_004).as_deref(), Some("Graph: 4 nodes, 3 wires"), "the draft's, and the step it removed");
    assert_eq!(
        label(&mut s, 178_995).as_deref(),
        Some("The draft against revision 13: 1 node added, 1 changed, 1 removed · 1 wire added, 1 removed")
    );
    s.press("escape");
    s.press("h");
    assert_eq!(shown(&mut s), list);
    assert!(s.selected_in(rows).is_some_and(|l| l.contains("draft waiting")), "back on its row");
}

/// workflows (⇧⌘E with a Workflows panel). the keys go to that panel
#[gpui::test]
fn g_workflows_go_workflows_to_its_panel(cx: &mut TestAppContext) {
    let mut s = harness::open(cx);
    in_the_posts(&mut s, 1);
    s.press("ctrl+w>v");
    s.press("w o r k");
    s.press("enter");
    let flows = s.focused_panel();
    assert_eq!(panel_kind(&mut s, flows), "workflows");
    s.press("ctrl+w>h");
    assert_ne!(s.focused_panel(), flows);
    s.press("shift+cmd+e");
    assert_eq!((s.focused_panel(), s.area()), (flows, Area::Thread), "⇧⌘E: the Workflows panel has the keys");
}

/// graph (from the sidebar, GraphKeys.swift's ⌥⌘G): the workflow's graph takes the keys; l and h step through its steps; Esc gives the list its keys
#[gpui::test]
fn g_graph_keys(cx: &mut TestAppContext) {
    let mut s = harness::open(cx);
    s.sidebar_to("Workflows");
    s.press("enter");
    on_workflows(&mut s);
    s.press("opt+cmd+g");
    let nodes = 171_000..172_000;
    assert!(s.nodes().iter().any(|(id, _)| nodes.contains(id)), "⌥⌘G: the workflow's graph, with the keys");
    s.press("l");
    let first = s.selected_id_in(nodes.clone());
    assert!(first.is_some(), "l selects a step");
    s.press("l");
    let second = s.selected_id_in(nodes.clone());
    assert!(second.is_some() && second != first, "l again: the next step ({first:?} → {second:?})");
    s.press("h");
    assert_eq!(s.selected_id_in(nodes.clone()), first, "h: back");
    s.press("escape");
    let rows = 170_100..171_000;
    let row = s.selected_in(rows.clone());
    s.press("j");
    assert_ne!(s.selected_in(rows), row, "Esc: the list has the keys again");
}

/// projects (from the sidebar): ↓ ↑ move the projects list, ↩ opens a board, ↓ moves its cards, ↩ opens a task, Esc back
#[gpui::test]
fn g_projects_board_keys(cx: &mut TestAppContext) {
    let mut s = harness::open(cx);
    s.sidebar_to("Project boards");
    s.press("l");
    let all = 120_000..130_000;
    let first = s.selected_id_in(all.clone());
    s.press("down");
    let second = s.selected_id_in(all.clone());
    assert!(second.is_some() && second != first, "↓ moves the projects list: {first:?} → {second:?}");
    s.press("up");
    assert_eq!(s.selected_id_in(all.clone()), first, "↑ moves back");
    let list = s.nodes().len();
    s.press("enter");
    let board = s.nodes();
    assert_ne!(board.len(), list, "↩ opens a board");
    let cards = 121_000..122_000;
    s.press("down");
    let card = s.selected_id_in(cards.clone());
    assert!(card.is_some(), "↓ picks a card on the board");
    s.press("down");
    assert_ne!(s.selected_id_in(cards.clone()), card, "↓ again: the next card");
    s.press("escape");
    assert_eq!(s.nodes().len(), list, "Esc: back to the list");
}

/// project writes (VEL-46): ⌘→ moves the picked card a column on and core hears TransitionTask; the toast's Undo is
/// core's UndoMove; on the Timeline a bar's end moves a day by its node's Increment (Swift's "End a day later") as
/// UpdateTask at the revision it was read at, with Undo; one core turns down is back at the next poll, saying why in
/// the toast where Undo was
#[gpui::test]
fn g_projects_writes(cx: &mut TestAppContext) {
    use next_ui::accesskit::{Action, ActionRequest, NodeId, TreeId};
    let mut s = harness::open(cx);
    s.sidebar_to("Project boards");
    s.press("l");
    s.press("enter");
    let projects = s.read(|r| r.projects.clone()).expect("Projects is open");
    assert!(s.cx.update(|_, cx| projects.read(cx).page_title()).starts_with("VEL"), "VEL's board");
    let press = |s: &mut harness::Smoke, id: u64, action: Action| {
        let req = ActionRequest { action, target_tree: TreeId::ROOT, target_node: NodeId(id), data: None };
        s.cx.update(|window, cx| next_ui::a11y::perform(cx, window, req));
        s.draw();
    };
    let label = |s: &mut harness::Smoke, id: u64| s.nodes().into_iter().find(|(i, _)| *i == id).and_then(|(_, n)| n.label().map(str::to_string));
    let acts = |s: &mut harness::Smoke| s.fixture.borrow().acts().to_vec();
    // 1. ↓ picks a card, ⌘→ moves it a column on: shown at once, core told
    s.press("down");
    let card = s.cx.update(|_, cx| projects.read(cx).task().map(|t| t.r#ref.clone())).expect("a card picked");
    s.press("cmd+right");
    let moved = acts(&mut s);
    assert_eq!(moved.len(), 1, "{moved:?}");
    assert!(moved[0].starts_with(&format!("TransitionTask {card} to=")), "{moved:?}");
    let toast = label(&mut s, 120_002).expect("the toast");
    assert!(toast.starts_with(&format!("{card} moved to ")), "{toast}");
    // 2. Undo: core takes the move back
    press(&mut s, 120_003, Action::Click);
    assert!(acts(&mut s)[1].starts_with(&format!("UndoMove {card} to=")), "{:?}", acts(&mut s));
    // 3. the Timeline: VEL-37's target a day later, from its node, then Undo
    press(&mut s, 120_021, Action::Click);
    s.cx.update(|_, cx| projects.update(cx, |v, cx| v.set_stop(next_projects::gantt::Stop::Month, cx)));
    s.draw();
    let grips: Vec<(u64, String)> = s
        .nodes()
        .into_iter()
        .filter(|(i, _)| (125_000..127_000).contains(i))
        .filter_map(|(i, n)| n.label().map(|l| (i, l.to_string())))
        .collect();
    let (target, was) = grips.iter().find(|(_, l)| l.starts_with("VEL-37 target, ")).cloned().unwrap_or_else(|| panic!("VEL-37's target end: {grips:?}"));
    assert_eq!(was, "VEL-37 target, Fri 13 Nov");
    press(&mut s, target, Action::Increment);
    assert_eq!(acts(&mut s)[2], "UpdateTask VEL-37 work.target=2026-11-14 revision=1");
    assert_eq!(label(&mut s, target).as_deref(), Some("VEL-37 target, Sat 14 Nov"));
    assert_eq!(label(&mut s, 120_002).as_deref(), Some("VEL-37 target moved to Sat 14 Nov"));
    press(&mut s, 120_003, Action::Click);
    assert_eq!(acts(&mut s)[3], "UpdateTask VEL-37 work.target=2026-11-13 revision=2");
    assert_eq!(label(&mut s, target).as_deref(), Some("VEL-37 target, Fri 13 Nov"));
    // 4. core turns one down: shown at once, back at the next poll, why where Undo was
    s.fixture.borrow_mut().refuse_writes(Some("not yours to change"));
    press(&mut s, target, Action::Decrement);
    assert_eq!(label(&mut s, target).as_deref(), Some("VEL-37 target, Thu 12 Nov"), "at once");
    s.update(|r, cx| r.sync_board(cx));
    s.draw();
    assert_eq!(label(&mut s, target).as_deref(), Some("VEL-37 target, Fri 13 Nov"), "put back");
    assert_eq!(label(&mut s, 120_002).as_deref(), Some("Couldn't move VEL-37's target: not yours to change"));
    assert!(label(&mut s, 120_003).is_none(), "no Undo by it");
    assert_eq!(s.read(|r| r.status.clone()), "Couldn't move VEL-37's target: not yours to change");
    s.fixture.borrow_mut().refuse_writes(None);
}

/// settings: ⌘, opens one Settings window, and again brings that one forward rather than a second
#[gpui::test]
fn g_settings_window(cx: &mut TestAppContext) {
    let mut s = harness::open(cx);
    let windows = |s: &mut harness::Smoke| s.cx.update(|_, cx| cx.windows().len());
    assert_eq!(windows(&mut s), 1);
    s.press("cmd+,");
    assert_eq!(windows(&mut s), 2, "⌘, opens Settings");
    s.press("cmd+,");
    assert_eq!(windows(&mut s), 2, "⌘, again: the same window");
}

/// settings: the sidebar footer's avatar (MainWindow.swift:1022, your profile there) opens Settings on its Account page,
/// clicked as agent-desktop's AXPress does; with Settings open on another page, that one window comes forward on the
/// Account rather than a second
#[gpui::test]
fn g_settings_from_your_avatar(cx: &mut TestAppContext) {
    use next_settings::pages::Page;
    use next_ui::accesskit::{Action, ActionRequest, NodeId, TreeId};
    let mut s = harness::open(cx);
    let windows = |s: &mut harness::Smoke| s.cx.update(|_, cx| cx.windows().len());
    let me = NodeId(pointman_next::root::A_SIDE_ME);
    let label = s.nodes().into_iter().find(|(id, _)| *id == me.0).and_then(|(_, n)| n.label().map(str::to_string));
    assert_eq!(label.as_deref(), Some("Signed in as James (@james): Settings \u{203a} Account"), "the fixture's you, in the footer");
    assert_eq!(windows(&mut s), 1);
    let click = ActionRequest { action: Action::Click, target_tree: TreeId::ROOT, target_node: me, data: None };
    s.cx.update(|window, cx| next_ui::a11y::perform(cx, window, click.clone()));
    s.draw();
    assert_eq!(windows(&mut s), 2, "the avatar opens Settings");
    let handle = s.cx.update(|_, cx| cx.windows().into_iter().nth(1)).expect("the Settings window");
    let view =
        s.cx.update(|_, cx| handle.downcast::<next_settings::SettingsView>().and_then(|h| h.entity(cx).ok())).expect("Settings' view");
    let page = |s: &mut harness::Smoke| s.cx.update(|_, cx| view.read(cx).page());
    assert_eq!(page(&mut s), Page::Account, "on Account");
    // Settings goes on to another page (↓ in its sidebar), and the avatar again
    s.cx.update(|_, cx| view.update(cx, |v, cx| v.step_page(1, cx)));
    s.draw();
    assert_ne!(page(&mut s), Page::Account, "Settings on another page");
    s.cx.update(|window, cx| next_ui::a11y::perform(cx, window, click));
    s.draw();
    assert_eq!(windows(&mut s), 2, "again: the same window");
    assert_eq!(page(&mut s), Page::Account, "back on Account");
}

/// tracekeep, a member's half (TraceKeep.swift): Settings › Privacy & Security, → into the page, ↓ to Traces kept for: it
/// reads the workspace's 90 days; → changes nothing and sends nothing; ← goes back to the sidebar
#[gpui::test]
fn g_tracekeep_a_members_row_reads(cx: &mut TestAppContext) {
    use next_settings::Side;
    let mut s = harness::open(cx);
    s.fixture.borrow_mut().workspace.role = next_board::pb::member::Role::ROLE_MEMBER;
    let board = s.read(|r| r.board.clone());
    assert_eq!(board.borrow().trace_days(), Some(90), "the fixture's workspace keeps traces 90 days");
    s.press("cmd+,");
    let handle = s.cx.update(|_, cx| cx.windows().into_iter().nth(1)).expect("the Settings window");
    let view =
        s.cx.update(|_, cx| handle.downcast::<next_settings::SettingsView>().and_then(|h| h.entity(cx).ok())).expect("Settings' view");
    let mut w = VisualTestContext::from_window(handle, s.cx);
    let settle = |w: &mut VisualTestContext| {
        w.run_until_parked();
        w.update(|window, cx| window.draw(cx).clear());
    };
    let stop = |w: &mut VisualTestContext| w.update(|_, cx| view.read(cx).stop_id().map(str::to_string));
    let page = |w: &mut VisualTestContext| w.update(|_, cx| format!("{:?}", view.read(cx).page()));
    settle(&mut w);
    for _ in 0..10 {
        if page(&mut w) == "Security" {
            break;
        }
        w.simulate_keystrokes("down");
        settle(&mut w);
    }
    assert_eq!(page(&mut w), "Security", "↓ through the pages to Privacy & Security");
    w.simulate_keystrokes("right");
    settle(&mut w);
    assert_eq!(w.update(|_, cx| view.read(cx).side()), Side::Page, "→: into the page");
    for _ in 0..20 {
        if stop(&mut w).as_deref() == Some("security.traces") {
            break;
        }
        w.simulate_keystrokes("down");
        settle(&mut w);
    }
    assert_eq!(stop(&mut w).as_deref(), Some("security.traces"), "↓ to Traces kept for");
    let reads = |w: &mut VisualTestContext| {
        w.update(|_, cx| {
            view.read(cx).rows().iter().find(|r| r.id.as_deref() == Some("security.traces")).map(|r| match &r.kind {
                next_settings::rows::Kind::Info { title, lines, .. } => format!("{title}: {}", lines.join(", ")),
                k => format!("{k:?}"),
            })
        })
    };
    assert_eq!(reads(&mut w).as_deref(), Some("Traces kept for: 90 days"), "the row reads the workspace's days");
    w.simulate_keystrokes("right");
    settle(&mut w);
    assert_eq!(board.borrow().trace_days(), Some(90), "→ changes nothing (and Next sends nothing: it has no write)");
    assert_eq!(stop(&mut w).as_deref(), Some("security.traces"), "and the keys stay on the row");
    assert_eq!(reads(&mut w).as_deref(), Some("Traces kept for: 90 days"), "it still reads 90 days");
    w.simulate_keystrokes("left");
    settle(&mut w);
    assert_eq!(w.update(|_, cx| view.read(cx).side()), Side::Pages, "← goes back to the sidebar (its pages)");
    assert_ne!(stop(&mut w).as_deref(), Some("security.traces"));
}

/// tracekeep, an owner's half (TraceKeep.swift): the same row as the workspace's owner. → a year (UpdateWorkspace
/// traceDays 365), → Forever (0, sent as itself), → again stays at Forever (no wrap); ← to a year is shorter, so it asks
/// first: Esc cancels and sends nothing, ← again and ↩ send 365. Then one core turns down: shown at once, back at the
/// window's next poll, saying why in its status line and in Settings (Swift's says it under the row).
#[gpui::test]
fn g_tracekeep_an_owners_changes(cx: &mut TestAppContext) {
    use next_settings::Side;
    use next_ui::a11y::Screen;
    let mut s = harness::open(cx);
    s.fixture.borrow_mut().workspace.role = next_board::pb::member::Role::ROLE_OWNER;
    let board = s.read(|r| r.board.clone());
    s.press("cmd+,");
    let handle = s.cx.update(|_, cx| cx.windows().into_iter().nth(1)).expect("the Settings window");
    let view =
        s.cx.update(|_, cx| handle.downcast::<next_settings::SettingsView>().and_then(|h| h.entity(cx).ok())).expect("Settings' view");
    let mut w = VisualTestContext::from_window(handle, s.cx);
    let settle = |w: &mut VisualTestContext| {
        w.run_until_parked();
        w.update(|window, cx| window.draw(cx).clear());
    };
    let stop = |w: &mut VisualTestContext| w.update(|_, cx| view.read(cx).stop_id().map(str::to_string));
    let page = |w: &mut VisualTestContext| w.update(|_, cx| format!("{:?}", view.read(cx).page()));
    settle(&mut w);
    for _ in 0..10 {
        if page(&mut w) == "Security" {
            break;
        }
        w.simulate_keystrokes("down");
        settle(&mut w);
    }
    w.simulate_keystrokes("right");
    settle(&mut w);
    assert_eq!(w.update(|_, cx| view.read(cx).side()), Side::Page, "→: into Privacy & Security");
    for _ in 0..20 {
        if stop(&mut w).as_deref() == Some("security.traces") {
            break;
        }
        w.simulate_keystrokes("down");
        settle(&mut w);
    }
    assert_eq!(stop(&mut w).as_deref(), Some("security.traces"), "↓ to Traces kept for");
    let days = || board.borrow().trace_days();
    let acts = |s: &harness::Smoke| s.fixture.borrow().acts().to_vec();
    let mut seen = vec![];
    for _ in 0..3 {
        w.simulate_keystrokes("right");
        settle(&mut w);
        seen.push(days().unwrap_or(-1));
    }
    assert_eq!(seen, [365, 0, 0], "→ a year, → Forever, → again stays at Forever");
    assert_eq!(acts(&s), ["UpdateWorkspace traceDays=365", "UpdateWorkspace traceDays=0"], "0 sent as itself, and nothing for the third");
    // shorter deletes words: it asks, Esc cancels, ↩ deletes
    let asked = |w: &mut VisualTestContext| {
        let f = w.update(|_, cx| view.read(cx).fragment(cx));
        f.nodes.iter().find(|(id, n)| id.0 == next_settings::A_ASK && n.role() == Role::Dialog).map(|(_, n)| n.label().unwrap_or_default().to_string())
    };
    w.simulate_keystrokes("left");
    settle(&mut w);
    assert_eq!(asked(&mut w).as_deref(), Some("Delete agents' run words older than 1 year?"), "← to a year asks first");
    w.simulate_keystrokes("escape");
    settle(&mut w);
    assert_eq!((asked(&mut w), days(), acts(&s).len()), (None, Some(0), 2), "Esc cancels and sends nothing");
    assert_eq!(stop(&mut w).as_deref(), Some("security.traces"), "the keys still on the row");
    w.simulate_keystrokes("left");
    settle(&mut w);
    assert!(asked(&mut w).is_some(), "← asks again");
    w.simulate_keystrokes("enter");
    settle(&mut w);
    assert_eq!((asked(&mut w), days()), (None, Some(365)), "↩ deletes: a year");
    assert_eq!(acts(&s).last().map(String::as_str), Some("UpdateWorkspace traceDays=365"));
    // one core turns down: at once, then back at the next poll, saying why
    s.fixture.borrow_mut().refuse_writes(Some("not yours to change"));
    w.simulate_keystrokes("right");
    settle(&mut w);
    assert_eq!(days(), Some(0), "shown at once");
    s.update(|r, cx| r.sync_board(cx));
    settle(&mut w);
    assert_eq!(days(), Some(365), "put back");
    let line = "Couldn't change Traces kept for: not yours to change";
    assert_eq!(s.read(|r| r.status.clone()), line, "the window's status line says why");
    assert_eq!(w.update(|_, cx| view.read(cx).status().map(str::to_string)).as_deref(), Some(line), "and so does Settings");
    s.fixture.borrow_mut().refuse_writes(None);
}

/// awake (AwakeKeys.swift:58): Settings › Machines with one machine opens its Keep awake page. As the owner (you approved
/// the Air's key): → into the page, 2 and 4 pick While agents work and On a schedule, each sent as keepAwake.mode with the
/// version read; ↓ to Off and Return picks it; Z lets it sleep for an hour (keepAwake.session, awake false), ⌫ on that
/// session ends it (the same path, no session); Esc goes back to the pages, ← does too; S opens the date row under Keep
/// awake until…, Esc folds it away with the keys on the page. A member on a machine nobody approved: 1–4 and Z change
/// nothing and send nothing.
#[gpui::test]
fn g_awake_keep_awake_keys(cx: &mut TestAppContext) {
    awake_by_keys(cx, "owner");
}

/// awake, a member's half (AwakeKeys.swift:146): a machine nobody approved, its page by keys: 3 and Z send nothing
#[gpui::test]
fn g_awake_a_members_machine_reads(cx: &mut TestAppContext) {
    awake_by_keys(cx, "member");
}

fn awake_by_keys(cx: &mut TestAppContext, who: &str) {
    use next_settings::Side;
    {
        let mut s = harness::open(cx);
        {
            let mut f = s.fixture.borrow_mut();
            // one machine: its page at once. The owner's the Air, whose key you approved; the member's nixos, nobody's
            let mut nodes = next_board::Board::nodes(&*f);
            let keep = if who == "owner" { 1 } else { 2 };
            let mut one = serde_json::to_value(&nodes[keep]).unwrap();
            one["online"] = serde_json::json!(true);
            one["settings"] = serde_json::json!({"keepAwake": {"mode": "MODE_OFF"}});
            one["settingsVersion"] = serde_json::json!("v1");
            nodes = vec![serde_json::from_value(one).unwrap()];
            f.awake.nodes = Some(nodes);
            f.workspace.role = next_board::pb::member::Role::ROLE_MEMBER;
        }
        let sent = |s: &harness::Smoke| s.fixture.borrow().awake.acts.clone();
        s.press("cmd+,");
        let handle = s.cx.update(|_, cx| cx.windows().into_iter().nth(1)).expect("the Settings window");
        let view =
            s.cx.update(|_, cx| handle.downcast::<next_settings::SettingsView>().and_then(|h| h.entity(cx).ok())).expect("Settings' view");
        let mut w = VisualTestContext::from_window(handle, s.cx);
        let settle = |w: &mut VisualTestContext| {
            w.run_until_parked();
            w.update(|window, cx| window.draw(cx).clear());
        };
        let stop = |w: &mut VisualTestContext| w.update(|_, cx| view.read(cx).stop_id().map(str::to_string));
        let page = |w: &mut VisualTestContext| w.update(|_, cx| format!("{:?}", view.read(cx).page()));
        let side = |w: &mut VisualTestContext| w.update(|_, cx| view.read(cx).side());
        let key = |w: &mut VisualTestContext, k: &str| {
            w.simulate_keystrokes(k);
            settle(w);
        };
        let down_to = |w: &mut VisualTestContext, id: &str| {
            for _ in 0..20 {
                if stop(w).as_deref() == Some(id) {
                    break;
                }
                key(w, "down");
            }
            stop(w)
        };
        settle(&mut w);
        for _ in 0..12 {
            if page(&mut w) == "Machines" {
                break;
            }
            key(&mut w, "down");
        }
        assert_eq!(page(&mut w), "Machines", "↓ through the pages to Machines");
        key(&mut w, "right");
        assert_eq!((side(&mut w), stop(&mut w).as_deref()), (Side::Page, Some("machines.hour")), "→: into its page");
        if who == "member" {
            key(&mut w, "3");
            key(&mut w, "z");
            assert!(sent(&s).is_empty(), "Keep awake, a member's who didn't approve it: 1–4 and Z change nothing and send nothing: {:?}", sent(&s));
            return;
        }
        key(&mut w, "2");
        key(&mut w, "4");
        let masks = sent(&s);
        assert_eq!(masks.len(), 2, "2 and 4: {masks:?}");
        assert!(masks[0].contains(r#"keepAwake.mode {"keepAwake":{"mode":"MODE_WORKING"}} version=v1"#), "{masks:?}");
        assert!(masks[1].contains(r#"keepAwake.mode {"keepAwake":{"mode":"MODE_SCHEDULE"}} version=v2"#), "{masks:?}");
        assert_eq!(down_to(&mut w, "machines.mode.off").as_deref(), Some("machines.mode.off"), "↓ to Off");
        key(&mut w, "enter");
        assert!(sent(&s).last().unwrap().contains("MODE_OFF"), "Return picks it: {:?}", sent(&s).last());
        key(&mut w, "z");
        let slept = sent(&s).last().cloned().unwrap();
        assert!(slept.contains("keepAwake.session") && slept.contains(r#""awake":false"#), "Z lets it sleep for an hour: {slept}");
        for _ in 0..8 {
            key(&mut w, "up");
        }
        assert_eq!(stop(&mut w).as_deref(), Some("machines.session"), "the session's row, first on the page");
        key(&mut w, "backspace");
        let ended = sent(&s).last().cloned().unwrap();
        assert!(ended.contains(r#"keepAwake.session {"keepAwake":{}}"#), "⌫ on the session ends it: {ended}");
        assert_eq!(stop(&mut w).as_deref(), Some("machines.hour"), "the keys go on to the row under it");
        key(&mut w, "escape");
        assert_eq!(side(&mut w), Side::Pages, "Esc goes back to the sidebar");
        key(&mut w, "right");
        key(&mut w, "left");
        assert_eq!(side(&mut w), Side::Pages, "← goes back to the sidebar too");
        key(&mut w, "right");
        key(&mut w, "s");
        assert_eq!(stop(&mut w).as_deref(), Some("machines.untilrow"), "S opens the date row under Keep awake until…");
        key(&mut w, "escape");
        assert_eq!((side(&mut w), stop(&mut w).as_deref()), (Side::Page, Some("machines.for")), "Esc folds it away, the keys on the page");
    }
}

/// settings (12b, SettingsKeys.swift:80): MCP servers among Settings › Extensions by keys. → into Agents & Extensions is
/// GitHub, whose Return opens its sheet and the sheet's Return closes it; ↓ ↓ ↓ through the servers to Add MCP Server…,
/// Return opens the form on its Name, Return types in it ("git") and Return again goes on to Connects by, → makes it a
/// command, ↓ is then the Command; Esc cancels back to Add, and Return on a server opens its form, Esc back to it. As
/// Swift's, an owner's board with GitHub and two servers (its stub's ListExtensions). Next's GitHub row names no links,
/// so the ↓ Swift takes past GitHub's link first isn't here.
#[gpui::test]
fn g_settings_github_and_mcp_sheets(cx: &mut TestAppContext) {
    use next_settings::Side;
    use next_settings::mcp_form::{ADD, FIRST};
    let mut s = harness::open(cx);
    {
        let mut f = s.fixture.borrow_mut();
        f.workspace.role = next_board::pb::member::Role::ROLE_OWNER;
        f.extensions = [
            serde_json::json!({"id": "github", "name": "GitHub", "version": "1", "kind": "KIND_EXTENSION", "scope": {"all": true}, "runsIn": "RUNS_IN_CORE", "state": "STATE_AVAILABLE"}),
            serde_json::json!({"id": "linear", "name": "linear", "version": "1", "kind": "KIND_MCP", "scope": {"all": true}, "runsIn": "RUNS_IN_NODE", "state": "STATE_AVAILABLE",
                "mcpServer": {"name": {"id": "linear"}, "transport": "TRANSPORT_HTTP", "url": "https://mcp.linear.app/mcp"}}),
            serde_json::json!({"id": "notion", "name": "notion", "version": "1", "kind": "KIND_MCP", "scope": {"machines": [{"name": "mac-m4"}]}, "runsIn": "RUNS_IN_NODE",
                "state": "STATE_AVAILABLE", "mcpServer": {"name": {"id": "notion"}, "transport": "TRANSPORT_HTTP", "url": "https://mcp.notion.com/mcp", "oauth": true,
                "scope": {"machines": [{"name": "mac-m4"}]}, "signedIn": [{"name": "mac-m4"}]}}),
        ]
        .into_iter()
        .map(|v| serde_json::from_value(v).unwrap())
        .collect();
    }
    s.press("cmd+,");
    let handle = s.cx.update(|_, cx| cx.windows().into_iter().nth(1)).expect("the Settings window");
    let view =
        s.cx.update(|_, cx| handle.downcast::<next_settings::SettingsView>().and_then(|h| h.entity(cx).ok())).expect("Settings' view");
    let mut w = VisualTestContext::from_window(handle, s.cx);
    let settle = |w: &mut VisualTestContext| {
        w.run_until_parked();
        w.update(|window, cx| window.draw(cx).clear());
    };
    let press = |w: &mut VisualTestContext, keys: &str| {
        w.simulate_keystrokes(keys);
        settle(w);
    };
    let stop = |w: &mut VisualTestContext| w.update(|_, cx| view.read(cx).stop_id().unwrap_or("nowhere").to_string());
    let page = |w: &mut VisualTestContext| w.update(|_, cx| format!("{:?}", view.read(cx).page()));
    settle(&mut w);
    for _ in 0..10 {
        if page(&mut w) == "Agents" {
            break;
        }
        press(&mut w, "down");
    }
    assert_eq!(page(&mut w), "Agents", "↓ through the pages to Agents & Extensions");
    // 1. → is GitHub; its Return opens its sheet, the sheet's Return closes it
    press(&mut w, "right");
    let github_at = stop(&mut w);
    press(&mut w, "enter");
    let sheet = w.update(|_, cx| view.read(cx).github_open());
    press(&mut w, "enter");
    let closed = !w.update(|_, cx| view.read(cx).github_open());
    assert_eq!((github_at.as_str(), sheet, closed), (FIRST, true, true), "→ is GitHub, Return opens its sheet and the sheet's Return closes it");
    // 2. ↓ ↓ ↓ to Add MCP Server…; Return opens the form on Name, Return types "git", Return goes on, → ↓ is Command
    let mut at = vec![];
    for _ in 0..3 {
        press(&mut w, "down");
        at.push(stop(&mut w));
    }
    press(&mut w, "enter");
    let form_at = stop(&mut w);
    press(&mut w, "enter");
    let typing = w.update(|_, cx| view.read(cx).typing_in().map(str::to_string));
    press(&mut w, "g i t");
    let typed = w.update(|_, cx| view.read(cx).mcp_form().map(|f| f.draft.name.clone()));
    press(&mut w, "enter");
    let after_name = stop(&mut w);
    let still_typing = w.update(|_, cx| view.read(cx).typing_in().is_some());
    press(&mut w, "right");
    press(&mut w, "down");
    let after_command = stop(&mut w);
    assert_eq!(at, ["agents.extension.linear", "agents.extension.notion", ADD], "↓ ↓ ↓ through the servers to Add MCP Server…");
    assert_eq!(form_at, "mcp.edit.name", "Return opens the form on Name");
    assert_eq!(typing.as_deref(), Some("mcp.edit.name"), "Return types in it");
    assert_eq!(typed.as_deref(), Some("git"), "\"git\" typed there");
    assert_eq!((after_name.as_str(), still_typing), ("mcp.edit.transport", false), "Return goes on to Connects by");
    assert_eq!(after_command, "mcp.edit.command", "→ makes it a command, ↓ is then the Command");
    // 3. Esc cancels back to Add; Return on a server opens its form, Esc back to the server
    press(&mut w, "escape");
    let cancelled_to = stop(&mut w);
    press(&mut w, "up");
    press(&mut w, "enter");
    let edit_at = stop(&mut w);
    press(&mut w, "escape");
    let back_to = stop(&mut w);
    assert_eq!(
        (cancelled_to.as_str(), edit_at.as_str(), back_to.as_str()),
        (ADD, "mcp.edit.transport", "agents.extension.notion"),
        "Esc cancels the form back to Add MCP Server…; Return on a server opens its form, Esc back to the server"
    );
    assert_eq!(w.update(|_, cx| view.read(cx).side()), Side::Page, "the keys still in the page");
    assert!(s.fixture.borrow().acts().is_empty(), "nothing saved or removed");
}

/// settings (rows): → into General, ↓ to Zoom, → a step up and ← back, ↓ to Notifications (after Zoom, as Swift's
/// General has it: Zoom is in its first section, SettingsPageContent.swift:190-197) and Space turns the banners off,
/// each written to the settings file; Esc back to the pages
#[gpui::test]
fn g_settings_rows_by_keys(cx: &mut TestAppContext) {
    use next_settings::Side;
    use next_theme::settings::Settings;
    let mut s = harness::open(cx);
    s.settings("zoom = 1\n");
    s.press("cmd+,");
    let handle = s.cx.update(|_, cx| cx.windows().into_iter().nth(1)).expect("the Settings window");
    let view =
        s.cx.update(|_, cx| handle.downcast::<next_settings::SettingsView>().and_then(|h| h.entity(cx).ok())).expect("Settings' view");
    let mut w = VisualTestContext::from_window(handle, s.cx);
    let settle = |w: &mut VisualTestContext| {
        w.run_until_parked();
        w.update(|window, cx| window.draw(cx).clear());
    };
    let stop = |w: &mut VisualTestContext| w.update(|_, cx| view.read(cx).stop_id().map(str::to_string));
    settle(&mut w);
    let page = |w: &mut VisualTestContext| w.update(|_, cx| format!("{:?}", view.read(cx).page()));
    for _ in 0..10 {
        if page(&mut w) == "General" {
            break;
        }
        w.simulate_keystrokes("down");
        settle(&mut w);
    }
    assert_eq!(page(&mut w), "General", "↓ through the pages to General");
    w.simulate_keystrokes("right");
    settle(&mut w);
    assert_eq!(w.update(|_, cx| view.read(cx).side()), Side::Page, "→: into the page");
    let to = |w: &mut VisualTestContext, id: &str, key: &str| {
        for _ in 0..12 {
            if stop(w).as_deref() == Some(id) {
                return;
            }
            w.simulate_keystrokes(key);
            settle(w);
        }
        panic!("{key} never reached {id}: on {:?}", stop(w));
    };
    to(&mut w, "general.zoom", "down");
    w.simulate_keystrokes("right");
    settle(&mut w);
    assert_eq!(Settings::load().zoom, 1.125, "→ on Zoom: a step up, in the file");
    w.simulate_keystrokes("left");
    settle(&mut w);
    assert_eq!(Settings::load().zoom, 1.0, "← a step back");
    to(&mut w, "general.notifications", "down");
    assert_eq!(Settings::load().notifications, "all");
    w.simulate_keystrokes("right");
    settle(&mut w);
    assert_eq!(Settings::load().notifications, "mentions", "→ on Notify me about: the next level, in the file (MB-1122)");
    w.simulate_keystrokes("escape");
    settle(&mut w);
    assert_ne!(w.update(|_, cx| view.read(cx).side()), Side::Page, "Esc: back to the pages");
}

/// settings: the keys go through its pages as soon as it opens: ↓ and j to the next, ↑ and k back
#[gpui::test]
fn g_settings_keys(cx: &mut TestAppContext) {
    let mut s = harness::open(cx);
    s.press("cmd+,");
    let handle = s.cx.update(|_, cx| cx.windows().into_iter().nth(1)).expect("the Settings window");
    let view =
        s.cx.update(|_, cx| handle.downcast::<next_settings::SettingsView>().and_then(|h| h.entity(cx).ok())).expect("Settings' view");
    let mut w = VisualTestContext::from_window(handle, s.cx);
    let page = |w: &mut VisualTestContext| {
        w.run_until_parked();
        w.update(|window, cx| window.draw(cx).clear());
        w.update(|_, cx| format!("{:?}", view.read(cx).page()))
    };
    let first = page(&mut w);
    w.simulate_keystrokes("down");
    let second = page(&mut w);
    assert_ne!(second, first, "↓ moves to the next page, from {first}");
    w.simulate_keystrokes("up");
    assert_eq!(page(&mut w), first, "↑ moves back");
    let main_row = s.read(|r| r.cursor);
    let mut w = VisualTestContext::from_window(handle, s.cx);
    w.simulate_keystrokes("j");
    let moved_main = s.read(|r| r.cursor) != main_row;
    let mut w = VisualTestContext::from_window(handle, s.cx);
    assert!(!moved_main, "j in Settings stays in Settings: it moved the main window's sidebar (the key monitor is app-wide)");
    assert_eq!(page(&mut w), second, "j moves down");
    w.simulate_keystrokes("k");
    assert_eq!(page(&mut w), first, "k moves up");
}

/// clicks (the inbox). a click on an inbox row's words opens its thread
#[gpui::test]
fn g_clicks_on_inbox_rows(cx: &mut TestAppContext) {
    let mut s = harness::open(cx);
    s.press("shift+cmd+i");
    assert_eq!(s.place(), Place::Inbox);
    let n = s.read(|r| r.items.len());
    assert!(n >= 2, "the inbox has rows: {n}");
    let ix = n.min(3) - 1;
    let rect = s.read(|r| r.rects.borrow().get(&(crate::root::A_THREAD_ROW + ix as u64)).copied()).expect("the row is drawn");
    let words = gpui::point(rect.origin.x + gpui::px(24.), rect.origin.y + gpui::px(12.));
    s.cx.simulate_click(words, gpui::Modifiers::none());
    s.draw();
    assert_eq!(s.read(|r| r.item_ix), Some(ix), "the click on its words opened it");
    assert!(s.thread().is_some(), "its thread is open");
}

/// Today's panel opened from the sidebar's row (VEL-208), and Waiting on you's threads with its first's title, as its
/// cards show them.
fn today_panel(s: &mut harness::Smoke) -> (Vec<String>, String) {
    s.with_window(|r, window, cx| r.open_side_panel(crate::sidebar::SidePanel::Today, window, cx));
    s.draw();
    assert!(s.read(|r| r.today_tile().is_some()), "Today's panel");
    s.read(|r| {
        let b = r.board.borrow();
        let waiting = b.needs_you();
        (waiting.iter().map(|t| t.id.clone()).collect(), waiting.first().map(next_board::title).unwrap_or_default())
    })
}

/// clicks (Today's part, CardClicks.swift's todayCardClicks): a Waiting on you card and a Done today line open their
/// link on a click on their words and on their padding alike
#[gpui::test]
fn g_clicks_on_todays_cards(cx: &mut TestAppContext) {
    let mut s = harness::open(cx);
    let (cards, first_title) = today_panel(&mut s);
    assert!(cards.len() >= 2, "Waiting on you's threads: {cards:?}");
    let bounds = |s: &mut harness::Smoke, label: &str| {
        s.nodes()
            .into_iter()
            .find(|(id, n)| (next_today::A_ROOT..next_today::A_ROOT + 10_000).contains(id) && n.role() == Role::List && n.label().is_some_and(|l| l.starts_with(label)))
            .and_then(|(_, n)| n.bounds())
            .unwrap_or_else(|| panic!("Today's list {label} is drawn"))
    };
    let waiting = bounds(&mut s, &first_title);
    // the other card's thread first, so what a click opens is its own
    let other = cards.iter().position(|t| t != "ch_28818").expect("a card on another thread");
    let click = |s: &mut harness::Smoke, from: usize, x: f64, y: f64| {
        let from = cards[from].clone();
        s.update(|r, _| r.open_place(Place::Channel(from)));
        s.draw();
        s.cx.simulate_click(gpui::point(gpui::px(x as f32), gpui::px(y as f32)), gpui::Modifiers::none());
        s.draw();
        s.thread()
    };
    // a card: its badge's line, then its title (the words, 40 points down as the Mac app's check has it); its padding at
    // its top right
    for (what, x, y) in [("words", waiting.x0 + 24., waiting.y0 + 40.), ("padding", waiting.x1 - 6., waiting.y0 + 5.)] {
        assert_eq!(click(&mut s, 1, x, y).as_deref(), Some(cards[0].as_str()), "a Today card's {what} at {x},{y} opened its thread");
        assert!(s.read(|r| r.today_tile().is_some()), "Today stays");
    }
    // Done today's line with a link (a done todo above it has none), scrolled into sight: found by its words, down the
    // list's left; then its right end
    let middle = gpui::point(gpui::px(((waiting.x0 + waiting.x1) / 2.) as f32), gpui::px(500.));
    s.cx.simulate_event(gpui::ScrollWheelEvent { position: middle, delta: gpui::ScrollDelta::Pixels(gpui::point(gpui::px(0.), gpui::px(-700.))), ..Default::default() });
    s.draw();
    let done = bounds(&mut s, "Merge round 12");
    assert!(done.y1 <= 1080., "Done today scrolled up into sight: {done:?}");
    let bottom = done.y1.min(1070.);
    let at = (0..)
        .map(|n| done.y0 + 3. + 5. * n as f64)
        .take_while(|y| *y < bottom)
        .find(|y| click(&mut s, other, done.x0 + 24., *y).as_deref() == Some("ch_28818"))
        .expect("a click on a Done today line's words opened its thread");
    assert!(s.read(|r| r.today_tile().is_some()), "Today stays");
    assert_eq!(click(&mut s, other, done.x1 - 4., at).as_deref(), Some("ch_28818"), "the line's right end opens it too");
}

/// clicks (Today's part, the frame between): Today holds still in the frame drawn between a click's mouse down and
/// its mouse up, the one where the keys come to Today's panel. A ring sized from its share of the row came out two by two in that frame, so everything under
/// the rings sat 126 points lower for it: the mouse up wasn't on the card any more, and every other click on one missed.
#[gpui::test]
fn g_today_holds_still_in_the_frame_a_click_brings_it_the_keys(cx: &mut TestAppContext) {
    let mut s = harness::open(cx);
    let (cards, first_title) = today_panel(&mut s);
    let drawn = |s: &mut harness::Smoke| -> Vec<(u64, Option<next_ui::accesskit::Rect>)> {
        let mut v: Vec<_> = s.nodes().into_iter().filter(|(id, _)| (next_today::A_ROOT..next_today::A_ROOT + 10_000).contains(id)).map(|(id, n)| (id, n.bounds())).collect();
        v.sort_by_key(|(id, _)| *id);
        v
    };
    let first = (first_title, cards.first().cloned());
    let card = s
        .nodes()
        .into_iter()
        .find(|(id, n)| (next_today::A_ROOT..next_today::A_ROOT + 10_000).contains(id) && n.role() == Role::List && n.label().is_some_and(|l| l.starts_with(&first.0)))
        .and_then(|(_, n)| n.bounds())
        .expect("Waiting on you's cards are drawn");
    // the keys elsewhere, on another card's thread; then the mouse goes down on the first card
    let other = cards[1].clone();
    s.with_window(|r, window, cx| {
        r.open_place(Place::Channel(other));
        if let Some(tile) = r.panels.active_tile() {
            r.panels.tiles.focus(tile);
            r.enter_panel(false, window, cx);
        }
    });
    s.draw();
    let before = drawn(&mut s);
    let at = gpui::point(gpui::px((card.x0 + 24.) as f32), gpui::px((card.y0 + 40.) as f32));
    s.cx.simulate_event(gpui::MouseDownEvent { position: at, modifiers: gpui::Modifiers::none(), button: gpui::MouseButton::Left, click_count: 1, first_mouse: false });
    assert!(s.with_window(|r, window, cx| r.today.read(cx).has_keys(window, cx)), "the mouse down brought the keys to Today");
    assert_eq!(drawn(&mut s), before, "Today drawn where it was in the frame between the mouse down and its mouse up");
    s.cx.simulate_event(gpui::MouseUpEvent { position: at, modifiers: gpui::Modifiers::none(), button: gpui::MouseButton::Left, click_count: 1 });
    s.draw();
    assert_eq!(s.thread(), first.1, "so the click opened the card's thread");
}

/// clicks (the thread list's part): a click on a row's words opens it as a click on its padding does
#[gpui::test]
fn g_clicks_on_a_thread_rows_words(cx: &mut TestAppContext) {
    let mut s = harness::open(cx);
    s.inbox_with(3);
    s.update(|r, _| r.open_item(0));
    let rect = s.read(|r| r.rects.borrow().get(&(crate::root::A_THREAD_ROW + 2)).copied()).expect("the third row is drawn");
    let words = gpui::point(rect.origin.x + gpui::px(24.), rect.origin.y + gpui::px(12.));
    s.cx.simulate_click(words, gpui::Modifiers::none());
    s.draw();
    assert_eq!(s.read(|r| r.item_ix), Some(2), "the click on its title opened it");
}

// ---- finder and media: Show in Finder (Finder.swift) and the file viewer's zoom (main.swift's mediaZoomChecks)

/// Opens "Spike results" (ch_30002), whose posts attach the fixture's files, the keys in its list.
fn spike_results(s: &mut harness::Smoke) -> String {
    s.update(|r, _| {
        let ch = "ch_30002".to_string();
        r.open_place(Place::Channel(ch.clone()));
        let ix = r.items.iter().position(|i| i.thread.as_deref() == Some("ch_30002")).expect("Spike results");
        r.open_item(ix);
        r.area = Area::List;
        ch
    })
}

/// A watched folder of the smoke's own (Finder.swift's): ~ is a scratch `home`, core's root `~/Pointman`. render.jpg is
/// there with one of its versions' sizes and plan.pdf with another size; demo-cut.mp4 and timings.csv aren't. Finder is
/// never opened: its reveals are recorded (next_files::local). Returns the folder.
fn watched_folder(s: &mut harness::Smoke, name: &str) -> std::path::PathBuf {
    use next_board::Board as _;
    let home = std::env::temp_dir().join(format!("next-keys-smoke-{name}-{}", std::process::id())).join("home");
    let _ = std::fs::remove_dir_all(&home);
    let root = home.join("Pointman");
    let size = |s: &mut harness::Smoke, id: &str| {
        let f = s.fixture.borrow().file(id).unwrap_or_else(|| panic!("{id} in the fixture"));
        (f.path.clone(), next_files::local::sizes(&f)[0] as usize)
    };
    let (render, n) = size(s, "file_9001");
    let (plan, m) = size(s, "file_9003");
    for (path, len) in [(render, n), (plan, m + 1)] {
        let p = root.join(path);
        std::fs::create_dir_all(p.parent().unwrap()).expect("the scratch watched folder");
        std::fs::write(&p, vec![b'x'; len]).expect("a file in it");
    }
    next_files::local::set_home(Some(home));
    next_files::local::record_reveals();
    s.fixture.borrow_mut().set_watched_root("~/Pointman");
    root
}

/// The Files screen on the open thread's files (its first, render.jpg, open), the keys in it, as l on its sidebar row
/// leaves them.
fn files_screen(s: &mut harness::Smoke) -> gpui::Entity<next_files::FilesView> {
    s.sidebar_to("Files");
    s.press("l");
    assert_eq!((s.place(), s.area()), (Place::Files, Area::List), "l: Files, with the keys");
    let files = s.read(|r| r.files_view()).expect("the Files screen");
    let name = s.cx.read_entity(&files, |f, _| f.file().map(|f| f.name.clone()));
    assert_eq!(name.as_deref(), Some("render.jpg"), "the thread's first file open");
    files
}

fn labelled(s: &mut harness::Smoke, range: std::ops::Range<u64>, label: &str) -> bool {
    s.nodes().into_iter().any(|(id, n)| range.contains(&id) && n.label() == Some(label))
}

/// finder: ⇧F on a post whose file is on this Mac (in the watched folder core says, with one of its sizes) shows it in
/// Finder; on one whose files aren't (one missing, one there with another size), or with none, the status says so and
/// nothing opens. On the file's page ⇧F shows it too, beside its Show in Finder; once the file's gone from the Mac, ⇧F
/// there says so and Show in Finder goes.
#[gpui::test]
fn g_finder_show_in_finder(cx: &mut TestAppContext) {
    let mut s = harness::open(cx);
    let root = watched_folder(&mut s, "finder");
    let render = root.join("renders/render.jpg");
    spike_results(&mut s);
    s.press("l");
    assert_eq!(s.area(), Area::Thread, "l: into its posts");
    s.press("g>g");
    assert_eq!(s.read(|r| r.post_ix), Some(0), "the first post, with no file");
    s.press("shift+f");
    assert_eq!(s.read(|r| r.status.clone()), "That post has no file");
    s.press("j j");
    // its files are named in the tree by their names, not their ids, as the Mac says a post's file ("File: <name>",
    // PostKeys.swift)
    let labels: Vec<String> = s.nodes().into_iter().filter_map(|(_, n)| n.label().map(str::to_string)).collect();
    assert!(labels.iter().any(|l| l == "File: render.jpg"), "a post's file named by its name: {labels:?}");
    let by_id = |l: &str| {
        let l = l.strip_prefix("File: ").unwrap_or(l);
        l.starts_with("file_") && l[5..].chars().all(|c| c.is_ascii_digit())
    };
    assert!(!labels.iter().any(|l| by_id(l)), "none by its id: {labels:?}");
    s.press("shift+f");
    assert_eq!(next_files::local::revealed(), std::slice::from_ref(&render), "⇧F on a post whose file is on this Mac shows it in Finder");
    s.press("j");
    s.press("shift+f");
    assert_eq!(
        s.read(|r| r.status.clone()),
        "That post's file isn't on this Mac",
        "its plan.pdf is there with another size, its timings.csv isn't there"
    );
    assert_eq!(next_files::local::revealed().len(), 1, "and nothing opens");

    // the file's page: ⇧F there too, beside its Show in Finder
    let files = files_screen(&mut s);
    let page = 180_000..190_000;
    assert!(labelled(&mut s, page.clone(), "Show in Finder"), "its page offers Show in Finder");
    s.press("shift+f");
    assert_eq!(next_files::local::revealed(), [render.clone(), render.clone()], "⇧F on the file's page shows it in Finder");
    // once it's gone from the Mac: says so, and Show in Finder goes
    std::fs::remove_file(&render).expect("the file gone");
    s.press("shift+f");
    let (status, here) = s.cx.read_entity(&files, |f, _| (f.status().to_string(), f.here().is_some()));
    assert_eq!((status.as_str(), here), ("That file isn't on this Mac", false));
    assert_eq!(next_files::local::revealed().len(), 2, "nothing more opens");
    assert!(!labelled(&mut s, page, "Show in Finder"), "and Show in Finder goes");
    next_files::local::set_home(None);
    let _ = std::fs::remove_dir_all(root.parent().unwrap());
}

/// files' writes (VEL-46), from a file's page on the fixture. Share… opens the share sheet (iOS's Share to a Channel…)
/// on the channel you came from, your channels listed, the words with the keys; ↓ picks the channel under it and Return
/// posts the words there with the file at the version shown (CreatePost): the sheet goes and the status says where, by
/// its name. Esc sends nothing. Delete… asks first ("Delete this from the board?", Delete All Versions),
/// the screen's keys waiting: Esc sends nothing, Return deletes it (DeleteFile), gone from the list at once and the next
/// file open. One core turns down is back at the next poll, saying why. The Mac has no keys for either (they're its More
/// menu's), so their buttons are pressed as the accessibility tree presses them, and the rest is keys
#[gpui::test]
fn g_files_share_and_delete(cx: &mut TestAppContext) {
    use next_board::pb::__buffa::oneof::block::Family;
    use next_files::{A_ASK, A_ASK_YES, A_DELETE, A_SHARE, A_SHEET, A_SHEET_CHANNEL0, A_SHEET_CHANNELS, Item};
    use next_ui::accesskit::{Action, ActionRequest, NodeId, TreeId};
    let mut s = harness::open(cx);
    let channel = spike_results(&mut s);
    let files = files_screen(&mut s);
    let press = |s: &mut harness::Smoke, id: u64| {
        let req = ActionRequest { action: Action::Click, target_tree: TreeId::ROOT, target_node: NodeId(id), data: None };
        s.cx.update(|window, cx| next_ui::a11y::perform(cx, window, req));
        s.draw();
    };
    let node = |s: &mut harness::Smoke, id: u64| s.nodes().into_iter().find(|(i, _)| *i == id).map(|(_, n)| n);
    let label = |s: &mut harness::Smoke, id: u64| node(s, id).and_then(|n| n.label().map(String::from));
    let acts = |s: &harness::Smoke| s.fixture.borrow().acts().to_vec();
    let ids = |s: &mut harness::Smoke| {
        s.cx.read_entity(&files, |f, _| {
            f.items().iter().filter_map(|i| if let Item::Posted { summary, .. } = i { Some(summary.id.clone()) } else { None }).collect::<Vec<_>>()
        })
    };
    let open = |s: &mut harness::Smoke| s.cx.read_entity(&files, |f, _| f.file().map(|f| f.id.clone()));
    let status = |s: &mut harness::Smoke| s.cx.read_entity(&files, |f, _| f.status().to_string());
    let channel_name = s.read(|r| next_board::title(&r.board.borrow().channels().into_iter().find(|c| c.id == channel).unwrap()));

    // 1. Share…: the sheet, on this channel
    press(&mut s, A_SHARE);
    assert_eq!(label(&mut s, A_SHEET).as_deref(), Some("Share render.jpg"), "Share… opens the sheet");
    assert_eq!(label(&mut s, A_SHEET_CHANNELS), Some(format!("Channel: {channel_name}")), "on the channel you came from");
    let (version, ix, to) = s.cx.read_entity(&files, |f, _| {
        let sh = f.sharing().expect("the sheet");
        (sh.version.clone(), sh.channel as u64, sh.channels[sh.channel + 1].clone())
    });
    assert_eq!(node(&mut s, A_SHEET_CHANNEL0 + ix).and_then(|n| n.is_selected()), Some(true), "its row picked");
    assert!(version.is_some(), "the version shown");
    s.type_text("The halo's gone");
    s.press("down");
    assert_eq!(node(&mut s, A_SHEET_CHANNEL0 + ix + 1).and_then(|n| n.is_selected()), Some(true), "↓: the channel under it");
    assert_eq!(label(&mut s, A_SHEET_CHANNELS), Some(format!("Channel: {}", to.1)));
    s.press("enter");
    assert_eq!(acts(&s), [format!("CreatePost {} file_9001", to.0)], "Return posts it");
    let posted = s.read(|r| r.board.borrow().posts(&to.0).last().cloned()).expect("the post");
    assert!(next_board::post_text(&posted).starts_with("The halo's gone"), "{}", next_board::post_text(&posted));
    let at = posted.blocks.iter().find_map(|b| match &b.family {
        Some(Family::Files(f)) => f.files.iter().find(|x| x.file.as_option().is_some_and(|r| r.id == "file_9001")).map(|x| x.version.as_option().map(|v| v.id.clone())),
        _ => None,
    });
    assert_eq!(at, Some(version.clone()), "the file at the version shown");
    assert!(node(&mut s, A_SHEET).is_none(), "the sheet goes");
    assert_eq!(status(&mut s), format!("Shared to {}", to.1), "by its name, with no # before it");
    press(&mut s, A_SHARE);
    s.press("escape");
    assert!(node(&mut s, A_SHEET).is_none(), "Esc: the sheet goes");
    assert_eq!(acts(&s).len(), 1, "and nothing's sent");

    // 2. Delete…: asks first; the screen's keys wait; Esc sends nothing
    press(&mut s, A_DELETE);
    assert_eq!(label(&mut s, A_ASK).as_deref(), Some("Delete this from the board?"), "Delete… asks first");
    assert_eq!(label(&mut s, A_ASK_YES).as_deref(), Some("Delete All Versions"));
    s.press("j");
    assert_eq!(open(&mut s).as_deref(), Some("file_9001"), "j waits while it asks");
    s.press("escape");
    assert!(node(&mut s, A_ASK).is_none(), "Esc: no question");
    assert_eq!(acts(&s).len(), 1, "nothing sent");
    // Return: every version gone, the next file open
    press(&mut s, A_DELETE);
    s.press("enter");
    assert_eq!(acts(&s).last().map(String::as_str), Some("DeleteFile file_9001"), "Return deletes it");
    assert!(!ids(&mut s).contains(&"file_9001".to_string()), "gone from the list at once: {:?}", ids(&mut s));
    let next = open(&mut s).expect("the next file open");
    assert_ne!(next, "file_9001");
    assert_eq!(status(&mut s), "Deleted render.jpg from the board");

    // 3. core turns one down: back at the next poll, saying why
    s.fixture.borrow_mut().refuse_writes(Some("only its uploader or an admin can delete it"));
    press(&mut s, A_DELETE);
    s.press("enter");
    assert!(!ids(&mut s).contains(&next), "gone at once");
    s.update(|r, cx| r.sync_board(cx));
    s.draw();
    assert!(ids(&mut s).contains(&next), "back at the next poll: {:?}", ids(&mut s));
    let line = "Couldn't delete it: only its uploader or an admin can delete it";
    assert_eq!((status(&mut s), s.read(|r| r.status.clone())), (line.to_string(), line.to_string()), "saying why");
}

/// A picture of one pixel, as a PNG.
const PNG_1X1: [u8; 70] = [
    137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 1, 0, 0, 0, 1, 8, 6, 0, 0, 0, 31, 21, 196, 137, 0, 0,
    0, 13, 73, 68, 65, 84, 120, 156, 99, 112, 104, 56, 240, 31, 0, 5, 4, 2, 128, 60, 158, 3, 128, 0, 0, 0, 0, 73, 69, 78, 68,
    174, 66, 96, 130,
];

/// files with VoiceOver (VEL-46, round 27): the list has every file in it, not only the rows drawn, so VoiceOver counts
/// them all and can move to any. With 200 pictures more on Spike results, the Files list's AXChildren (as macOS's adapter
/// gives them) are every row, in order, each with its place in the set; one not drawn sits past the list's edge, where
/// the list would draw it. ScrollIntoView on the last (VoiceOver moving past the last row on screen) scrolls the list
/// to it and opens nothing; Focus on one not drawn selects it and scrolls it in, the tree's focus on it, opening nothing
/// (g_files_voiceover_cursor_selects_and_return_opens). l and → past the last row on screen scroll the list with the
/// selection
#[gpui::test]
fn g_files_voiceover_counts_and_scrolls(cx: &mut TestAppContext) {
    use next_files::{A_LIST, A_ROW, Item};
    use next_ui::accesskit::{Action, ActionRequest, NodeId, Rect, Role, TreeId};
    let mut s = harness::open(cx);
    let dir = std::env::temp_dir().join(format!("next-keys-smoke-voiceover-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("a scratch folder");
    let paths: Vec<std::path::PathBuf> = (0..200)
        .map(|i| {
            let p = dir.join(format!("frame-{i:03}.png"));
            std::fs::write(&p, PNG_1X1).expect("a picture");
            p
        })
        .collect();
    s.fixture.borrow_mut().post_images("ch_30002", &paths);
    spike_results(&mut s);
    let files = files_screen(&mut s);
    let n = s.cx.read_entity(&files, |f, _| f.items().len());
    assert!(n > 200, "the thread's files and the 200: {n}");
    let act = |s: &mut harness::Smoke, id: u64, action: Action| {
        let req = ActionRequest { action, target_tree: TreeId::ROOT, target_node: NodeId(id), data: None };
        s.cx.update(|window, cx| next_ui::a11y::perform(cx, window, req));
        s.draw();
    };
    let selected = |s: &mut harness::Smoke| {
        s.cx.read_entity(&files, |f, _| f.selected().and_then(|sel| f.items().iter().position(|i| std::ptr::eq(i, sel))))
    };
    let list_box = |s: &mut harness::Smoke| s.nodes().into_iter().find(|(id, _)| *id == A_LIST).and_then(|(_, n)| n.bounds()).expect("the list");
    let inside = |r: Rect, list: Rect| r.y0 >= list.y0 - 0.5 && r.y1 <= list.y1 + 0.5;
    // the rows wholly on screen, by index, as VoiceOver would find them
    let on_screen = |s: &mut harness::Smoke| {
        let list = list_box(s);
        s.ax_children(A_LIST).into_iter().filter(|(_, b)| b.is_some_and(|b| inside(b, list))).map(|(id, _)| (id - A_ROW) as usize).collect::<Vec<_>>()
    };

    // 1. every row, in order, each with its place: VoiceOver counts them all
    let kids = s.ax_children(A_LIST);
    assert_eq!(kids.iter().map(|(id, _)| *id).collect::<Vec<_>>(), (0..n as u64).map(|i| A_ROW + i).collect::<Vec<_>>(), "AXChildren: every row");
    let nodes: std::collections::HashMap<u64, _> = s.nodes().into_iter().collect();
    assert_eq!(nodes[&A_LIST].role(), Role::List);
    for i in 0..n {
        let row = &nodes[&(A_ROW + i as u64)];
        assert_eq!((row.role(), row.position_in_set(), row.size_of_set()), (Role::ListItem, Some(i + 1), Some(n)), "row {i}");
    }
    assert_eq!(nodes[&(A_ROW + n as u64 - 1)].label().map(|l| l.split(':').next().unwrap()), Some("frame-199.png"));
    let shown = on_screen(&mut s);
    assert!(!shown.is_empty() && shown.len() < 30 && shown[0] == 0, "only the first rows are on screen: {shown:?}");
    let list = list_box(&mut s);
    assert!(kids[n - 1].1.is_some_and(|b| b.y0 > list.y1), "the last sits below the list: {:?} {list:?}", kids[n - 1].1);

    // 2. ScrollIntoView on the last: the list scrolls to it, and nothing else opens
    act(&mut s, A_ROW + n as u64 - 1, Action::ScrollIntoView);
    assert_eq!(on_screen(&mut s).last(), Some(&(n - 1)), "the last row on screen");
    assert_eq!(selected(&mut s), Some(0), "the first file still open");
    assert_eq!(s.ax_children(A_LIST).len(), n, "and every row still there");

    // 3. Focus on one not drawn (above now): selected, scrolled in, the tree's focus on it; the first file still open
    assert!(!on_screen(&mut s).contains(&3));
    act(&mut s, A_ROW + 3, Action::Focus);
    assert_eq!((s.cx.read_entity(&files, |f, _| f.selection()), selected(&mut s)), (Some(3), Some(0)));
    assert_eq!(on_screen(&mut s).first(), Some(&3), "in at the top");
    assert_eq!(s.focused(), NodeId(A_ROW + 3), "the tree's focus");

    // 4. l, then →, past the last row on screen: each scrolls the list
    act(&mut s, A_ROW, Action::Click);
    let shown = on_screen(&mut s);
    let last = *shown.last().unwrap();
    assert_eq!(shown.first(), Some(&0));
    assert!(s.cx.read_entity(&files, |f, _| f.items()[..last + 3].iter().all(|i| !matches!(i, Item::Dir { .. }))));
    for _ in 0..last {
        s.press("l");
    }
    // (the list keeps a row's gap below it on screen too: the last row's may nudge it a few points, no row coming in)
    assert_eq!((selected(&mut s), on_screen(&mut s).last()), (Some(last), Some(&last)), "up to the last on screen: no row comes in");
    for (key, at) in [("l", last + 1), ("right", last + 2)] {
        s.press(key);
        assert_eq!(selected(&mut s), Some(at), "{key}");
        let now = on_screen(&mut s);
        assert_eq!(now.last(), Some(&at), "{key} past the last row on screen: the list scrolls: {now:?}");
        assert!(now.first() > shown.first(), "{key}: {now:?}");
        assert_eq!(s.focused(), NodeId(A_ROW + at as u64), "{key}: the tree's focus with it");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// files under VoiceOver's cursor (VEL-46, round 28): with keyboard focus following the cursor, VoiceOver sends Focus to
/// each row it passes. In Finder and the Mac app that selects the row and opens nothing, and so here: the row is
/// selected in the tree (the only one), the tree's focus on it, and the file open on the right stays as it was. ↩ opens
/// the row under the cursor, as a click does, and l goes on from it. A folder's row (This Mac) is selected the same way,
/// and ↩ opens it in the list
#[gpui::test]
fn g_files_voiceover_cursor_selects_and_return_opens(cx: &mut TestAppContext) {
    use next_files::A_ROW;
    use next_ui::accesskit::{Action, ActionRequest, NodeId, TreeId};
    let mut s = harness::open(cx);
    spike_results(&mut s);
    let files = files_screen(&mut s);
    let act = |s: &mut harness::Smoke, id: u64, action: Action| {
        let req = ActionRequest { action, target_tree: TreeId::ROOT, target_node: NodeId(id), data: None };
        s.cx.update(|window, cx| next_ui::a11y::perform(cx, window, req));
        s.draw();
    };
    // the rows the tree has selected, by index
    let picked = |s: &mut harness::Smoke| {
        let mut v: Vec<usize> = s
            .nodes()
            .into_iter()
            .filter(|(id, n)| (A_ROW..A_ROW + 1_000_000).contains(id) && n.is_selected() == Some(true))
            .map(|(id, _)| (id - A_ROW) as usize)
            .collect();
        v.sort();
        v
    };
    let open = |s: &mut harness::Smoke| s.cx.read_entity(&files, |f, _| f.file().map(|f| f.name.clone()));
    let names: Vec<String> = s.cx.read_entity(&files, |f, _| f.items().iter().map(|i| i.name().to_string()).collect());
    assert!(names.len() >= 3, "{names:?}");
    assert_eq!((open(&mut s), picked(&mut s)), (Some(names[0].clone()), vec![0]));

    // 1. the cursor passes rows 1 and 2: each selected in turn, the tree's focus on it, nothing opened
    for i in [1usize, 2] {
        act(&mut s, A_ROW + i as u64, Action::Focus);
        assert_eq!(picked(&mut s), vec![i], "only the row under the cursor selected");
        assert_eq!(s.focused(), NodeId(A_ROW + i as u64), "the tree's focus on it");
        assert_eq!(open(&mut s), Some(names[0].clone()), "row {i}: the first file still open");
    }
    // 2. ↩ opens it
    s.press("enter");
    assert_eq!((open(&mut s), picked(&mut s)), (Some(names[2].clone()), vec![2]), "↩ opens the row under the cursor");
    // 3. l goes on from the cursor's row
    act(&mut s, A_ROW, Action::Focus);
    assert_eq!(open(&mut s), Some(names[2].clone()));
    s.press("l");
    assert_eq!((open(&mut s), picked(&mut s)), (Some(names[1].clone()), vec![1]), "l: the file after the cursor's");

    // 4. This Mac's folders: the cursor selects one and it stays shut; ↩ opens it in the list
    s.cx.update(|_, cx| files.update(cx, |f, cx| f.set_source(next_files::Source::Mac, cx)));
    s.draw();
    let dir = s.cx.read_entity(&files, |f, _| f.items().iter().position(|i| matches!(i, next_files::Item::Dir { .. })));
    let Some(dir) = dir else { panic!("a folder on This Mac") };
    let (count, path) = s.cx.read_entity(&files, |f, _| (f.items().len(), f.folder_path().to_string()));
    act(&mut s, A_ROW + dir as u64, Action::Focus);
    assert_eq!(picked(&mut s), vec![dir]);
    assert_eq!(s.cx.read_entity(&files, |f, _| (f.items().len(), f.folder_path().to_string())), (count, path.clone()), "still shut");
    s.press("enter");
    assert_ne!(s.cx.read_entity(&files, |f, _| f.folder_path().to_string()), path, "↩ opens it");
}

/// files' More menu (VEL-46), from a file's page on the fixture: the rest of the Mac's More menu (AssetDetailView.swift
/// 385-421). More opens its menu and each row, pressed, closes it: Copy Link puts the file's link at the version shown on
/// the clipboard ("Link copied: paste it in a post"), Copy Path its path, Open in Browser opens its file on the board's
/// address, Save As… asks where (the save panel's seam answers, named for the file) and copies its bytes there,
/// Republish from the Mac asks the Mac (CreateJob publish), saying "(when it's back online)" while this Mac's offline,
/// and core's refusal comes back at the next poll. On a video past half a second Copy Link at 1:23.4 adds the moment; on
/// a Resolve timeline Render a Fresh Preview takes Republish's place (CreateJob resolve_render). Jump To's action does
/// the same as the row. The Mac has no keys for them, so the rows are pressed as the accessibility tree presses them
#[gpui::test]
fn g_files_more_menu(cx: &mut TestAppContext) {
    use next_files::{A_COPY_LINK, A_COPY_LINK_AT, A_COPY_PATH, A_MORE, A_MORE_MENU, A_OPEN_IN_BROWSER, A_RENDER, A_REPUBLISH, A_SAVE_AS};
    use next_ui::accesskit::{Action, ActionRequest, NodeId, TreeId};
    let mut s = harness::open(cx);
    spike_results(&mut s);
    let files = files_screen(&mut s);
    let press = |s: &mut harness::Smoke, id: u64| {
        let req = ActionRequest { action: Action::Click, target_tree: TreeId::ROOT, target_node: NodeId(id), data: None };
        s.cx.update(|window, cx| next_ui::a11y::perform(cx, window, req));
        s.draw();
    };
    let node = |s: &mut harness::Smoke, id: u64| s.nodes().into_iter().find(|(i, _)| *i == id).map(|(_, n)| n);
    let label = |s: &mut harness::Smoke, id: u64| node(s, id).and_then(|n| n.label().map(String::from));
    // More, then its row: the menu's there before, gone after
    let more = |s: &mut harness::Smoke, row: u64| {
        press(s, A_MORE);
        assert!(node(s, A_MORE_MENU).is_some(), "More opens its menu");
        assert!(node(s, row).is_some(), "the row {row} in it");
        press(s, row);
        assert!(node(s, A_MORE_MENU).is_none(), "a row closes the menu");
    };
    let acts = |s: &harness::Smoke| s.fixture.borrow().acts().to_vec();
    let status = |s: &mut harness::Smoke| s.cx.read_entity(&files, |f, _| f.status().to_string());
    let clip = |s: &mut harness::Smoke| s.cx.read_from_clipboard().and_then(|c| c.text());

    // 1. Copy Link and Copy Path
    assert!(node(&mut s, A_MORE_MENU).is_none(), "closed at first");
    more(&mut s, A_COPY_LINK);
    assert_eq!(clip(&mut s).as_deref(), Some("pointman://asset/9001?v=9102"), "the file at the version shown");
    assert_eq!(status(&mut s), "Link copied: paste it in a post");
    more(&mut s, A_COPY_PATH);
    assert_eq!((clip(&mut s).as_deref(), status(&mut s).as_str()), (Some("renders/render.jpg"), "Path copied"));

    // 2. Open in Browser: its file on the board's address
    let url = s.cx.read_entity(&files, |f, _| next_board::files::main(f.shown_version().unwrap()).unwrap().url.clone());
    more(&mut s, A_OPEN_IN_BROWSER);
    assert_eq!(s.cx.opened_url(), Some(format!("https://pointman.ai{url}")));

    // 3. Save As…: asked where (the seam, so no panel), named for the file; its bytes copied there
    let dir = std::env::temp_dir().join(format!("keys-smoke-save-as-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let to = dir.join("render.jpg");
    let asked = std::rc::Rc::new(std::cell::RefCell::new(vec![]));
    let (a, t) = (asked.clone(), to.clone());
    s.cx.update_entity(&files, |f, _| {
        f.answer_save_panel(move |name| {
            a.borrow_mut().push(name.to_string());
            Some(t.clone())
        })
    });
    more(&mut s, A_SAVE_AS);
    assert_eq!(asked.borrow().as_slice(), ["render-v2.jpg"], "named for the version's file");
    assert_eq!(status(&mut s), "Saved render.jpg");
    let bytes = s.read(|r| {
        let b = r.board.borrow();
        let f = b.file("file_9001").unwrap();
        b.media(next_board::files::main(f.versions.first().unwrap()).unwrap()).unwrap()
    });
    assert_eq!(std::fs::read(&to).unwrap(), std::fs::read(&bytes).unwrap(), "its bytes there");
    let _ = std::fs::remove_dir_all(&dir);

    // 4. Republish from the Mac: this Mac offline (the footer says so), then online
    assert!(s.read(|r| r.machine_here.is_none()), "no Mac named here: the footer says offline");
    more(&mut s, A_REPUBLISH);
    assert_eq!(acts(&s), [r#"CreateJob publish {"path":"renders/render.jpg"}"#]);
    assert_eq!(status(&mut s), "Asked the Mac to republish (when it's back online)");
    s.update(|r, cx| {
        r.machine_here = Some("mac-m4".into());
        r.refresh_rows();
        r.sync_board(cx);
    });
    more(&mut s, A_REPUBLISH);
    assert_eq!(status(&mut s), "Asked the Mac to republish", "mac-m4's node is online in the fixture");
    // core turns it down: at the next poll, saying why
    s.fixture.borrow_mut().refuse_writes(Some("no machine can publish"));
    more(&mut s, A_REPUBLISH);
    assert_eq!(acts(&s).len(), 3);
    s.update(|r, cx| r.sync_board(cx));
    assert_eq!(status(&mut s), "Couldn't ask the Mac: no machine can publish");
    s.fixture.borrow_mut().refuse_writes(None);

    // 5. a video past half a second: Copy Link at its moment
    s.press("right");
    assert_eq!(s.cx.read_entity(&files, |f, _| f.file().map(|f| f.name.clone())).as_deref(), Some("demo-cut.mp4"), "→: the next file");
    s.cx.update_entity(&files, |f, cx| f.set_playhead(Some(83.44), cx)); // a test has no player: the time it'd say
    s.draw();
    press(&mut s, A_MORE);
    assert_eq!(label(&mut s, A_COPY_LINK_AT).as_deref(), Some("Copy Link at 1:23.4"));
    press(&mut s, A_COPY_LINK_AT);
    assert_eq!(clip(&mut s).as_deref(), Some("pointman://asset/9002?v=9201&t=83.4"));
    assert_eq!(status(&mut s), "Link at 1:23.4 copied");

    // 6. a Resolve timeline: Render a Fresh Preview, not Republish
    let timeline = serde_json::json!({"id": "file_9800", "name": "Edit 3.mov", "path": "resolve/Edit 3.mov", "timeline": {},
        "versions": [{"id": "ver_9801", "number": 1, "timeline": {"name": "Edit 3"},
                      "renditions": [{"role": "video", "name": "Edit 3.mov", "url": "/media/e3/Edit 3.mov", "sha256": "e3"}]}]});
    s.fixture.borrow_mut().add_file(serde_json::from_value(timeline).unwrap());
    s.cx.update_entity(&files, |f, cx| f.open_file("file_9800", None, cx));
    s.draw();
    press(&mut s, A_MORE);
    assert!(node(&mut s, A_REPUBLISH).is_none(), "Resolve's: not republished");
    press(&mut s, A_RENDER);
    assert_eq!(acts(&s).last().map(String::as_str), Some(r#"CreateJob resolve_render {"timeline":"Edit 3"}"#));
    assert_eq!(status(&mut s), "Render queued on the Mac");

    // 7. Jump To's action: the same as the row (the app forwards it to the screen)
    assert!(s.with_window(|r, window, cx| r.run("files.copy_path", window, cx)));
    s.draw();
    assert_eq!((clip(&mut s).as_deref(), status(&mut s).as_str()), (Some("resolve/Edit 3.mov"), "Path copied"));
}

/// A scroll on the trackpad at `at`: its start, `steps` moves of `dy` points (more than 0: towards zooming in), its end.
fn swipe(s: &mut harness::Smoke, at: gpui::Point<gpui::Pixels>, dy: f32, steps: usize) {
    use gpui::{ScrollDelta, ScrollWheelEvent, TouchPhase};
    let event = |dy: f32, phase| ScrollWheelEvent {
        position: at,
        delta: ScrollDelta::Pixels(gpui::point(gpui::px(0.), gpui::px(dy))),
        modifiers: gpui::Modifiers::none(),
        touch_phase: phase,
    };
    s.cx.simulate_event(event(0., TouchPhase::Started));
    for _ in 0..steps {
        s.cx.simulate_event(event(dy, TouchPhase::Moved));
    }
    s.cx.simulate_event(event(0., TouchPhase::Ended));
    s.draw();
}

/// A wheel turned `clicks` clicks up the page (zooming in).
fn wheel(s: &mut harness::Smoke, at: gpui::Point<gpui::Pixels>, clicks: usize) {
    use gpui::{ScrollDelta, ScrollWheelEvent, TouchPhase};
    for _ in 0..clicks {
        s.cx.simulate_event(ScrollWheelEvent {
            position: at,
            delta: ScrollDelta::Lines(gpui::point(0., 3.)),
            modifiers: gpui::Modifiers::none(),
            touch_phase: TouchPhase::Moved,
        });
    }
    s.draw();
}

fn double_click(s: &mut harness::Smoke, at: gpui::Point<gpui::Pixels>) {
    use gpui::{MouseButton, MouseDownEvent, MouseUpEvent};
    for n in 1..=2 {
        let modifiers = gpui::Modifiers::none();
        s.cx.simulate_event(MouseDownEvent { button: MouseButton::Left, position: at, modifiers, click_count: n, first_mouse: false });
        s.cx.simulate_event(MouseUpEvent { button: MouseButton::Left, position: at, modifiers, click_count: n });
    }
    s.draw();
}

/// media: over a file's image a wheel zooms it at the pointer (the page under it doesn't scroll), at 100%, 150% and 75%
/// app zoom, and a double-click fits it again; ⌘= zooms the file's image and ⌘0 fits it, the app's zoom untouched; at
/// fit a scroll the zoom-out way goes to the page, and with the page scrolled one goes to it too, neither zooming; over
/// a thread's inline image a scroll scrolls the thread, and nothing zooms. (A video's frame and a PDF:
/// g_media_zoom_video_and_pdf.)
#[gpui::test]
fn g_media_zoom(cx: &mut TestAppContext) {
    let mut s = harness::open(cx);
    s.cx.simulate_resize(gpui::size(gpui::px(1400.), gpui::px(900.)));
    let channel = spike_results(&mut s);
    let files = files_screen(&mut s);
    let read = |s: &mut harness::Smoke, f: &dyn Fn(&next_files::FilesView) -> f32| s.cx.read_entity(&files, |v, _| f(v));
    let spot = |s: &mut harness::Smoke, at| s.cx.read_entity(&files, |v, _| v.spot_at(at)).expect("on the image");
    let near = |a: (f32, f32), b: (f32, f32)| (a.0 - b.0).abs() < 2e-3 && (a.1 - b.1).abs() < 2e-3;

    // a wheel's clicks zoom in at the pointer, 30% across and halfway down; a spot 15% further across moves away. The
    // window 1050 points wide for each 100% of the app's zoom: the image (16:9) runs edge to edge across its viewer, so
    // no edge holds it, as Swift's checks choose
    for z in [1.0_f32, 1.5, 0.75] {
        s.cx.simulate_resize(gpui::size(gpui::px(1050. * z), gpui::px(900.)));
        s.settings(&format!("zoom = {z}\n"));
        assert_eq!(s.read(|r| r.zoom), z, "the window at {}%", z * 100.);
        let b = s.cx.read_entity(&files, |v, _| v.image_bounds()).expect("the image drawn");
        let p = b.origin + gpui::point(b.size.width * 0.3, b.size.height * 0.5);
        let q = b.origin + gpui::point(b.size.width * 0.45, b.size.height * 0.5);
        let (at_p, at_q, page) = (spot(&mut s, p), spot(&mut s, q), read(&mut s, &|v| f32::from(v.page_offset())));
        wheel(&mut s, p, 4);
        let scale = read(&mut s, &|v| v.zoom().scale);
        assert!(scale > 1.2, "at {}%: four clicks zoom in ({scale})", z * 100.);
        assert!(near(spot(&mut s, p), at_p), "at {}%: the spot under the pointer stays under it", z * 100.);
        assert!(!near(spot(&mut s, q), at_q), "at {}%: one beside it moves away", z * 100.);
        assert_eq!(read(&mut s, &|v| f32::from(v.page_offset())), page, "at {}%: the page under it doesn't scroll", z * 100.);
        double_click(&mut s, p);
        assert_eq!(read(&mut s, &|v| v.zoom().scale), 1., "at {}%: a double-click fits it again", z * 100.);
        assert!(near(spot(&mut s, q), at_q), "at {}%: back where it was", z * 100.);
    }
    s.cx.simulate_resize(gpui::size(gpui::px(1400.), gpui::px(900.)));
    s.settings("zoom = 1.0\n");

    // ⌘= and ⌘0 are the image's while Files has the keys, and leave the app at 100%
    s.press("cmd+=");
    assert_eq!((read(&mut s, &|v| v.zoom().scale), s.read(|r| r.zoom)), (1.5, 1.), "⌘= zooms the file's image, not the app");
    s.press("cmd+0");
    assert_eq!((read(&mut s, &|v| v.zoom().scale), s.read(|r| r.zoom)), (1., 1.), "⌘0 fits it, the app's zoom untouched");

    // at fit, fingers up the trackpad (zooming out, which it can't) go to the page, down to the notes
    let b = s.cx.read_entity(&files, |v, _| v.image_bounds()).unwrap();
    swipe(&mut s, b.origin + gpui::point(b.size.width * 0.3, b.size.height * 0.5), -25., 6);
    let page = read(&mut s, &|v| f32::from(v.page_offset()));
    assert!(page < -2., "at fit a scroll the zoom-out way scrolls the page: {page}");
    assert_eq!(read(&mut s, &|v| v.zoom().scale), 1., "and the image stays fit");
    // with the page scrolled, fingers down over the image go to the page too
    let b = s.cx.read_entity(&files, |v, _| v.image_bounds()).unwrap();
    swipe(&mut s, b.origin + gpui::point(b.size.width * 0.3, b.size.height * 0.8), 10., 2);
    let back = read(&mut s, &|v| f32::from(v.page_offset()));
    assert!(back > page, "with the page scrolled a scroll the zoom-in way scrolls it back: {page} → {back}");
    assert_eq!(read(&mut s, &|v| v.zoom().scale), 1., "and doesn't zoom");

    // in the thread, a scroll over a post's inline image scrolls the thread; nothing there zooms (a window short enough
    // for the thread to scroll)
    s.cx.simulate_resize(gpui::size(gpui::px(1400.), gpui::px(520.)));
    s.update(|r, _| {
        r.open_place(Place::Channel(channel.clone()));
        let ix = r.items.iter().position(|i| i.thread.as_deref() == Some("ch_30002")).unwrap();
        r.open_item(ix);
        r.area = Area::List;
    });
    let inline = |s: &mut harness::Smoke| {
        s.nodes()
            .into_iter()
            // its tile's own node (pressed, it opens the file), named as the Mac says a post's file
            .filter(|(_, n)| n.role() == Role::Button && matches!(n.label(), Some("File: render.jpg" | "File: file_9001")))
            .filter_map(|(_, n)| n.bounds())
            .max_by(|a, b| a.y0.total_cmp(&b.y0))
    };
    let before = inline(&mut s).expect("the newest post's render.jpg drawn in the thread");
    let at = gpui::point(gpui::px(((before.x0 + before.x1) / 2.) as f32), gpui::px(((before.y0 + before.y1) / 2.) as f32));
    swipe(&mut s, at, 20., 2);
    let after = inline(&mut s).map(|r| r.y0);
    assert!(after.is_some_and(|y| y > before.y0 + 20.), "the thread scrolled under the pointer: {} → {after:?}", before.y0);
    assert_eq!((s.read(|r| r.zoom), read(&mut s, &|v| v.zoom().scale)), (1., 1.), "nothing zoomed");
    assert_eq!(s.place(), Place::Channel(channel), "still the thread");
}

needs! {
    /// sidebar: n makes a group, ⇧J ⇧K move, m moves to a group, r renames, d d deletes, u restores; ⇧⌘X Extensions
    g_sidebar_editing => "needs sidebar editing (sidebar.new_group, move, rename, delete, undo) and Extensions";
    /// drop: Rota dropped on each half of a page panel at 100% and 150%
    g_drop_on_a_page_panel => "needs the page panel (a native web view in a panel) and dropping on it";
    /// media (its video and PDF): a scroll zooms a video's frame at the pointer and a double-click fits it; a PDF
    /// scrolls, ⌘-scroll zooms it at the pointer up to 12 times its fit, and ⌘0 fits it (the image's half: g_media_zoom)
    g_media_zoom_video_and_pdf => "needs AVKit's and PDFKit's own views, which a test window can't host (next-files' native: the app zooms them in those views)";
    /// files: a member link opens their profile in a focused panel; again adds none
    g_files_profile_panel => "needs profiles (a profile panel)";
    /// market: Extensions' search, ↩ I h T ⌫ B; ⇧⌘X opens it; the sidebar's lists open as panels
    g_market_extensions_by_keys => "needs the Extensions marketplace (go.extensions)";
    /// node: This Mac's node registers from Applications only, names, settings carried over (no keys)
    g_node_this_mac => "needs This Mac's node";
    /// profiles: Tab in the reply box completes /spawn's --profile and then the profile
    g_profiles_spawn_tab_completion => "needs /spawn completion in the reply box";
    /// signinkeep: /github add opens a sign-in form; ↩ opens its page; the code closes both
    g_signinkeep_sign_in_form => "needs the reply box's sign-in form and the page panel";
    /// tasks: T on a post opens its task card; ↩ opens the newest post; ⌘I project settings
    g_tasks_task_card_from_a_post => "needs the task card from a post (post.task)";
    /// pickers: What goes here?'s 4 swaps in the Terminal picker; ↓↓↩ picks a machine; Esc back
    g_pickers_what_goes_here => "needs terminals as panels of their own and the Terminal picker (machines): Next's terminal sits beside the panels, so What goes here?'s 4 says so";
    /// opens: an opened thread lands on its newest or first unread post, marked; layouts mark only new posts
    g_opens_open_marks => "needs saved layouts (the pane area's: vel29/term2) and the post mark";
    /// clicks: Needs you, search results and project cards open on a click on their words
    g_clicks_on_other_cards => "needs Needs you's records, search results and task cards (the inbox's rows: g_clicks_on_inbox_rows; Today's cards: g_clicks_on_todays_cards)";
    /// refposts: @ on a channel row opens its next mention; P the author, U the post answered, T task, W workflow
    g_refposts_mentions_and_post_refs => "needs sidebar.mention and post.author, replied_to, task, workflow";
    /// refs (2). ⌥⌘L in the sidebar lists its row's references and you; typing you and ↩ opens your profile
    g_refs_sidebar_you_and_your_profile => "needs profiles (you, from the sidebar's foot): ⌥⌘L there says so";
    /// refs (4). ⌥⌘L on a selected post: num ↩ opens PFE-13's card; its author opens their profile
    g_refs_post_tasks_and_author => "needs task cards and profiles: their rows say so (a post's machine passes as g_refs_post_machine_opens_machines_at_it)";
    /// todaybadge: Today's row shows Needs you's red badge while something waits (no keys)
    g_todaybadge_waiting_on_you => "needs needs_you.changed events and Today's Waiting on you setting";
    /// projects: ⌥⌘1, K and ↩ open a board in the thread's place; cards take keys; T opens a post's task
    g_projects_board_extras => "needs the Roadmap, post.task (T), project settings (⌘I) and k/j on the board";
    /// archive: ⇧⌘A archives a project after asking once; the Archived fold; ⇧⌘A restores
    g_archive_projects => "needs project archiving (⇧⌘A) in the sidebar";
    /// needsmenu: right-click Mark Complete / Dismiss; ⌘↩ completes, ⌘⌫ dismisses with Undo
    g_needsmenu_complete_and_dismiss => "needs Needs you's records (needs.complete, needs.dismiss)";
    /// chrome: Night's chrome white, Day's black, Dusk's accent stays the tint (no keys)
    g_chrome_theme_chrome => "needs the themes' chrome colours on the window";
    /// threadmenu: a thread row's menu; ⌘⌫, ⇧⌘U, ⌘↩ on the selected row
    g_threadmenu_row_menu_and_keys => "needs the thread row's menu (needs.dismiss, needs.complete on a row)";
    /// taskclose: ⌥⌘X closes a task as not needed, ⌥⌘O as a duplicate, ⌥⌘⌫ deletes it
    g_taskclose_close_and_delete => "needs task closing keys on the project board (⌥⌘X ⌥⌘O ⌥⌘⌫)";
    /// termcopy: a drag in a terminal panel copies on mouse-up; a double-click copies a word
    g_termcopy_copy_on_select => "needs a native terminal view: copy on select is Ghostty's view's (next-terminal host.rs, mouse-up: a drag's text, a double-click's word, never a click, blank cells or ⌘A; its rule is tested there), and GPUI's tests have no Ghostty view to drag in";
    /// linktask: ⇧T on a post suggests tasks; Esc links none; ↩ links one; the menu unlinks
    g_linktask_link_to_task => "needs Link to Task (post.link_task)";
    /// movetask: ⌥⌘P moves a task to another project, under an epic
    g_movetask_move_to_project => "needs Move to Project (⌥⌘P) on the project board";
    /// refcards: ⌥⌘L on a board's card lists its references; ↩ opens a task or a profile
    g_refcards_card_references => "needs a card's references on the project board (what a task needs, is under, its people): task cards and profiles";
    /// graph: a workflow's graph by keys: hjkl, gg G, ↩ details, o d wires, f fits, [ ] passes, v values
    g_graph_go_workflows_and_graph_extras => "needs the graph's Test pass, draft diff and reject";
    /// voice: an agent's voice picker: ↑↓ jk, Space plays, ⌥← ⌥→ speed, ↩ saves, ⌥⌘V from a profile
    g_voice_picker => "needs the voice picker";
    /// call: a call's pane: M mutes, H raises a hand; F and ↩ force-invite; ⌥⇧⌘H ends
    g_call_pane_keys => "needs calls";
    /// share: in a call, ] cycles shares; S and C share the screen and camera; ⇧S stops
    g_share_in_a_call => "needs calls";
    /// threadarchive: the Archived fold, ⌃⌘E archives and unarchives; R is blocked; the More menu
    g_threadarchive_archived_threads => "needs thread archiving (thread.archive)";
    /// video: video panes attach, draw aspect-fit, follow sight; sound in step; leaving panels closes them (no keys)
    g_video_panes => "needs video panes";
}

/// A status line in the API's own JSON: `state` one of core's (STATE_OVERDUE…), waiting on `on`.
fn status_line(name: &str, state: &str, on: &[&str]) -> next_board::StatusLine {
    serde_json::from_value(serde_json::json!({"member": {"id": format!("mem_{name}"), "name": name}, "state": state,
        "since": "2026-11-07T09:20:00Z", "expectBy": "2026-11-07T03:30:00Z",
        "waitingOn": on.iter().map(|w| serde_json::json!({"id": format!("mem_{w}"), "name": w})).collect::<Vec<_>>()}))
    .expect("a status line")
}

/// statuspill (StatusPill.swift, MB-629: "when multiple agent actions / stuck / etc are in a single thread they all pile
/// up making it hard to read"): one late and two waiting are one pill above the reply box, folded; ⌥⌘S (thread.status)
/// opens it and folds it again; open, it stays open leaving the thread and coming back; a line coming in folds it; one
/// line is its own row, and ⌥⌘S says there's nothing to fold. Read as VoiceOver has it: the pill's `status-pill`, the
/// rows' status nodes
#[gpui::test]
fn g_statuspill_status_lines(cx: &mut TestAppContext) {
    use next_posts::status;
    let mut s = harness::open(cx);
    s.inbox_with(2);
    s.update(|r, _| r.open_item(0));
    let thread = s.thread().expect("a thread");
    let three = vec![
        status_line("typesinbox", "STATE_OVERDUE", &[]),
        status_line("loupe", "STATE_WAITING", &["Typesapps"]),
        status_line("shipwright", "STATE_WAITING", &["Typesstream", "Typesjobs"]),
    ];
    s.fixture.borrow_mut().set_status(&thread, three.clone());
    s.update(|r, cx| r.sync_board(cx));
    s.draw();
    let open = |s: &mut harness::Smoke, lines: &[next_board::StatusLine]| {
        s.cx.update(|_, cx| status::pill_open(cx, &thread, &status::Set::new(lines.to_vec(), vec![])))
    };
    // the rows drawn (each a status node), and the pill's words as VoiceOver reads them
    let rows = |s: &mut harness::Smoke| {
        s.nodes().iter().filter(|(id, n)| n.role() == Role::Status && (109_000..109_100).contains(&(id % 1_000_000_000))).count()
    };
    let pill = |s: &mut harness::Smoke| {
        let id = node_named(s, "status-pill")?;
        s.nodes().into_iter().find(|(i, _)| *i == id.0).map(|(_, n)| (n.label().unwrap_or_default().to_string(), n.is_expanded() == Some(true)))
    };
    let does = |s: &mut harness::Smoke, key: &str| -> String {
        let stroke = Stroke::parse(key).expect("a key");
        s.update(|r, _| match r.keys.feed(&stroke, "window", false, false, Instant::now()) {
            Outcome::Act(id) => id,
            _ => "nothing".into(),
        })
    };

    // 1. one pill, folded; ⌥⌘S opens it, ⌥⌘S again folds it
    assert_eq!(status::Set::new(three.clone(), vec![]).summary(), "1 late · 2 waiting");
    assert_eq!(does(&mut s, "opt+cmd+s"), "thread.status", "⌥⌘S is Show or Hide Agents at Work");
    assert_eq!((pill(&mut s), rows(&mut s), open(&mut s, &three)), (Some(("1 late, 2 waiting".into(), false)), 0, false), "one pill, folded");
    s.press("opt+cmd+s");
    assert_eq!((pill(&mut s), rows(&mut s), open(&mut s, &three)), (Some(("1 late, 2 waiting".into(), true)), 3, true), "⌥⌘S opens it: their rows");
    s.press("opt+cmd+s");
    assert_eq!((rows(&mut s), open(&mut s, &three)), (0, false), "⌥⌘S again folds it");

    // 2. open, it stays open leaving the thread and coming back; a line coming in folds it
    s.press("opt+cmd+s");
    s.update(|r, _| r.open_item(1));
    assert_ne!(s.thread().as_deref(), Some(thread.as_str()), "another thread");
    // (read, it has left the Inbox: back by its own place)
    s.update(|r, _| r.open_place(Place::Channel(thread.clone())));
    s.draw();
    assert_eq!(s.thread().as_deref(), Some(thread.as_str()), "back");
    let kept = (open(&mut s, &three), rows(&mut s));
    assert_eq!(kept, (true, 3), "open, it stays open leaving the thread and coming back");
    let mut four = three.clone();
    four.push(status_line("cairn", "STATE_OFFLINE", &[]));
    s.fixture.borrow_mut().set_status(&thread, four.clone());
    s.update(|r, cx| r.sync_board(cx));
    s.draw();
    assert_eq!((open(&mut s, &three), open(&mut s, &four), rows(&mut s)), (false, false, 0), "a line coming in folds it");
    assert_eq!(pill(&mut s).map(|p| p.0).as_deref(), Some("1 late, 1 offline, 2 waiting"));

    // 3. one line is its row, with nothing to open: ⌥⌘S says so
    s.fixture.borrow_mut().set_status(&thread, vec![status_line("loupe", "STATE_WAITING", &["Typesapps"])]);
    s.update(|r, cx| {
        r.sync_board(cx);
        r.status.clear();
    });
    s.draw();
    assert_eq!((pill(&mut s), rows(&mut s)), (None, 1), "one line is its own row");
    s.press("opt+cmd+s");
    assert_eq!(s.read(|r| r.status.clone()), "Only one line here, already in full", "⌥⌘S says there's nothing to fold");
}

// ---- jumps (main.swift's jumpChecks; James, thread 649 [14218]: "they don't always take me to the message … even
// worse when I've clicked one of those alerts, then I scroll, lose the message, then click again"), on the fixture's
// own core for them (`add_jump_threads`): thread 5000 of 300 posts, 6000 of 30, post 5401 gone

/// Where post `id` is drawn in the window's posts view this frame: its row's bounds, and its list's.
fn drawn_post(s: &mut harness::Smoke, id: &str) -> Option<(gpui::Bounds<gpui::Pixels>, gpui::Bounds<gpui::Pixels>)> {
    let v = s.read(|r| r.posts_view())?;
    s.cx.read_entity(&v, |v, _| {
        let ix = v.posts().iter().position(|p| p.id == id)?;
        let base = v.ctx().seen.borrow().iter().find(|(_, i)| **i == ix).map(|(b, _)| *b)?;
        let row = v.ctx().rects.borrow().get(&base).copied()?;
        Some((row, v.list_viewport()))
    })
}

/// On screen, as Swift's `visible`: drawn, and inside the visible part of its scroll view (12 px in from each end).
fn shown(s: &mut harness::Smoke, id: &str) -> bool {
    drawn_post(s, id).is_some_and(|(row, list)| row.bottom() > list.top() + gpui::px(12.) && row.top() < list.bottom() - gpui::px(12.))
}

/// Landed on: the posts view's selected post (the keys' too, in the posts), on screen.
fn landed(s: &mut harness::Smoke, id: &str) -> bool {
    let Some(v) = s.read(|r| r.posts_view()) else { return false };
    let selected = s.cx.read_entity(&v, |v, _| v.selected().and_then(|i| v.posts().get(i)).is_some_and(|p| p.id == id));
    let keys = s.read(|r| r.post_ix) == s.cx.read_entity(&v, |v, _| v.selected());
    selected && keys && s.area() == Area::Thread && shown(s, id)
}

/// A link tapped in a post, as a post's words write it.
fn tap_link(s: &mut harness::Smoke, link: &str) {
    s.update(|r, cx| r.open_link(link, cx));
}

/// jumps, the side threads' half (main.swift:3508): a link to a post in a side thread opens its side thread inside its
/// thread's panel at that post; the side thread is named for its post; ⌥⌘U goes to that post in the thread, selected,
/// the keys in the thread's posts
#[gpui::test]
fn g_jumps_side_threads(cx: &mut TestAppContext) {
    let mut s = harness::open(cx);
    s.fixture.borrow_mut().add_jump_threads();
    // a side thread under 5255 with 5400 in it, as Swift's stand-in core has
    let reply: next_board::Post = serde_json::from_value(serde_json::json!({"id": "post_5400", "channel": {"id": "ch_5000"},
        "author": {"id": "mem_2", "name": "james"}, "createdAt": "2026-10-20T10:00:00Z", "inThread": {"id": "post_5255"},
        "blocks": [{"id": "block_5400", "text": {"markdown": "Post 5400, in 5255's side thread."}}]}))
    .expect("a post");
    s.fixture.borrow_mut().arrive(reply);
    s.update(|r, _| r.open_place(Place::Channel("ch_5000".into())));
    s.press("opt+cmd+up");
    tap_link(&mut s, "pointman://channel/5000?post=5400");
    s.draw();
    assert_eq!(side_inside(&mut s), Some(("ch_5000".into(), "post_5255".into())), "a link to a post in a side thread: its side thread, inside the thread's panel");
    let at = s.read(|r| r.keyed_side().map(|(_, x)| x.posts.clone())).map(|v| s.cx.read_entity(&v, |v, _| v.selected().map(|i| v.posts()[i].id.clone())));
    assert_eq!(at, Some(Some("post_5400".into())), "at the post the link names");
    let named = s.nodes().into_iter().find(|(_, n)| n.role() == Role::Group && n.label().is_some_and(|l| l.starts_with("Thread: "))).and_then(|(_, n)| n.label().map(str::to_string));
    assert_eq!(named.as_deref(), Some("Thread: velocity's post: Post 5255 of the long thread."), "named for its post");
    s.press("opt+cmd+u");
    assert!(s.read(|r| r.keyed_side().is_none()), "⌥⌘U: the thread has the keys");
    let selected = s.read(|r| r.post_ix.map(|i| r.board.borrow().posts("ch_5000")[i].id.clone()));
    assert_eq!((selected.as_deref(), s.area(), s.thread().as_deref()), (Some("post_5255"), Area::Thread, Some("ch_5000")), "at the side thread's post in the thread");
    assert!(side_inside(&mut s).is_some(), "the side thread stays open beside it");
    // closed, then the post's replies chip (from the tree, as agent-desktop presses it): open again
    s.press("opt+cmd+right cmd+w");
    assert!(side_inside(&mut s).is_none(), "⌘W closed it");
    let chip = s.nodes().into_iter().find(|(_, n)| n.label().is_some_and(|l| l.ends_with("opens the thread"))).map(|(id, _)| id).expect("5255's replies chip");
    let click = next_ui::accesskit::ActionRequest { action: next_ui::accesskit::Action::Click, target_tree: next_ui::accesskit::TreeId::ROOT, target_node: next_ui::accesskit::NodeId(chip), data: None };
    s.cx.update(|window, cx| next_ui::a11y::perform(cx, window, click));
    s.draw();
    s.draw();
    assert_eq!(side_inside(&mut s), Some(("ch_5000".into(), "post_5255".into())), "the replies chip opens its side thread inside the panel");
}

/// jumps: a link to a post (pointman://channel/N?post=M, messageboard:// too) lands on it, on screen in its scroll
/// view, marked with the bar on its leading edge: in the thread that's open; the same link again after ⌘J scrolled it
/// away; a post further back than a page of ListPosts, and forward again; a post in another panel's thread (that
/// panel focused); a post that's gone (the status line says so). The side threads' half: g_jumps_side_threads
#[gpui::test]
fn g_jumps_post_links(cx: &mut TestAppContext) {
    let mut s = harness::open(cx);
    s.fixture.borrow_mut().add_jump_threads();
    // one panel, on thread 5000, at its newest post, the keys in its posts
    s.update(|r, _| r.open_place(Place::Channel("ch_5000".into())));
    s.press("opt+cmd+up");
    assert_eq!(s.thread().as_deref(), Some("ch_5000"));
    assert!(shown(&mut s, "post_5299"), "the thread opens at its newest post");

    // a link to a post in the open thread, not on screen: there
    assert!(!shown(&mut s, "post_5262"), "post 5262 is out of sight to start");
    tap_link(&mut s, "pointman://channel/5000?post=5262");
    assert!(landed(&mut s, "post_5262"), "jump: a link to a post in the open thread scrolls to it");

    // scrolled away, the same link again: back to it
    s.press("cmd+j");
    assert!(shown(&mut s, "post_5299") && !shown(&mut s, "post_5262"), "⌘J: to the newest post, 5262 out of sight");
    tap_link(&mut s, "pointman://channel/5000?post=5262");
    assert!(landed(&mut s, "post_5262"), "jump: the same link again, after scrolling away, goes back to it");

    // the post it lands on is where you are (VEL-75's c): the mark's band across its row, in the accent as
    // the keys are in the posts; over the row so the post stands where the one beside it does; and selected as the
    // accessibility tree has it, so the keys go on from it
    let (marked, _) = drawn_post(&mut s, "post_5262").expect("5262 drawn");
    let (beside, _) = drawn_post(&mut s, "post_5263").expect("5263 drawn");
    assert_eq!(marked.left(), beside.left(), "jump: the mark moves nothing");
    let bar = |s: &mut harness::Smoke, id: u64| s.read(|r| r.posts_view()).and_then(|v| s.cx.read_entity(&v, |v, _| v.ctx().rects.borrow().get(&id).copied()));
    let on_edge = |bar: Option<gpui::Bounds<gpui::Pixels>>, row: gpui::Bounds<gpui::Pixels>| {
        bar.is_some_and(|b| {
            let near = |a: gpui::Pixels, b: gpui::Pixels| (f32::from(a) - f32::from(b)).abs() < 0.5;
            near(b.left(), row.left()) && near(b.top(), row.top()) && near(b.bottom(), row.bottom()) && near(b.right(), row.right())
        })
    };
    let keys_bar = bar(&mut s, next_posts::post::A_MARK);
    assert!(on_edge(keys_bar, marked), "jump: the post it lands on has the band across its row: band {keys_bar:?}, post {marked:?}");
    let keys = s.read(|r| r.posts_view()).is_some_and(|v| s.cx.read_entity(&v, |v, _| v.keys_here()));
    assert!(keys, "jump: the keys in the posts, so the bar is the accent's");
    let selected: Vec<String> = s
        .nodes()
        .into_iter()
        .filter(|(_, n)| n.role() == Role::ListItem && n.is_selected() == Some(true))
        .filter_map(|(_, n)| n.label().map(str::to_string))
        .filter(|l| l.contains("of the long thread"))
        .collect();
    assert!(selected.len() == 1 && selected[0].contains("Post 5262 of"), "the one selected post: {selected:?}");

    // j goes on from it: the post below, picked with the keys, has the bar; the jump's post is no longer landed
    s.press("j");
    let (next, _) = drawn_post(&mut s, "post_5263").expect("5263 drawn");
    let keys_bar = bar(&mut s, next_posts::post::A_MARK);
    let jumped = s.read(|r| r.posts_view()).and_then(|v| s.cx.read_entity(&v, |v, _| v.landed().map(str::to_string)));
    assert!(on_edge(keys_bar, next) && jumped.is_none(), "j: the bar on 5263, nothing landed: bar {keys_bar:?}, landed {jumped:?}, 5263 {next:?}");

    // a post further back than a page of ListPosts (200: 290 posts after it), by an older post's messageboard://: there
    tap_link(&mut s, "messageboard://channel/5000?post=5010");
    assert!(landed(&mut s, "post_5010"), "jump: a post further back than what's loaded loads back to it and lands");
    // and from there forward again, over 250 posts not drawn yet
    tap_link(&mut s, "pointman://channel/5000?post=5262");
    assert!(landed(&mut s, "post_5262"), "jump: forward from far back, over posts not drawn yet, lands");

    // a post in another panel's thread: that panel focused, at the post
    s.press("ctrl+w>v");
    s.press("1");
    s.update(|r, _| r.open_place(Place::Channel("ch_6000".into())));
    let ps = s.panels();
    assert_eq!((ps.len(), s.thread().as_deref()), (2, Some("ch_6000")), "a second panel, on thread 6000");
    s.press("ctrl+w>h");
    assert_eq!((s.focused_panel(), s.thread().as_deref()), (ps[0], Some("ch_5000")), "⌃W h: back to Jumps' panel");
    tap_link(&mut s, "pointman://channel/6000?post=6003");
    assert_eq!(
        (s.panels(), s.focused_panel(), s.thread().as_deref()),
        (ps.clone(), ps[1], Some("ch_6000")),
        "jump: a post in another panel's thread focuses that panel, opening none"
    );
    assert!(landed(&mut s, "post_6003"), "jump: a post in another panel's thread, at the post");

    // a post that's gone: a line says so
    tap_link(&mut s, "pointman://channel/5000?post=5401");
    assert_eq!(s.read(|r| r.status.clone()), "Post 5401 isn't there: it was deleted, or isn't yours to see", "jump: a post that's gone says so");
    assert_eq!((s.focused_panel(), s.thread().as_deref()), (ps[0], Some("ch_5000")), "in its thread's panel");
}

// ---- panels: the KEYS_SMOKE_ONLY groups and 13's lead that Next has

/// The split the tile is a side of, if it's in one.
fn split_axis(n: &next_panes::tiles::Node, tile: u64) -> Option<next_panes::tiles::Axis> {
    use next_panes::tiles::Node;
    match n {
        Node::Leaf(_) => None,
        Node::Split { axis, a, b, .. } => {
            let leaf = |n: &Node| matches!(n, Node::Leaf(t) if t.id == tile);
            if leaf(a) || leaf(b) { Some(*axis) } else { split_axis(a, tile).or_else(|| split_axis(b, tile)) }
        }
    }
}

/// the lead of the last checks (its panel): ⌘D opens a panel where there's room, right of a wide panel, below a tall one
#[gpui::test]
fn s13x_a_new_panel_where_theres_room(cx: &mut TestAppContext) {
    use next_panes::tiles::Axis;
    let mut s = harness::open(cx);
    in_the_posts(&mut s, 1);
    let mut seen = vec![];
    for _ in 0..4 {
        let (w, h) = s.read(|r| {
            let whole = r.rects.borrow().get(&panels::A_PANELS).copied().expect("the panels are drawn");
            let unit = r.panels.tiles.rects().into_iter().find(|(i, _)| *i == r.panels.tiles.focused).expect("the focused panel").1;
            (f32::from(whole.size.width) * unit.w, f32::from(whole.size.height) * unit.h)
        });
        s.press("cmd+d");
        let new = s.focused_panel();
        let axis = s.read(|r| split_axis(&r.panels.tiles.root, new)).expect("the new panel is beside the one it came from");
        assert_eq!(axis, if w >= h { Axis::H } else { Axis::V }, "a {w}×{h} panel: the new one goes along its longer side");
        seen.push(axis);
    }
    assert!(seen.contains(&Axis::H) && seen.contains(&Axis::V), "both ways, as the room changes: {seen:?}");
}

/// navkeys (the panels' part): ⌥⌘← and ⌃W h move the keys panel → panel → list → sidebar, ⌥⌘→ and ⌃W l back
#[gpui::test]
fn g_navkeys_panels(cx: &mut TestAppContext) {
    let mut s = harness::open(cx);
    in_the_posts(&mut s, 1);
    s.press("ctrl+w>v");
    s.press("1");
    let row = s.panels();
    for (left, right) in [("opt+cmd+left", "opt+cmd+right"), ("ctrl+w>h", "ctrl+w>l")] {
        s.with_window(|r, window, cx| {
            r.panels.tiles.focus(row[1]);
            r.enter_panel(false, window, cx);
        });
        let mut went = vec![];
        for _ in 0..3 {
            s.press(left);
            went.push((s.area(), s.focused_panel()));
        }
        assert_eq!(went, [(Area::Thread, row[0]), (Area::List, row[0]), (Area::Sidebar, row[0])], "{left}: panel, list, sidebar");
        let mut back = vec![];
        for _ in 0..3 {
            s.press(right);
            back.push((s.area(), s.focused_panel()));
        }
        assert_eq!(back, [(Area::List, row[0]), (Area::Thread, row[0]), (Area::Thread, row[1])], "{right}: list, panel, panel");
    }
}

/// panelfocus: three panels (a thread, a project, the traces); ⌥H and ⌥L walk across them, on to the list and the
/// sidebar and back, and at every step one thing is marked: the one with the keys
#[gpui::test]
fn g_panelfocus_one_mark(cx: &mut TestAppContext) {
    let mut s = harness::open(cx);
    s.your_keys(&OPT_H_L);
    in_the_posts(&mut s, 1);
    s.press("ctrl+w>v");
    s.press("2");
    s.press("ctrl+w>v");
    s.press("t r a enter");
    let ids = s.panels();
    assert_eq!(ids.iter().map(|t| panel_kind(&mut s, *t)).collect::<Vec<_>>(), ["thread", "project", "traces"]);
    // what's marked, as drawn: each panel's edge (its node's selected) and the sidebar's or the list's
    let marks = |s: &mut harness::Smoke| -> (Vec<usize>, Area) {
        let nodes = s.nodes();
        let marked = ids
            .iter()
            .enumerate()
            .filter(|(_, t)| nodes.iter().any(|(id, n)| *id == panels::panel_node(**t, panels::P_PANEL) && n.is_selected() == Some(true)))
            .map(|(i, _)| i)
            .collect();
        (marked, s.area())
    };
    assert_eq!(marks(&mut s), (vec![2], Area::Thread), "the traces (right) at the start");
    let mut path = vec![];
    for _ in 0..4 {
        s.press("opt+h");
        path.push(marks(&mut s));
    }
    assert_eq!(
        path,
        [(vec![1], Area::Thread), (vec![0], Area::Thread), (vec![], Area::List), (vec![], Area::Sidebar)],
        "⌥H: project, thread, the list, the sidebar: one mark each"
    );
    let mut back = vec![];
    for _ in 0..4 {
        s.press("opt+l");
        back.push(marks(&mut s));
    }
    assert_eq!(
        back,
        [(vec![], Area::List), (vec![0], Area::Thread), (vec![1], Area::Thread), (vec![2], Area::Thread)],
        "⌥L: back the same way"
    );
}

// ---- instructions (Instructions.swift, FLOW-4): a workflow's panel step opens a thread for you with `instructions` and
// `opened_by: "board"`, and the card shows over that panel

/// The right panel's layout entry as it would be saved: its `pane` spec.
fn saved_pane(s: &mut harness::Smoke, tile: u64) -> serde_json::Map<String, serde_json::Value> {
    s.update(|r, cx| {
        let saved = r.saved_panels(cx);
        let id = r.panels.ids.get(&tile).cloned().expect("the panel's id");
        let leaves = saved.tree.leaves();
        let panel = leaves.iter().find(|p| p.id == id).expect("the panel in the saved tree");
        panel.content.as_ref().and_then(|c| c.get("pane")).and_then(|p| p.as_object()).cloned().unwrap_or_default()
    })
}

/// instructions. two panels, the workflow's thread with its instructions having the keys: the card shows them, from
/// @board; another panel's Esc leaves them; Esc with its panel's keys puts them away (kept in the layout); in its reply
/// box Esc is the box's and ⌘↩ is Done (they leave the next save, the thread and @board stay); new ones show again and
/// ⌘↩ with the panel's keys is Done; a 4,000-character text is cut to core's most; Hide, the tab and Done by clicks
#[gpui::test]
fn g_instructions_pane_card(cx: &mut TestAppContext) {
    let mut s = harness::open(cx);
    in_the_posts(&mut s, 2);
    s.press("ctrl+w>v");
    s.press("1");
    s.update(|r, _| r.open_item(1));
    let (left, right) = match s.panels()[..] {
        [l, r] => (l, r),
        ref p => panic!("two panels: {p:?}"),
    };
    assert_eq!(s.focused_panel(), right, "the workflow's panel has the keys");
    let thread = s.thread().expect("the right panel's thread");
    let number = thread.trim_start_matches("ch_").parse::<i64>().expect("a thread number");
    let spec = |words: &str| {
        serde_json::json!({"kind": "thread", "thread": number,
            "pane": {"kind": "channel", "channel": thread, "opened_by": "board", "instructions": words}})
        .as_object()
        .cloned()
    };
    let text = "Check what's waiting to ship. Ship what's green; ask me in the thread about anything red.";
    let set = |s: &mut harness::Smoke, c| {
        s.with_window(|r, window, cx| r.set_panel_content(right, c, window, cx));
        s.draw();
    };
    let shown = |s: &mut harness::Smoke| s.update(|r, cx| r.shown_instructions(right, cx));
    let in_layout = |s: &mut harness::Smoke| saved_pane(s, right).get("instructions").and_then(|v| v.as_str()).map(str::to_string);
    set(&mut s, spec(text));
    let i = shown(&mut s).expect("the card shows");
    assert_eq!((i.text.as_str(), i.by.as_deref()), (text, Some("board")), "its text, from @board");
    assert_eq!(s.thread().as_deref(), Some(thread.as_str()), "on the workflow's thread");
    let card = node_named(&mut s, "pane-instructions").expect("the card in the tree, as the Mac app names it");
    let label = s.nodes().into_iter().find(|(id, _)| *id == card.0).and_then(|(_, n)| n.label().map(str::to_string));
    assert_eq!(label.as_deref(), Some("Instructions from @board"));
    let words = node_named(&mut s, "pane-instructions-text").expect("its text");
    let said = s.nodes().into_iter().find(|(id, _)| *id == words.0).and_then(|(_, n)| n.label().map(str::to_string));
    assert_eq!(said.as_deref(), Some(text), "as written");
    assert!(node_named(&mut s, "pane-instructions-done").is_some() && node_named(&mut s, "pane-instructions-hide").is_some());

    // another panel's keys: Esc isn't the card's
    s.with_window(|r, window, cx| {
        r.panels.tiles.focus(left);
        r.enter_panel(false, window, cx);
    });
    s.press("escape");
    let others_left = shown(&mut s).is_some();
    s.with_window(|r, window, cx| {
        r.panels.tiles.focus(right);
        r.enter_panel(false, window, cx);
    });
    assert!(others_left, "another panel's Esc leaves them");
    assert!(!s.typing() && s.area() == Area::Thread, "the right panel has the keys, nothing typing");

    // Esc with its panel's keys: put away, still in the layout
    s.press("escape");
    assert!(shown(&mut s).is_none(), "Esc puts them away");
    assert_eq!(in_layout(&mut s).as_deref(), Some(text), "kept in the layout");
    assert!(node_named(&mut s, "pane-instructions-show").is_some() && node_named(&mut s, "pane-instructions").is_none(), "a tab shows them again");
    click_named(&mut s, "pane-instructions-show");
    s.draw();
    assert!(shown(&mut s).is_some(), "the tab brings them back");

    // typing in its reply box: Esc is the box's, ⌘↩ is Done
    s.press("opt+cmd+r");
    assert!(s.typing(), "its reply box has the keys");
    s.press("escape");
    let box_kept_esc = shown(&mut s).is_some();
    if !s.typing() {
        s.press("opt+cmd+r");
    }
    assert!(box_kept_esc, "Esc in the reply box stays the box's");
    s.press("cmd+enter");
    assert!(shown(&mut s).is_none() && s.update(|r, cx| r.instructions_of(right, cx)).is_none(), "⌘↩ there is Done");
    let pane = saved_pane(&mut s, right);
    assert!(!pane.contains_key("instructions"), "they leave the next save: {pane:?}");
    assert_eq!(pane.get("opened_by").and_then(|v| v.as_str()), Some("board"), "who opened it stays");
    assert_eq!(pane.get("channel").and_then(|v| v.as_str()), Some(thread.as_str()), "and its channel");
    assert_eq!(s.reply_text(), "", "nothing was sent or typed");

    // new instructions on the same pane show again; ⌘↩ with the panel's keys is Done
    set(&mut s, spec("Ship 1.43 too."));
    assert_eq!(shown(&mut s).map(|i| i.text).as_deref(), Some("Ship 1.43 too."), "new ones show again");
    s.with_window(|r, window, cx| r.enter_panel(false, window, cx));
    assert!(!s.typing());
    s.press("cmd+enter");
    assert!(s.update(|r, cx| r.instructions_of(right, cx)).is_none(), "⌘↩ with the panel's keys is Done");

    // a text past core's most is cut to it
    let long = (0..60).map(|n| format!("Step {}: check the build, its notes and its screenshots before it ships.", n + 1)).collect::<Vec<_>>().join("\n");
    assert!(long.chars().count() > pointman_next::kept::MOST_INSTRUCTIONS);
    set(&mut s, spec(&long));
    assert_eq!(shown(&mut s).map(|i| i.text.chars().count()), Some(pointman_next::kept::MOST_INSTRUCTIONS), "cut to core's most");

    // by clicks, as agent-desktop presses them: Hide, then Done
    click_named(&mut s, "pane-instructions-hide");
    s.draw();
    assert!(shown(&mut s).is_none() && in_layout(&mut s).is_some(), "Hide puts them away");
    click_named(&mut s, "pane-instructions-show");
    s.draw();
    click_named(&mut s, "pane-instructions-done");
    s.draw();
    assert!(in_layout(&mut s).is_none(), "Done takes them off");

    // as keys-smoke-ax.sh does it: from the sidebar, ⌥⌘↑ takes the keys into the posts, and Esc is the card's
    set(&mut s, spec("Read me first."));
    s.update(|r, _| r.area = Area::Sidebar);
    s.press("opt+cmd+up");
    assert_eq!(s.area(), Area::Thread, "⌥⌘↑: the posts have the keys");
    s.press("escape");
    assert!(shown(&mut s).is_none() && in_layout(&mut s).is_some(), "Esc puts them away");
}

// ---- side threads (SideThread.swift's InPanelSides and SideSplit; MB-592, MB-573): a post's side thread inside its
// thread's panel, or in a panel of its own

/// The Every block thread open, the keys in the thread list: its first post velocity's, post_70001.
fn every_block(s: &mut harness::Smoke) {
    s.update(|r, _| {
        r.open_place(Place::Channel("ch_30003".into()));
        r.area = Area::Thread;
    });
}

/// The side thread inside the focused panel: its thread and post.
fn side_inside(s: &mut harness::Smoke) -> Option<(String, String)> {
    s.read(|r| {
        let k = r.panels.focused_key()?;
        r.panels.inside.get(&k).map(|x| (x.thread.clone(), x.root.clone()))
    })
}

/// Where the side thread with the keys has them: (its posts, its reply box), and its posts' selected one of how many.
fn side_keys(s: &mut harness::Smoke) -> Option<(bool, bool, Option<usize>, usize)> {
    use gpui::Focusable as _;
    let views = s.read(|r| r.keyed_side().map(|(_, x)| (x.posts.clone(), x.reply.clone())))?;
    let (posts, reply) = views;
    Some(s.cx.update(|window, cx| {
        let v = posts.read(cx);
        (v.focus_handle(cx).is_focused(window), reply.focus_handle(cx).is_focused(window), v.selected(), v.posts().len())
    }))
}

/// replies (main.swift:3380). ↩ on a post with a side thread opens it beside the thread, to read, at its newest; i types
/// in its reply box; a reply there is posted in the side thread, answering its root, not in the main stream; back in
/// the thread's half, q quotes the selected post in the thread itself
#[gpui::test]
fn g_replies_side_threads(cx: &mut TestAppContext) {
    let mut s = harness::open(cx);
    every_block(&mut s);
    s.fixture.borrow_mut().add_side("ch_30003", "post_70001", 1, "james", |_| "No: what's for you.".into());
    s.press("opt+cmd+up g>g");
    assert_eq!(s.read(|r| r.post_ix), Some(0), "velocity's post selected");
    s.press("enter");
    assert_eq!(side_inside(&mut s), Some(("ch_30003".into(), "post_70001".into())), "↩: its side thread, inside the thread's panel");
    assert_eq!(s.panels().len(), 1, "no new panel");
    assert_eq!(side_keys(&mut s), Some((true, false, Some(1), 2)), "to read: its posts have the keys, at its newest (the post, then 1 reply)");
    assert!(!s.typing(), "not the thread's reply box");
    s.press("i");
    assert_eq!(side_keys(&mut s).map(|k| (k.0, k.1)), Some((false, true)), "i: its reply box types");
    s.type_text("Agreed.");
    s.press("enter");
    let side = s.read(|r| r.board.borrow().side_posts("ch_30003", "post_70001"));
    let last = side.last().expect("the side thread");
    assert_eq!(next_board::post_text(last), "Agreed.", "the reply is posted in the side thread");
    assert_eq!(last.in_thread.as_option().map(|r| r.id.as_str()), Some("post_70001"), "answering its root");
    assert!(!s.read(|r| r.board.borrow().posts("ch_30003").iter().any(|p| p.id == last.id)), "not in the main stream");
    assert_eq!(side_keys(&mut s).map(|k| k.3), Some(3), "and its view shows it");
    // the thread's half: Esc to the side's posts, ⌥⌘← across; q quotes there, in the thread's own reply box
    s.press("escape");
    assert_eq!(side_keys(&mut s).map(|k| (k.0, k.1)), Some((true, false)), "Esc: its posts again");
    s.press("opt+cmd+left");
    assert!(s.read(|r| r.keyed_side().is_none()), "⌥⌘←: the thread's half has the keys");
    s.press("q");
    assert!(s.typing(), "q: the thread's reply box");
    let reply = s.read(|r| r.reply.clone());
    let target = s.cx.read_entity(&reply, |b, _| (b.target().reply_to.clone(), b.target().in_thread.clone()));
    assert_eq!(target, (Some("post_70001".into()), None), "q answers the post in the thread itself, not in its side thread");
}

/// pinned (PinnedKeys.swift). ⇧P on a selected post pins it at once (its mark, and Undo in the toast), then core's
/// PinPost {side: false}; ⇧P again unpins it (UnpinPost); Undo puts it back as it was, core hearing the pin and then the
/// unpin; ⌥⇧P on a post without a side thread says what to press, and on a side thread's root pins it with its side
/// thread; one core turns down goes back at the next poll, saying why in core's words; the Pinned panel lists the new pin
/// first, ↩ opens its side thread inside its thread's panel, and ⌫ unpins the selected one, the selection on to the
/// next. Not here: a post's right-click menu (Next has none), and another device's pin events (next-live's tests).
#[gpui::test]
fn g_pinned_posts(cx: &mut TestAppContext) {
    use next_ui::a11y::Screen as _;
    use pointman_next::root::writes::A_TOAST_UNDO;
    let mut s = harness::open(cx);
    every_block(&mut s);
    s.fixture.borrow_mut().add_side("ch_30003", "post_70001", 1, "james", |_| "A reply.".into());
    let second = s.read(|r| r.board.borrow().posts("ch_30003")[1].id.clone());
    let pinned = |s: &mut harness::Smoke, post: &str| s.read(|r| r.board.borrow().pinned(post));
    let acts = |s: &mut harness::Smoke| s.fixture.borrow().acts().to_vec();
    let toast = |s: &mut harness::Smoke| s.read(|r| r.pin_undo.as_ref().map(|u| u.said()));
    let pin_act = |post: &str, side: bool| format!("PinPost {post} side={side}");
    let unpin_act = |post: &str| format!("UnpinPost {post}");

    // 1. ⇧P on a selected post: pinned at once, its mark in its node, Undo in the toast; then PinPost {side: false}
    s.press("opt+cmd+up g>g j");
    s.press("shift+p");
    assert_eq!(pinned(&mut s, &second), Some(false), "pinned at once");
    assert_eq!(toast(&mut s), Some("Pinned"));
    assert_eq!(acts(&mut s), [pin_act(&second, false)]);
    s.draw();
    let nodes = s.nodes();
    assert!(nodes.iter().any(|(_, n)| n.role() == Role::ListItem && n.description() == Some("Pinned")), "its node says it's pinned");
    assert!(nodes.iter().any(|(id, n)| *id == A_TOAST_UNDO && n.label() == Some("Undo")), "Undo in the toast");
    assert!(
        nodes.iter().any(|(id, n)| *id == A_TOAST_UNDO && n.supports_action(next_ui::accesskit::Action::Click)),
        "Undo can be pressed from the tree (agent-desktop's click needs the action)"
    );

    // 2. ⇧P again: unpinned, UnpinPost
    s.press("shift+p");
    assert_eq!(pinned(&mut s, &second), None);
    assert_eq!(toast(&mut s), Some("Unpinned"));
    assert_eq!(acts(&mut s).last(), Some(&unpin_act(&second)));

    // 3. ⇧P, then Undo (its button, pressed in the tree): unpinned again at once, core hearing the pin, then the unpin
    s.press("shift+p");
    let undo = next_ui::accesskit::ActionRequest {
        action: next_ui::accesskit::Action::Click,
        target_tree: next_ui::accesskit::TreeId::ROOT,
        target_node: next_ui::accesskit::NodeId(A_TOAST_UNDO),
        data: None,
    };
    assert!(s.update(|r, cx| r.act(&undo, cx)), "Undo takes the press");
    assert_eq!(pinned(&mut s, &second), None, "back as it was");
    assert_eq!(acts(&mut s)[2..], [pin_act(&second, false), unpin_act(&second)]);
    assert_eq!(toast(&mut s), None, "Undo's done");

    // 4. ⌥⇧P: a post with no side thread says what to press; the side thread's root pins with it
    s.press("opt+shift+p");
    assert!(s.read(|r| r.status.starts_with("Only a thread's first post pins with it")), "{}", s.read(|r| r.status.clone()));
    assert_eq!(acts(&mut s).len(), 4, "nothing asked");
    s.press("k");
    s.press("opt+shift+p");
    assert_eq!(pinned(&mut s, "post_70001"), Some(true));
    assert_eq!(toast(&mut s), Some("Pinned with its thread"));
    assert_eq!(acts(&mut s).last(), Some(&pin_act("post_70001", true)));

    // 5. one core turns down: shown at once, back at the next poll, saying why; Undo goes with it
    s.fixture.borrow_mut().refuse_writes(Some("this board is read-only"));
    s.press("j");
    s.press("shift+p");
    assert_eq!(pinned(&mut s, &second), Some(false), "at once");
    s.update(|r, cx| r.sync_board(cx));
    assert_eq!(pinned(&mut s, &second), None, "put back");
    assert_eq!(s.read(|r| r.status.clone()), "Couldn't pin it: this board is read-only");
    assert_eq!(toast(&mut s), None);
    s.fixture.borrow_mut().refuse_writes(None);

    // 6. Pinned: the new pin first; ↩ opens its side thread inside its thread's panel
    s.with_window(|r, window, cx| r.open_side_panel(pointman_next::sidebar::SidePanel::Pinned, window, cx));
    s.draw();
    let panel = s.read(|r| {
        r.panels.held.values().find_map(|p| match p {
            Panel::Pinned(v) => Some(v.clone()),
            _ => None,
        })
    });
    let panel = panel.expect("a Pinned panel");
    let first = s.cx.read_entity(&panel, |v, _| v.pins().first().map(|p| p.post.clone()));
    assert_eq!(first.as_deref(), Some("post_70001"), "the newest pin first");
    s.cx.update(|window, cx| panel.update(cx, |v, cx| v.take_keys(window, cx)));
    s.press("enter");
    s.draw();
    let inside = s.read(|r| r.panels.inside.values().map(|x| (x.thread.clone(), x.root.clone())).collect::<Vec<_>>());
    assert_eq!(inside, [("ch_30003".to_string(), "post_70001".to_string())], "its side thread, inside the thread's panel");

    // 7. ⌫ in Pinned: the selected one unpinned at once, with Undo, the selection on to the next
    s.cx.update(|window, cx| panel.update(cx, |v, cx| v.take_keys(window, cx)));
    s.press("backspace");
    assert_eq!(pinned(&mut s, "post_70001"), None);
    assert_eq!(acts(&mut s).last(), Some(&unpin_act("post_70001")));
    assert_eq!(toast(&mut s), Some("Unpinned"));
    let (first, picked) = s.cx.read_entity(&panel, |v, _| (v.pins().first().map(|p| p.post.clone()), v.selected.clone()));
    assert_eq!((first.as_deref(), picked.as_deref()), (Some("post_37436"), Some("post_37436")), "gone from the list, the next one selected");
}

/// VEL-177: a key goes to the view that has the focus. With a pin's side thread open inside its thread's panel (and so
/// still holding the keys there), Pinned given the keys back takes ⌫ itself: the pin is unpinned, and the side thread's
/// selected post, your own, is neither deleted nor asked about. Before, the side thread's posts took ⌫ as Delete.
#[gpui::test]
fn g_pinned_backspace_not_the_side_threads(cx: &mut TestAppContext) {
    let mut s = harness::open(cx);
    every_block(&mut s);
    s.fixture.borrow_mut().add_side("ch_30003", "post_70001", 1, "james", |_| "My reply.".into());
    let pinned = |s: &mut harness::Smoke, post: &str| s.read(|r| r.board.borrow().pinned(post));

    // the side thread's root pinned with it (⌥⇧P), then Pinned's ↩: its side thread inside the thread's panel, with the
    // keys, on its newest reply (yours)
    s.press("opt+cmd+up g>g");
    s.press("opt+shift+p");
    assert_eq!(pinned(&mut s, "post_70001"), Some(true));
    s.with_window(|r, window, cx| r.open_side_panel(pointman_next::sidebar::SidePanel::Pinned, window, cx));
    s.draw();
    let panel = s.read(|r| {
        r.panels.held.values().find_map(|p| match p {
            Panel::Pinned(v) => Some(v.clone()),
            _ => None,
        })
    });
    let panel = panel.expect("a Pinned panel");
    s.cx.update(|window, cx| panel.update(cx, |v, cx| v.take_keys(window, cx)));
    s.press("enter");
    s.draw();
    let side = s.read(|r| r.keyed_side().map(|(_, x)| x.posts.clone())).expect("the side thread has the keys");
    let reply = s.cx.read_entity(&side, |v, _| v.selected().map(|i| v.posts()[i].clone())).expect("its reply selected");
    assert!(s.read(|r| r.board.borrow().is_mine(&reply)), "the selected reply is yours, so Delete would ask");

    // Pinned given the keys back: ⌫ is its Unpin, not the side thread's Delete
    s.cx.update(|window, cx| panel.update(cx, |v, cx| v.take_keys(window, cx)));
    s.press("backspace");
    assert_eq!(pinned(&mut s, "post_70001"), None, "unpinned");
    assert!(!s.cx.has_pending_prompt(), "no \"Delete this post?\"");
    let on_board = s.read(|r| r.board.borrow().side_posts("ch_30003", "post_70001").iter().any(|p| p.id == reply.id));
    assert!(on_board, "the side thread's reply is still on the board");
    let shown = s.cx.read_entity(&side, |v, _| v.posts().iter().any(|p| p.id == reply.id));
    assert!(shown, "and still in the side thread");
}

/// replies (F; main.swift:3494): F on a post follows its side thread at once (CreateFollow {post}) and says so; its
/// side thread's header says Following; F there stops (DeleteFollow), the header's Follow follows again, and one core
/// turns down goes back at the next poll, saying why. The rest of replies passes as g_replies_side_threads.
#[gpui::test]
fn g_replies_follow(cx: &mut TestAppContext) {
    use next_ui::a11y::Screen as _;
    let mut s = harness::open(cx);
    every_block(&mut s);
    s.fixture.borrow_mut().add_side("ch_30003", "post_70001", 1, "james", |_| "A reply.".into());
    let following = |s: &mut harness::Smoke| s.read(|r| r.board.borrow().following("post_70001"));
    let acts = |s: &mut harness::Smoke| s.fixture.borrow().acts().to_vec();
    let header = |s: &mut harness::Smoke| {
        s.draw();
        s.nodes().into_iter().find(|(id, n)| (66_000..67_000).contains(id) && n.label().is_some_and(|l| l.starts_with("Follow"))).map(|(id, n)| (id, n.label().unwrap().to_string()))
    };
    assert_eq!(following(&mut s), Some(false));
    s.press("opt+cmd+up g>g");
    s.press("f");
    assert_eq!(following(&mut s), Some(true), "followed at once");
    assert_eq!(acts(&mut s), ["CreateFollow post_70001"]);
    assert_eq!(s.read(|r| r.status.clone()), "Following its thread: replies come to your inbox");
    // its side thread: the header says Following; F there stops
    s.press("enter");
    assert_eq!(side_keys(&mut s).map(|k| (k.0, k.1)), Some((true, false)), "its posts have the keys");
    assert_eq!(header(&mut s).map(|h| h.1).as_deref(), Some("Following"));
    s.press("f");
    assert_eq!(following(&mut s), Some(false));
    assert_eq!(acts(&mut s).last().map(String::as_str), Some("DeleteFollow post_70001"));
    assert_eq!(s.read(|r| r.status.clone()), "Stopped following its thread");
    // the header's Follow, pressed in the tree: followed again (the press is done after the frame, as a click's)
    let (id, label) = header(&mut s).expect("the header's Follow");
    assert_eq!(label, "Follow");
    let press = next_ui::accesskit::ActionRequest {
        action: next_ui::accesskit::Action::Click,
        target_tree: next_ui::accesskit::TreeId::ROOT,
        target_node: next_ui::accesskit::NodeId(id),
        data: None,
    };
    assert!(s.update(|r, cx| r.act(&press, cx)));
    s.draw();
    assert_eq!(following(&mut s), Some(true));
    assert_eq!(header(&mut s).map(|h| h.1).as_deref(), Some("Following"));
    // turned down: unfollowed at once, followed again at the next poll, and why
    s.fixture.borrow_mut().refuse_writes(Some("offline"));
    s.press("f");
    assert_eq!(following(&mut s), Some(false), "at once");
    s.update(|r, cx| r.sync_board(cx));
    assert_eq!(following(&mut s), Some(true), "put back");
    assert_eq!(s.read(|r| r.status.clone()), "Couldn't unfollow: offline");
}

/// sideinpanel (SideInPanel.swift). A side thread opens inside its thread's panel, beside it, typing (↩ on a post with
/// none starts one); ⌥⌘← and ⌥⌘→ move the keys between the halves; in a narrow panel it's under the thread and ⌥⌘↑ ⌥⌘↓
/// move them; ⇧⌘O moves it to a panel of its own; the thread's panel showing another thread closes one inside it, while
/// one in its own panel stays; ⌘W with its keys closes it, the thread keeping its panel
#[gpui::test]
fn g_sideinpanel_side_thread_keys(cx: &mut TestAppContext) {
    let mut s = harness::open(cx);
    every_block(&mut s);
    s.press("opt+cmd+up g>g j");
    let second = s.read(|r| r.board.borrow().posts("ch_30003")[1].id.clone());
    s.press("enter");
    assert_eq!(side_inside(&mut s), Some(("ch_30003".into(), second.clone())), "↩ on a post with no side thread: one starts, inside its panel");
    assert_eq!(side_keys(&mut s).map(|k| (k.0, k.1)), Some((false, true)), "typing in its reply box");
    s.draw();
    let halves = |s: &mut harness::Smoke| {
        let nodes = s.nodes();
        let side = nodes.iter().find(|(_, n)| n.role() == Role::Group && n.label().is_some_and(|l| l.starts_with("Thread: "))).and_then(|(_, n)| n.bounds());
        let list = nodes.iter().find(|(_, n)| n.label() == Some("Posts in Every block")).and_then(|(_, n)| n.bounds());
        (list, side)
    };
    let (list, side) = halves(&mut s);
    let (list, side) = (list.expect("the thread's posts"), side.expect("the side thread, named for its post"));
    assert!(side.x0 >= list.x1 - 1. && side.y0 < list.y1 && side.y1 > list.y0, "wide: beside the thread ({list:?}, {side:?})");
    s.press("escape");
    s.press("opt+cmd+left");
    assert!(s.read(|r| r.keyed_side().is_none()) && s.area() == Area::Thread, "⌥⌘←: the thread's half");
    s.press("opt+cmd+right");
    assert_eq!(side_keys(&mut s).map(|k| (k.0, k.1)), Some((true, false)), "⌥⌘→: the side thread's posts");
    // narrow: one over the other, ⌥⌘↑ ⌥⌘↓ between them
    // (no list beside a channel: its panel is the window's but for the sidebar, under 660 pt here)
    s.cx.simulate_resize(gpui::size(gpui::px(850.), gpui::px(900.)));
    s.draw();
    s.draw();
    let (list, side) = halves(&mut s);
    let (list, side) = (list.unwrap(), side.unwrap());
    assert!(side.y0 >= list.y1 - 1. && side.x0 < list.x1 && side.x1 > list.x0, "narrow: under the thread ({list:?}, {side:?})");
    s.press("opt+cmd+up");
    assert!(s.read(|r| r.keyed_side().is_none()), "⌥⌘↑: the thread above");
    s.press("opt+cmd+down");
    assert!(s.read(|r| r.keyed_side().is_some()), "⌥⌘↓: the side thread under it");
    s.cx.simulate_resize(gpui::size(gpui::px(1920.), gpui::px(1080.)));
    s.draw();
    // ⇧⌘O: a panel of its own, which stays when the thread's panel shows another thread
    s.press("shift+cmd+o");
    assert_eq!(s.panels().len(), 2, "⇧⌘O: a panel of its own");
    assert_eq!(side_inside(&mut s), None, "and not inside any more");
    let own = s.read(|r| r.keyed_side().map(|(_, x)| (x.thread.clone(), x.root.clone())));
    assert_eq!(own, Some(("ch_30003".into(), second.clone())), "the same side thread, with the keys");
    // a second one inside the thread's panel, then the panel to another thread: the one inside closes, its own stays
    s.press("opt+cmd+left g>g");
    s.press("enter");
    assert!(side_inside(&mut s).is_some(), "another side thread inside the thread's panel");
    s.press("escape opt+cmd+left");
    s.update(|r, _| r.open_place(Place::Channel("ch_31002".into())));
    s.draw();
    assert_eq!(s.read(|r| r.panels.inside.len()), 0, "the panel on another thread: the one inside closed");
    assert!(s.read(|r| r.panels.held.values().any(|p| matches!(p, panels::Panel::Side(_)))), "the one in its own panel stays");
    // ⌘W with the keys in a side thread inside: it closes, the thread keeps its panel
    every_block(&mut s);
    s.press("opt+cmd+up g>g");
    s.press("enter");
    let before = s.panels().len();
    assert!(side_inside(&mut s).is_some() && s.read(|r| r.keyed_side().is_some()));
    s.press("cmd+w");
    assert_eq!((side_inside(&mut s), s.panels().len()), (None, before), "⌘W: the side thread closed, the panels as they were");
    assert_eq!((s.area(), s.thread().as_deref()), (Area::Thread, Some("ch_30003")), "the thread keeps its panel and the keys");
}

/// sideheader (SideHeader.swift). The side thread of a post with 20 replies, more than its panel shows: it opens at its
/// newest reply, its header (Follow on its right) at the top of its half there, after a scroll to its root, and back at
/// the newest, at 100% and 150%
#[gpui::test]
fn g_sideheader_stays_put(cx: &mut TestAppContext) {
    let mut s = harness::open(cx);
    every_block(&mut s);
    s.fixture.borrow_mut().add_side("ch_30003", "post_70001", 20, "loupe", |i| format!("Reply {}: the header should stay where it is while these scroll.\nA second line.\nA third.", i + 1));
    for zoom in ["cmd+0", "cmd+= cmd+= cmd+="] {
        s.press(zoom);
        s.press("escape escape");
        s.update(|r, _| r.area = Area::List);
        s.press("opt+cmd+up g>g enter");
        assert_eq!(side_keys(&mut s).map(|k| (k.0, k.2, k.3)), Some((true, Some(20), 21)), "{zoom}: its side thread opens beside the thread, at its newest reply");
        let header = |s: &mut harness::Smoke| {
            s.draw();
            let nodes = s.nodes();
            let side = nodes.iter().find(|(_, n)| n.role() == Role::Group && n.label().is_some_and(|l| l.starts_with("Thread: "))).and_then(|(_, n)| n.bounds());
            let head = nodes.iter().find(|(_, n)| n.role() == Role::Heading && n.label().is_some_and(|l| l.starts_with("Thread: "))).and_then(|(_, n)| n.bounds());
            let follow = nodes.iter().find(|(id, n)| (65_000..67_000).contains(id) && n.label() == Some("Follow")).and_then(|(_, n)| n.bounds());
            (side, head, follow)
        };
        let at_top = |s: &mut harness::Smoke, when: &str| {
            let (side, head, follow) = header(s);
            let (side, head, follow) = (side.expect("the side half"), head.expect("its header"), follow.expect("Follow"));
            assert!((head.y0 - side.y0).abs() <= 2., "{zoom}, {when}: the header at the top of its half ({head:?} in {side:?})");
            assert!(follow.y0 >= head.y0 && follow.y1 <= head.y1 + 1. && follow.x1 <= side.x1 + 1., "{zoom}, {when}: Follow in sight in it ({follow:?})");
        };
        at_top(&mut s, "at its newest");
        s.press("g>g");
        assert_eq!(side_keys(&mut s).map(|k| k.2), Some(Some(0)), "g g: its root");
        at_top(&mut s, "scrolled to its root");
        s.press("shift+g");
        assert_eq!(side_keys(&mut s).map(|k| k.2), Some(Some(20)), "G: its newest again");
        at_top(&mut s, "back at its newest");
        s.press("cmd+w");
        assert!(side_inside(&mut s).is_none());
    }
    s.press("cmd+0");
}

/// sidelong (SideLong.swift). James's 40-line paste of Terminal output goes in a side thread's reply box whole and is
/// posted in the side thread; the side thread never shows an empty half as it's sent; your new post stays in sight,
/// folded as a long post is; Show less on it at the half's end leaves it in sight
#[gpui::test]
fn g_sidelong_side_thread_paste(cx: &mut TestAppContext) {
    let mut s = harness::open(cx);
    every_block(&mut s);
    s.fixture.borrow_mut().add_side("ch_30003", "post_70001", 3, "loupe", |i| format!("Reply {}", i + 1));
    s.press("opt+cmd+up g>g enter i");
    assert_eq!(side_keys(&mut s).map(|k| (k.1, k.3)), Some((true, 4)), "its side thread opens beside the thread, typing");
    let lines: Vec<String> = (0..40).map(|i| format!("drwxr-xr-x  {i:>2} james  staff   {:>5} Oct  5 16:{:02} folder-{i}", 640 + i * 32, i % 60)).collect();
    let paste = format!("```\n{}\n````", lines.join("\n"));
    s.cx.write_to_clipboard(ClipboardItem::new_string(paste.clone()));
    s.press("cmd+v");
    let typed = s.read(|r| {
        let k = r.panels.focused_key().unwrap();
        r.panels.inside.get(&k).map(|x| x.reply.clone()).unwrap()
    });
    assert_eq!(s.cx.read_entity(&typed, |b, cx| b.text(cx)), paste, "the paste goes in whole");
    s.press("enter");
    let side = s.read(|r| r.board.borrow().side_posts("ch_30003", "post_70001"));
    assert_eq!(side.last().map(next_board::post_text), Some(paste.clone()), "and is posted in the side thread");
    // the side half's posts drawn, and yours in sight at its end
    let drawn = |s: &mut harness::Smoke| {
        s.draw();
        let nodes = s.nodes();
        let list = nodes.iter().find(|(_, n)| n.label().is_some_and(|l| l.starts_with("Thread in "))).map(|(_, n)| (n.bounds(), n.children().to_vec()));
        let (bounds, kids) = list.expect("the side thread's posts in the tree");
        let bounds = bounds.expect("drawn");
        let shown: Vec<(u64, Option<next_ui::accesskit::Rect>)> = kids.iter().filter_map(|k| nodes.iter().find(|(id, _)| *id == k.0)).map(|(id, n)| (*id, n.bounds())).collect();
        (bounds, shown)
    };
    for _ in 0..3 {
        let (bounds, shown) = drawn(&mut s);
        assert!(shown.iter().any(|(_, b)| b.is_some_and(|b| b.y1 > bounds.y0 && b.y0 < bounds.y1)), "never an empty half as it's sent");
    }
    let (bounds, shown) = drawn(&mut s);
    let mine = shown.iter().filter_map(|(_, b)| *b).max_by(|a, b| a.y0.total_cmp(&b.y0)).expect("your post");
    assert!(mine.y0 < bounds.y1 && mine.y1 > bounds.y0, "your new post in sight ({mine:?} in {bounds:?})");
    let folds = |s: &mut harness::Smoke| s.nodes().into_iter().filter(|(_, n)| n.author_id() == Some("fold-post")).map(|(id, n)| (id, n.label().map(str::to_string))).collect::<Vec<_>>();
    let fold = folds(&mut s);
    assert!(fold.iter().any(|(_, l)| l.as_deref() == Some("Show more")), "folded as a long post is: {fold:?}");
    let more = fold.iter().find(|(_, l)| l.as_deref() == Some("Show more")).map(|(id, _)| *id).unwrap();
    let press = |s: &mut harness::Smoke, id: u64| {
        let click = next_ui::accesskit::ActionRequest { action: next_ui::accesskit::Action::Click, target_tree: next_ui::accesskit::TreeId::ROOT, target_node: next_ui::accesskit::NodeId(id), data: None };
        s.cx.update(|window, cx| next_ui::a11y::perform(cx, window, click));
        s.draw();
    };
    press(&mut s, more);
    let less = folds(&mut s).into_iter().find(|(_, l)| l.as_deref() == Some("Show less")).map(|(id, _)| id).expect("Show less once it's open");
    press(&mut s, less);
    let (bounds, shown) = drawn(&mut s);
    assert!(shown.iter().any(|(_, b)| b.is_some_and(|b| b.y1 > bounds.y0 && b.y0 < bounds.y1)), "Show less: never an empty half");
    let mine = shown.iter().filter_map(|(_, b)| *b).max_by(|a, b| a.y0.total_cmp(&b.y0)).expect("your post");
    assert!(mine.y0 < bounds.y1 && mine.y1 > bounds.y0, "and your post still in sight ({mine:?} in {bounds:?})");
}

// ---- extension panes: a pane panel (next-panes) on the fixture's Release 18, its controls found by their
// identifiers (AXIdentifier: Swift's pane-button-<block>-<button>, pane-submit-<block>, pane-credential-<block>), as
// keys-smoke-ax.sh finds them with agent-desktop's `find --native-id`

/// the node with this identifier
fn node_named(s: &mut harness::Smoke, ident: &str) -> Option<next_ui::accesskit::NodeId> {
    s.nodes().into_iter().find(|(_, n)| n.author_id() == Some(ident)).map(|(id, _)| next_ui::accesskit::NodeId(id))
}

/// the focused node's identifier
fn focused_ident(s: &mut harness::Smoke) -> String {
    let f = s.focused();
    s.nodes().into_iter().find(|(id, _)| *id == f.0).and_then(|(_, n)| n.author_id().map(str::to_string)).unwrap_or_default()
}

/// A click, as agent-desktop's (AXPress), on the node with this identifier.
fn click_named(s: &mut harness::Smoke, ident: &str) {
    let node = node_named(s, ident).unwrap_or_else(|| panic!("no node {ident}"));
    let click = next_ui::accesskit::ActionRequest {
        action: next_ui::accesskit::Action::Click,
        target_tree: next_ui::accesskit::TreeId::ROOT,
        target_node: node,
        data: None,
    };
    s.cx.update(|window, cx| next_ui::a11y::perform(cx, window, click));
    s.draw();
}

/// control (the Mac app's keys-smoke Control.swift:77; VEL-103): the fixture's screen pane (mac-m4's) in a panel, its
/// Control switch shown (off by default: forced on here), ⌃⌘R takes control of its Mac (the fixture grants at once);
/// a key goes to the Mac as its code and none to the window; Esc Esc gives it back, the first Esc still the Mac's; ⌃⌘R
/// takes it again and gives it back, its R never sent.
#[gpui::test]
fn g_control_screen_pane(cx: &mut TestAppContext) {
    use next_board::RemoteEvent;
    next_panes::control::force(Some(true));
    let mut s = harness::open(cx);
    s.fixture.borrow_mut().screen.shown = true;
    in_the_posts(&mut s, 1);
    s.press("ctrl+w>v");
    s.press("s c r e e n enter");
    s.draw();
    let switch = |s: &mut harness::Smoke| {
        s.nodes().into_iter().find(|(_, n)| n.author_id() == Some("pane-control")).map(|(_, n)| (n.label().map(str::to_string), n.value().map(str::to_string)))
    };
    assert_eq!(switch(&mut s), Some((Some("Control".into()), Some("off".into()))), "the screen pane's switch, off");
    let on = |s: &mut harness::Smoke| s.fixture.borrow().screen.control("pane_8").on(next_board::unix_now());
    let sent = |s: &mut harness::Smoke| s.fixture.borrow().screen.sent.iter().map(|(_, e)| e.clone()).collect::<Vec<_>>();

    s.press("ctrl+cmd+r");
    s.draw();
    assert!(on(&mut s), "⌃⌘R: control of mac-m4");
    assert_eq!(switch(&mut s).and_then(|(_, v)| v).as_deref(), Some("on"));
    let post = s.read(|r| r.post_ix);
    s.press("j");
    assert!(sent(&mut s).iter().any(|e| matches!(e, RemoteEvent::Key { code: 0x26, down: true, .. })), "j goes to the Mac as its code");
    assert_eq!(s.read(|r| r.post_ix), post, "and not to the thread's posts");

    s.press("escape escape");
    s.draw();
    assert!(!on(&mut s), "Esc Esc gives it back");
    assert!(sent(&mut s).iter().any(|e| matches!(e, RemoteEvent::Key { code: 0x35, down: true, .. })), "the first Esc went to the Mac");
    let count = sent(&mut s).len();
    s.press("j");
    assert_eq!(sent(&mut s).len(), count, "given back: nothing more goes");

    s.press("ctrl+cmd+r");
    assert!(on(&mut s), "⌃⌘R again: control");
    let count = sent(&mut s).len();
    s.press("ctrl+cmd+r");
    assert!(!on(&mut s), "⌃⌘R while it's on gives it back");
    assert!(!sent(&mut s)[count..].iter().any(|e| matches!(e, RemoteEvent::Key { code: 0x0F, down: true, .. })), "⌃⌘R's R isn't sent");
    next_panes::control::force(None);
}

/// ⌃W v, "release" ↩ in its picker: Release 18, in a panel of its own.
fn to_release_18(s: &mut harness::Smoke) {
    in_the_posts(s, 1);
    s.press("ctrl+w>v");
    s.press("r e l e a s e enter");
    let tile = s.focused_panel();
    assert_eq!(panel_kind(s, tile), "pane", "Release 18, in the new panel");
    assert!(node_named(s, "pane-button-go-ship").is_some(), "Release 18's controls are in the tree");
}

fn tab_to(s: &mut harness::Smoke, ident: &str) {
    for _ in 0..12 {
        if focused_ident(s) == ident {
            return;
        }
        s.press("tab");
    }
    panic!("Tab never reached {ident}");
}

/// panes: a click on an action's button (Ship) taps it: it waits, saying so under the block
#[gpui::test]
fn g_panes_tap_an_action(cx: &mut TestAppContext) {
    let mut s = harness::open(cx);
    to_release_18(&mut s);
    click_named(&mut s, "pane-button-go-ship");
    let said = s.nodes().into_iter().find(|(_, n)| n.author_id() == Some("pane-answer-go")).map(|(_, n)| n.label().unwrap_or_default().to_string());
    assert_eq!(said.as_deref(), Some("Working…"), "sent, and waiting for the extension");
    let ship = node_named(&mut s, "pane-button-go-ship").unwrap();
    assert!(s.nodes().into_iter().any(|(id, n)| id == ship.0 && n.is_disabled()), "Ship waits while it's out");
}

/// panes: Tab to a form's box, typing goes in it, ↩ sends the form
#[gpui::test]
fn g_panes_submit_a_form(cx: &mut TestAppContext) {
    let mut s = harness::open(cx);
    to_release_18(&mut s);
    tab_to(&mut s, "pane-field-form-note");
    s.type_text("ship");
    let note = node_named(&mut s, "pane-field-form-note").unwrap();
    let value = s.nodes().into_iter().find(|(id, _)| *id == note.0).and_then(|(_, n)| n.value().map(str::to_string));
    assert_eq!(value.as_deref(), Some("ship"), "typed in the note");
    s.press("enter");
    let said = s.nodes().into_iter().find(|(_, n)| n.author_id() == Some("pane-answer-form")).map(|(_, n)| n.label().unwrap_or_default().to_string());
    assert_eq!(said.as_deref(), Some("Sending…"), "↩ in the box sent the form");
}

/// panes: Tab goes round a pane's 11 controls (a checklist's add field and two tabs among them) and never stops on its
/// credential
#[gpui::test]
fn g_panes_tab_skips_the_credential(cx: &mut TestAppContext) {
    let mut s = harness::open(cx);
    to_release_18(&mut s);
    assert!(node_named(&mut s, "pane-credential-token").is_some(), "the credential is shown");
    let mut stops = vec![];
    for _ in 0..12 {
        s.press("tab");
        stops.push(focused_ident(&mut s));
    }
    assert!(stops.iter().all(|i| i.starts_with("pane-") && i != "pane-credential-token"), "{stops:?}");
    assert_eq!(stops[..11].iter().collect::<std::collections::HashSet<_>>().len(), 11, "{stops:?}");
    assert_eq!(stops[0], stops[11], "and round to the first again: {stops:?}");
}

/// tracefocus: a trace panel below a thread takes ↓ and j (its list moves, the thread's posts don't); ⌥⌘↑ gives the
/// keys back to the thread, whose posts take j again
#[gpui::test]
fn g_tracefocus_trace_panel_keeps_keys(cx: &mut TestAppContext) {
    let mut s = harness::open(cx);
    in_the_posts(&mut s, 1);
    s.press("k");
    let post = s.read(|r| r.post_ix);
    assert!(post.is_some(), "the thread's posts take k while its panel has the keys");
    s.press("ctrl+w>s");
    s.press("t r a enter");
    let below = s.focused_panel();
    assert_eq!(panel_kind(&mut s, below), "traces", "the traces, in a panel below");
    let traces = 160_100..161_000;
    let before = s.selected_id_in(traces.clone());
    s.press("down");
    let after_down = s.selected_id_in(traces.clone());
    s.press("j");
    let after_j = s.selected_id_in(traces.clone());
    assert!(after_down != before && after_j != after_down, "↓ and j move the traces: {before:?} → {after_down:?} → {after_j:?}");
    assert_eq!(s.read(|r| r.post_ix), post, "and not the thread's posts");
    s.press("opt+cmd+up");
    assert_ne!(s.focused_panel(), below, "⌥⌘↑: the thread's panel");
    s.press("j");
    assert_ne!(s.read(|r| r.post_ix), post, "j moves the thread's posts again");
    assert_eq!(s.selected_id_in(traces), after_j, "and not the traces");
}

/// panels: ⌃⌘← → resize two panels a step at a time and ⌃⌘= evens them out, as the tree reads back: the divider's share
/// (its value) and the panels' widths (their bounds)
#[gpui::test]
fn g_panels_resize_by_keys(cx: &mut TestAppContext) {
    let mut s = harness::open(cx);
    in_the_posts(&mut s, 1);
    s.press("ctrl+w>v");
    s.press("1");
    let ps = s.panels();
    assert_eq!(ps.iter().map(|t| panel_kind(&mut s, *t)).collect::<Vec<_>>(), ["thread", "thread"], "two thread panels side by side");
    assert_eq!(s.focused_panel(), ps[1], "the new one with the keys");
    let tree = |s: &mut harness::Smoke| {
        let nodes = s.nodes();
        let share = nodes.iter().find(|(id, _)| *id == panels::A_DIVIDER0).and_then(|(_, n)| n.value().map(str::to_string)).expect("the divider's node");
        let width = |t: u64| nodes.iter().find(|(id, _)| *id == panels::panel_node(t, panels::P_PANEL)).and_then(|(_, n)| n.bounds()).expect("a panel's bounds").width();
        let (a, b) = (width(ps[0]), width(ps[1]));
        (share, (100. * a / (a + b)).round() as i32)
    };
    let near = |got: (String, i32), share: &str, pct: i32| got.0 == share && (got.1 - pct).abs() <= 2;
    let t = tree(&mut s);
    assert!(near(t.clone(), "50 : 50", 50), "half each: {t:?}");
    s.press("ctrl+cmd+left");
    let t = tree(&mut s);
    assert!(near(t.clone(), "45 : 55", 45), "⌃⌘←: the focused panel's edge a step left: {t:?}");
    s.press("ctrl+cmd+right");
    s.press("ctrl+cmd+right");
    let t = tree(&mut s);
    assert!(near(t.clone(), "55 : 45", 55), "⌃⌘→ twice: two steps right: {t:?}");
    s.press("ctrl+cmd+=");
    let t = tree(&mut s);
    assert!(near(t.clone(), "50 : 50", 50), "⌃⌘=: even again: {t:?}");
}

/// search (SearchTasks.swift:53) in the ⌘K bar (VEL-75 b), on the fixture: ⌘F puts the keys in the bar; a task's ref
/// typed whole is Go to's first row at once, and the search's first result once typing pauses; ↓ gives the column the
/// keys on Go to's first row, ↓ goes on through Go to into the results and ↑ back, and ↑ from the top gives them back to
/// the bar; ↩ there goes to Go to's first row (its card on its board) and empties the bar; ⌘F again, Esc empties the bar
/// and the place's list is back, and Esc once more gives the keys back where they were (⌘K's half: g_search_jump_to)
#[gpui::test]
fn g_search_tasks_and_jump(cx: &mut TestAppContext) {
    use pointman_next::root::jump::Target;
    use pointman_next::root::search::{A_SEARCH_FIELD, Hit, PAUSE};
    let mut s = harness::open(cx);
    s.press("cmd+f");
    assert_eq!(s.focused().0, A_SEARCH_FIELD, "⌘F: the bar has the keys");
    s.type_text("VEL-44");
    let go = s.read(|r| r.search.go.iter().map(|i| i.target.clone()).collect::<Vec<_>>());
    assert_eq!(go.first(), Some(&Target::Task("VEL-44".into())), "Go to's first row at once, before the pause: {go:?}");
    s.cx.executor().advance_clock(PAUSE * 2);
    s.draw();
    let first = s.read(|r| r.search.rows().first().cloned());
    assert!(matches!(&first, Some(Hit::Task { task_ref, .. }) if task_ref == "VEL-44"), "a ref typed whole: its task first: {first:?}");
    s.press("down");
    assert_eq!(s.area(), Area::List, "↓: the column has the keys");
    assert_eq!(s.read(|r| (r.search.go_at, r.search.picked)), (Some(0), None), "on Go to's first row");
    for _ in 1..go.len() {
        s.press("down");
    }
    assert_eq!(s.read(|r| (r.search.go_at, r.search.picked)), (Some(go.len() - 1), None), "Go to's last row");
    s.press("j");
    assert_eq!(s.read(|r| (r.search.go_at, r.search.picked)), (None, Some(0)), "↓ from Go to's last: the top result");
    s.press("up");
    assert_eq!(s.read(|r| (r.search.go_at, r.search.picked)), (Some(go.len() - 1), None), "↑: back up into Go to");
    for _ in 1..go.len() {
        s.press("k");
    }
    assert_eq!(s.read(|r| r.search.go_at), Some(0));
    s.press("up");
    assert_eq!(s.focused().0, A_SEARCH_FIELD, "↑ from the top: back to the bar");
    // as Swift's Go to (JumpSheet.swift:296, `nav.open(task.route)`): the task's card over the thread, in a panel
    // beside it with the keys, never its project's board
    let before = s.place();
    s.press("enter");
    s.draw();
    assert_eq!(s.place(), before, "↩: Go to's first row, and the place stays where it was");
    assert_eq!(card_focused(&mut s).as_deref(), Some("VEL-44"), "its card in a panel beside the thread, with the keys");
    assert!(s.update(|r, cx| !r.searching() && r.search.field.read(cx).value().is_empty()), "and the bar is empty again");
    s.with_window(|r, window, cx| r.run("focus.sidebar", window, cx));
    s.draw();
    let before = s.area();
    s.press("cmd+f");
    s.type_text("release");
    s.press("escape");
    assert!(s.read(|r| !r.searching()), "Esc empties the bar");
    assert_eq!(s.focused().0, A_SEARCH_FIELD, "and it keeps the keys");
    s.press("escape");
    assert_eq!(s.area(), before, "Esc again: the keys back where they were");
}

/// search's ⌘K half: ⌘K puts the keys in the bar, with no sheet over the window; a task's ref typed whole and ↩ open its
/// card in a panel beside the thread (JumpSheet.swift:296, `nav.open(task.route)`), the place as it was; a channel's
/// name and ↩ open it, the bar empty and its list back; a thread's title and ↩
/// open it with the keys in its reply box; from the reply box, ⌘K then Esc gives the keys back to it
#[gpui::test]
fn g_search_jump_to(cx: &mut TestAppContext) {
    use pointman_next::root::search::A_SEARCH_FIELD;
    let mut s = harness::open(cx);
    let dialog = |s: &mut harness::Smoke| s.nodes().iter().any(|(_, n)| n.role() == Role::Dialog);
    s.press("cmd+k");
    assert_eq!(s.focused().0, A_SEARCH_FIELD, "⌘K: the bar has the keys");
    assert!(!dialog(&mut s), "no sheet over the window");
    s.type_text("vel-44");
    let first = s.selected_in(pointman_next::root::search::A_SEARCH_GO + 1..pointman_next::root::search::A_SEARCH_KEYS);
    assert!(first.as_deref().is_some_and(|t| t.starts_with("VEL-44 · ")), "a ref typed whole: Go to's first row, picked: {first:?}");
    let before = s.place();
    s.press("enter");
    s.draw();
    assert_eq!(s.place(), before, "↩: the place stays where it was");
    assert_eq!(card_focused(&mut s).as_deref(), Some("VEL-44"), "↩ opens the task's card in a panel beside the thread, with the keys");
    s.press("cmd+k");
    s.type_text("spike");
    s.press("enter");
    assert!(matches!(s.place(), Place::Channel(c) if c == "ch_30002"), "a channel's name and ↩: the channel, {:?}", s.place());
    assert!(s.read(|r| !r.searching()), "the bar empty, the channel's list back");
    // a thread by its title: there, with the keys in its reply box (you jumped there to reply)
    s.press("cmd+k");
    s.type_text("planning");
    s.press("enter");
    assert_eq!(s.thread().as_deref(), Some("ch_28818"));
    assert!(s.typing(), "the reply box has the keys");
    // the reply box typing: ⌘K, then Esc gives the keys back to it
    s.press("cmd+k");
    assert!(s.focused().0 == A_SEARCH_FIELD && !s.typing());
    s.press("escape");
    assert!(s.typing(), "Esc on the empty bar: the reply box has the keys again");
}

/// Where the ⌘K bar is, and what it finds there (VEL-75 b): with one panel it's in the band over the thread, right of
/// the list column; with two panels up in the header (no band) it's at the top of the list column. While it has words
/// the column has Go to, the chips and the results, and the key line at its foot, all in the tree; a press on a Go to
/// row goes there and empties the bar; from a screen of its own (Files) the column comes back beside the screen with
/// what it found. The chips wrap in a narrow window: none past the column's edge.
#[gpui::test]
fn g_search_bar_where_and_what(cx: &mut TestAppContext) {
    use next_ui::accesskit::{Action, ActionRequest, NodeId, TreeId};
    use pointman_next::root::search::{A_SEARCH_CHIP, A_SEARCH_FIELD, A_SEARCH_GO, A_SEARCH_KEYS, A_SEARCH_MENU, PAUSE};
    use pointman_next::root::{A_THREADS, A_POSTS};
    let mut s = harness::open(cx);
    // where things are drawn (the window's rects: the thread's column has no node of its own in the tree)
    let at = |s: &mut harness::Smoke, id: u64| s.read(|r| r.rects.borrow().get(&id).copied());
    let toolbar = gpui::px(next_theme::tokens::Shell::TOOLBAR);
    // one panel: in the band, over the thread, clear of the list column
    let (bar, list) = (at(&mut s, A_SEARCH_FIELD).expect("the bar"), at(&mut s, A_THREADS).expect("the list column"));
    assert!(bar.bottom() <= list.top() + toolbar && bar.left() >= list.right(), "one panel: the bar in the band over the thread: {bar:?}, list {list:?}");
    let posts = at(&mut s, A_POSTS).expect("the thread's column");
    let off = f32::from(bar.center().x - posts.center().x).abs();
    assert!(off < 2., "centred over the thread: {bar:?}, thread {posts:?}");
    // two panels up in the header: at the top of the list column
    s.press("ctrl+w>v");
    assert_eq!(s.panels().len(), 2);
    let (bar, list) = (at(&mut s, A_SEARCH_FIELD).expect("the bar"), at(&mut s, A_THREADS).expect("the list column"));
    assert!(bar.left() >= list.left() && bar.right() <= list.right() && bar.top() >= list.top(), "two panels: the bar in the list column: {bar:?}, list {list:?}");
    // what it finds, in the tree: Go to, the chips, the results, the key line
    s.press("cmd+k");
    s.type_text("release");
    s.cx.executor().advance_clock(PAUSE * 2);
    s.draw();
    let ids: Vec<u64> = s.nodes().into_iter().map(|(i, _)| i).collect();
    assert!(ids.contains(&A_SEARCH_GO) && ids.contains(&(A_SEARCH_GO + 1)), "Go to and its first row");
    assert!(ids.contains(&A_SEARCH_CHIP), "the chips");
    assert!(ids.contains(&A_SEARCH_KEYS), "the key line");
    let bar = at(&mut s, A_SEARCH_FIELD).expect("the bar");
    let go = at(&mut s, A_SEARCH_GO).expect("Go to");
    assert!(go.top() >= bar.bottom(), "Go to under the bar: {go:?}, bar {bar:?}");
    // a narrow window: every chip inside the column, onto more lines
    s.cx.simulate_resize(gpui::size(gpui::px(820.), gpui::px(700.)));
    s.draw();
    let list = at(&mut s, A_THREADS).expect("the list column");
    let chips: Vec<_> = (A_SEARCH_CHIP..A_SEARCH_MENU).filter_map(|id| at(&mut s, id)).collect();
    assert!(chips.len() >= 5, "From, In, Files, Decisions, Date: {chips:?}");
    for c in &chips {
        assert!(c.right() <= list.right() + gpui::px(0.5), "a chip inside the column, not cut off: {c:?}, column {list:?}");
    }
    assert!(chips.iter().any(|c| c.top() >= chips[0].bottom() - gpui::px(0.5)), "they wrap onto a second line: {chips:?}");
    // VoiceOver's press on Go to's first row: there, the bar empty
    let target = s.read(|r| r.search.go.first().map(|i| i.target.clone())).expect("a Go to row");
    let req = ActionRequest { action: Action::Click, target_tree: TreeId::ROOT, target_node: NodeId(A_SEARCH_GO + 1), data: None };
    s.cx.update(|window, cx| next_ui::a11y::perform(cx, window, req));
    s.draw();
    assert!(s.read(|r| !r.searching()), "a press on a Go to row empties the bar ({target:?})");
    // from Files: the column comes back beside it with what the bar found, and goes again once the bar is empty
    s.press("ctrl+w>q");
    s.sidebar_to("Files");
    s.press("l");
    assert_eq!(s.place(), Place::Files);
    assert!(!s.nodes().iter().any(|(i, _)| *i == A_THREADS), "Files fills the window: no list column");
    s.press("cmd+k");
    s.type_text("release");
    s.cx.executor().advance_clock(PAUSE * 2);
    s.draw();
    assert!(s.nodes().iter().any(|(i, _)| *i == A_THREADS), "the list column beside Files, with what the bar found");
    s.press("down");
    assert_eq!(s.area(), Area::List, "↓: its rows have the keys beside Files");
    // Esc back to the bar, Esc empties it, Esc again closes it: Files alone again
    s.press("escape escape escape");
    assert!(s.read(|r| !r.search_shown()) && !s.nodes().iter().any(|(i, _)| *i == A_THREADS), "the bar closed: Files alone again");
}

/// The ⌘K bar with nothing typed (VEL-75 b, as Jump To's sheet listed before you typed): while it has the keys, no
/// column draws the keys edge (Esc gives the sidebar its edge back). ⌘K puts the keys in it (its
/// focus ring needs a key window, which a test's isn't: the stills show it), and the list column has Go to alone: the Inbox first (↩ goes there), then channels with something
/// new; ⌘K ↓ ↓ ↩ goes to the first channel with something new and closes it. ⌘K then Esc closes it and the place's
/// list is back. A click into the bar from the reply box, then Esc, gives the keys back to the reply box, as ⌘K does.
#[gpui::test]
fn g_search_empty_bar_goes_to(cx: &mut TestAppContext) {
    use pointman_next::root::jump::Target;
    use pointman_next::root::search::{A_SEARCH_FIELD, A_SEARCH_GO, A_SEARCH_KEYS, PAUSE};
    let mut s = harness::open(cx);
    // the keys show in one place at a time: the sidebar's edge at launch; none while the bar has them; back on Esc
    assert_eq!(s.read(|r| r.keys_edge()), Some(Area::Sidebar), "at launch: the sidebar's keys edge");
    s.press("cmd+k");
    assert_eq!(s.read(|r| r.keys_edge()), None, "⌘K: no column's keys edge while the bar has the keys");
    s.press("escape");
    assert_eq!(s.read(|r| r.keys_edge()), Some(Area::Sidebar), "Esc: the keys back in the sidebar, edge and all");
    s.press("cmd+k");
    assert_eq!(s.focused().0, A_SEARCH_FIELD, "⌘K: the empty bar has the keys");
    assert!(s.read(|r| r.search_shown() && !r.searching()), "Go to alone, nothing typed");
    let go = s.read(|r| r.search.go.iter().map(|i| i.target.clone()).collect::<Vec<_>>());
    assert_eq!(go.first(), Some(&Target::Inbox), "the Inbox first: {go:?}");
    let fresh = s.read(|r| {
        let b = r.board.borrow();
        b.channels().iter().filter(|c| c.unread > 0).map(|c| c.id.clone()).collect::<Vec<_>>()
    });
    assert!(!fresh.is_empty(), "the fixture has channels with something new");
    assert_eq!(go.get(1), Some(&Target::Channel(fresh[0].clone())), "then the channels with something new: {go:?}");
    let first = s.selected_in(A_SEARCH_GO + 1..A_SEARCH_KEYS);
    assert!(first.as_deref().is_some_and(|l| l.starts_with("Inbox")), "the Inbox's row picked in the tree (↩ goes there): {first:?}");
    assert!(s.nodes().iter().any(|(i, _)| *i == A_SEARCH_KEYS), "the key line under it");
    // ↓ onto the Inbox, ↓ onto the first channel with something new, ↩ there: the bar closes
    s.press("down down enter");
    assert!(matches!(s.place(), Place::Channel(c) if c == fresh[0]), "⌘K ↓ ↓ ↩: the first channel with something new, {:?}", s.place());
    assert!(s.read(|r| !r.search_shown()), "and the bar is closed, the channel's list back");
    // ⌘K, Esc: closed again, the keys back where they were
    let area = s.area();
    s.press("cmd+k");
    assert!(s.read(|r| r.search_shown()));
    s.press("escape");
    assert!(s.read(|r| !r.search_shown()), "Esc on the empty bar closes it");
    assert_eq!(s.area(), area, "and the keys are back where they were");
    // a click into the bar from the reply box, then Esc: the reply box again
    s.with_window(|r, window, cx| r.run("list.first", window, cx));
    s.with_window(|r, window, cx| r.run("list.reply", window, cx));
    s.draw();
    assert!(s.typing(), "the reply box has the keys");
    let bar = s.read(|r| r.rects.borrow().get(&A_SEARCH_FIELD).copied()).expect("the bar is drawn");
    s.cx.simulate_click(bar.center(), gpui::Modifiers::none());
    s.draw();
    assert_eq!(s.focused().0, A_SEARCH_FIELD, "a click: the bar has the keys");
    assert!(s.read(|r| r.search_shown()), "and Go to is up");
    s.press("escape");
    assert!(s.typing(), "Esc on the empty bar: the reply box has the keys again");
    // the pick keeps the accent while the bar has the keys in the key window, as Spotlight's and Open Quickly's do:
    // ⌘K and words, ↓ onto a result, Esc back to the bar; the highlight only once the window isn't key
    s.cx.update(|window, _| window.activate_window());
    s.draw();
    s.press("cmd+k");
    s.type_text("release");
    s.cx.executor().advance_clock(PAUSE * 2);
    s.draw();
    assert!(s.read(|r| r.search_pick_lit()), "⌘K and words in the key window: Go to's next row in the accent");
    s.press("down");
    assert_eq!(s.area(), Area::List, "↓: the column has the keys");
    let rows = s.read(|r| r.search.go.len() + r.search.rows().len());
    for _ in 0..rows {
        if s.read(|r| r.search.picked.is_some()) {
            break;
        }
        s.press("down");
    }
    let picked = s.read(|r| r.search.picked);
    assert!(picked.is_some(), "↓ onto a result: {rows} rows");
    assert!(s.read(|r| r.search_pick_lit()), "⌘K ↓: the picked result in the accent");
    s.press("escape");
    assert_eq!(s.focused().0, A_SEARCH_FIELD, "Esc in the column: the bar has the keys back");
    assert_eq!(s.read(|r| r.search.picked), picked, "and the result stays picked, where ↩ in the column goes");
    assert!(s.read(|r| r.search_pick_lit()), "in the accent, not the highlight, while the bar has the keys");
    assert_eq!(s.read(|r| r.keys_edge()), None, "with no column's keys edge");
    s.cx.deactivate_window();
    s.draw();
    assert!(s.read(|r| !r.search_pick_lit()), "the window not key: the pick in the highlight");
}

/// The thread panel's keys mark (its edge in the chrome) goes while the ⌘K bar has the keys and comes back with them on
/// Esc, as the columns' keys edge does: one panel, then two (the bar at the list column's top). The keys start in the
/// posts.
#[gpui::test]
fn g_search_bar_takes_the_panels_mark(cx: &mut TestAppContext) {
    use pointman_next::root::search::A_SEARCH_FIELD;
    let mut s = harness::open(cx);
    in_the_posts(&mut s, 1);
    let lone = s.focused_panel();
    assert_eq!(s.read(|r| r.marked_panel()), Some(lone), "the posts have the keys: their panel's mark");
    s.press("cmd+k");
    assert_eq!(s.focused().0, A_SEARCH_FIELD, "⌘K: the bar has the keys");
    assert_eq!(s.read(|r| r.marked_panel()), None, "and no panel's mark while it has them");
    assert_eq!(s.read(|r| r.keys_edge()), None, "nor a column's keys edge");
    s.press("escape");
    assert!(!s.typing() && s.area() == Area::Thread, "Esc on the empty bar: the posts have the keys again");
    assert_eq!(s.read(|r| r.marked_panel()), Some(lone), "and their panel's mark is back");
    // two panels: ⌃W v, ⌃W h back to the thread's
    s.press("ctrl+w>v");
    s.press("ctrl+w>h");
    let two = s.panels();
    assert_eq!(two.len(), 2, "⌃W v: two panels");
    assert_eq!((s.focused_panel(), s.area()), (two[0], Area::Thread), "⌃W h: the thread's panel has the keys");
    assert_eq!(s.read(|r| r.marked_panel()), Some(two[0]), "its mark");
    s.press("cmd+k");
    assert_eq!(s.focused().0, A_SEARCH_FIELD, "⌘K: the bar at the list column's top has the keys");
    assert_eq!(s.read(|r| r.marked_panel()), None, "and neither panel is marked");
    s.press("escape");
    assert_eq!(s.area(), Area::Thread, "Esc: the thread's panel has the keys again");
    assert_eq!(s.read(|r| r.marked_panel()), Some(two[0]), "marked again");
}

/// The ⌘K bar never shrinks below its floor, its icon, a few words and ⌘K at the text size (VEL-75 b, 200% stills of
/// de8c02e8: a 12 pt strip over ⋯). A band that can't give it that and the room at its ends sends it to the top of the
/// list column, where several panels put it, and ⋯ is never under it: an 820 pt window at 100% (a 272 pt band), and
/// the Air's 1470 at 200% (~187 pt), where ⌘K and words keep it there with the keys. Wide again at 100%, it's back in
/// the band over the thread. Beside a screen (Workflows) with no list column it keeps clear of the screen's title,
/// centred on the band, at 1920 pt at 100% and the Air's 1470 at 200% (where "Workflows" ends past the 72 pt room);
/// an 820 pt window at 200% folds it to its button at the band's right end, and ⌘K, or VoiceOver's press on it, gives
/// it the keys at the top of the list column, Esc folds it again. Each resize draws twice: where the bar goes is
/// chosen on the band's last width.
#[gpui::test]
fn g_search_bar_leaves_a_narrow_band(cx: &mut TestAppContext) {
    use next_theme::tokens::Shell;
    use pointman_next::root::search::{A_SEARCH_FIELD, PAUSE};
    use pointman_next::root::{A_POSTS, A_THREAD_MORE, A_THREADS};
    let mut s = harness::open(cx);
    let at = |s: &mut harness::Smoke, id: u64| s.read(|r| r.rects.borrow().get(&id).copied());
    let resize = |s: &mut harness::Smoke, w: f32, h: f32| {
        s.cx.simulate_resize(gpui::size(gpui::px(w), gpui::px(h)));
        s.draw();
        s.draw();
    };
    // the bar's floor in window px at the zoom
    let floor = |s: &mut harness::Smoke| gpui::px(s.cx.update(|window, _| f32::from(window.rem_size())) * Shell::SEARCH_BAR_MIN / 16.);
    let in_band = |s: &mut harness::Smoke, why: &str| {
        let (bar, list, more) = (at(s, A_SEARCH_FIELD).expect("the bar"), at(s, A_THREADS).expect("the list column"), at(s, A_THREAD_MORE).expect("⋯"));
        assert!(bar.left() >= list.right() && bar.right() <= more.left(), "{why}: the bar in the band, clear of ⋯: {bar:?}, list {list:?}, ⋯ {more:?}");
        let posts = at(s, A_POSTS).expect("the thread's column");
        assert!(f32::from(bar.center().x - posts.center().x).abs() < 2., "{why}: centred over the thread: {bar:?}, thread {posts:?}");
    };
    let in_column = |s: &mut harness::Smoke, why: &str| {
        let (bar, list, more) = (at(s, A_SEARCH_FIELD).expect("the bar"), at(s, A_THREADS).expect("the list column"), at(s, A_THREAD_MORE).expect("⋯"));
        assert!(bar.left() >= list.left() && bar.right() <= list.right() && bar.top() >= list.top(), "{why}: the bar at the list column's top: {bar:?}, list {list:?}");
        assert!(!bar.intersects(&more), "{why}: ⋯ not under it: {bar:?}, ⋯ {more:?}");
        let floor = floor(s);
        assert!(bar.size.width >= floor, "{why}: at least its floor wide ({floor:?}): {bar:?}");
    };
    in_band(&mut s, "wide, at 100%");
    resize(&mut s, 820., 900.);
    in_column(&mut s, "an 820 pt window at 100%");
    // 200% in the Air's window: the band is ~187 pt
    s.settings("zoom = 2.0\n");
    resize(&mut s, 1470., 900.);
    assert_eq!(s.read(|r| r.zoom), 2.0);
    in_column(&mut s, "the Air's 1470 pt at 200%");
    s.press("cmd+k");
    s.type_text("release");
    s.cx.executor().advance_clock(PAUSE * 2);
    s.draw();
    assert_eq!(s.focused().0, A_SEARCH_FIELD, "⌘K and words at 200%: the bar has the keys");
    assert!(s.read(|r| r.searching()), "and what's typed is in it");
    in_column(&mut s, "searching at 200%");
    // empty and closed, back at 100% in a wide window: in the band again
    s.press("escape escape");
    s.settings("zoom = 1.0\n");
    resize(&mut s, 1920., 1080.);
    in_band(&mut s, "wide again, at 100%");

    // a screen in the middle (Telemetry) with nobody searching: no list column. The bar is centred on the band, clear
    // of the screen's title; a band that can't give it its floor clear of the title folds it to its button at its right
    // end, until ⌘K or a press on it (VoiceOver's too) gives it the keys at the top of the list column that comes then
    use next_ui::accesskit::{Action, ActionRequest, NodeId, TreeId};
    use pointman_next::root::{A_BAND, A_BAND_TITLE};
    let role = |s: &mut harness::Smoke| s.nodes().into_iter().find(|(i, _)| *i == A_SEARCH_FIELD).map(|(_, n)| n.role()).expect("the bar's node");
    let clear_of_title = |s: &mut harness::Smoke, why: &str| {
        let (bar, band, title) = (at(s, A_SEARCH_FIELD).expect("the bar"), at(s, A_BAND).expect("the band"), at(s, A_BAND_TITLE).expect("the title"));
        assert_eq!(role(s), Role::SearchInput, "{why}: the bar, not its button");
        assert!(bar.left() > title.right() && bar.right() <= band.right(), "{why}: in the band, clear of the title: {bar:?}, title {title:?}, band {band:?}");
        assert!(f32::from(bar.center().x - band.center().x).abs() < 2., "{why}: centred on the band: {bar:?}, band {band:?}");
        let floor = floor(s);
        assert!(bar.size.width >= floor, "{why}: at least its floor wide ({floor:?}): {bar:?}");
    };
    let folded = |s: &mut harness::Smoke, why: &str| {
        let (button, band, title) = (at(s, A_SEARCH_FIELD).expect("the button"), at(s, A_BAND).expect("the band"), at(s, A_BAND_TITLE).expect("the title"));
        assert_eq!(role(s), Role::Button, "{why}: folded to its button");
        assert_ne!(s.focused().0, A_SEARCH_FIELD, "{why}: without the keys");
        assert!(button.left() > title.right() && button.right() <= band.right(), "{why}: clear of the title: {button:?}, title {title:?}");
        assert!(band.right() - button.right() < button.size.width, "{why}: at the band's right end: {button:?}, band {band:?}");
        assert!(button.size.width < floor(s), "{why}: a button, not a bar: {button:?}");
    };
    let in_list = |s: &mut harness::Smoke, why: &str| {
        let (bar, list) = (at(s, A_SEARCH_FIELD).expect("the bar"), at(s, A_THREADS).expect("the list column"));
        assert_eq!(s.focused().0, A_SEARCH_FIELD, "{why}: the bar has the keys");
        assert_eq!(role(s), Role::SearchInput, "{why}: the bar again");
        assert!(bar.left() >= list.left() && bar.right() <= list.right() && bar.top() >= list.top(), "{why}: at the list column's top: {bar:?}, list {list:?}");
        let floor = floor(s);
        assert!(bar.size.width >= floor, "{why}: at least its floor wide ({floor:?}): {bar:?}");
    };
    s.sidebar_to("Telemetry");
    s.draw();
    assert_eq!(s.place(), Place::Telemetry);
    resize(&mut s, 1920., 1080.);
    clear_of_title(&mut s, "Telemetry, 1920 pt at 100%");
    // 200% in the Air's window: "Telemetry" ends past the 72 pt room, so the room grows on both sides
    s.settings("zoom = 2.0\n");
    resize(&mut s, 1470., 900.);
    clear_of_title(&mut s, "Telemetry in the Air's 1470 pt at 200%");
    // an 820 pt window at 200%: a 364 px band, folded
    resize(&mut s, 820., 900.);
    folded(&mut s, "Telemetry, 820 pt at 200%");
    s.press("cmd+k");
    s.draw();
    s.draw();
    in_list(&mut s, "⌘K on the folded bar");
    s.type_text("release");
    s.cx.executor().advance_clock(PAUSE * 2);
    s.draw();
    assert!(s.read(|r| r.searching()), "what's typed is in it");
    in_list(&mut s, "searching beside Telemetry at 200%");
    s.press("escape escape");
    s.draw();
    s.draw();
    assert_eq!(s.place(), Place::Telemetry, "Esc: still on Telemetry");
    folded(&mut s, "Esc twice: folded again");
    // VoiceOver presses the button
    let press = ActionRequest { action: Action::Click, target_tree: TreeId::ROOT, target_node: NodeId(A_SEARCH_FIELD), data: None };
    s.cx.update(|window, cx| next_ui::a11y::perform(cx, window, press));
    s.draw();
    s.draw();
    in_list(&mut s, "a press on the folded bar");
    s.press("escape");
    s.draw();
    s.draw();
    folded(&mut s, "Esc: folded again");
}

/// VEL-193: a channel has no list column, so with several panels up in the header and no band over them the ⌘K bar had
/// nowhere to be. It folds to its button in the sidebar's toolbar then: on screen, clear of the traffic lights and of
/// New, the panels still up in the header. ⌘K, a click or VoiceOver's press gives the bar the keys at the top of the list
/// column that comes then; Esc folds it again and the panel's keys are back. One panel: the bar's in the band. In full
/// screen, or with the sidebar hidden, the band's over the panels, with the bar in it.
#[gpui::test]
fn g_search_bar_on_a_channel_with_panels(cx: &mut TestAppContext) {
    use next_theme::tokens::Shell;
    use next_ui::accesskit::{Action, ActionRequest, NodeId, TreeId};
    use pointman_next::root::search::A_SEARCH_FIELD;
    use pointman_next::root::{A_BAND, A_SIDE, A_THREADS};
    let mut s = harness::open(cx);
    s.cx.simulate_resize(gpui::size(gpui::px(1600.), gpui::px(1000.)));
    s.update(|r, _| r.open_place(Place::Channel("ch_28818".into())));
    s.draw();
    s.press("opt+cmd+up");
    assert_eq!(s.area(), Area::Thread, "the channel's posts have the keys");
    let at = |s: &mut harness::Smoke, id: u64| s.read(|r| r.rects.borrow().get(&id).copied());
    let role = |s: &mut harness::Smoke| s.nodes().into_iter().find(|(i, _)| *i == A_SEARCH_FIELD).map(|(_, n)| n.role()).expect("the bar's node");
    // drawn now, not where it was last drawn
    let drawn = |s: &mut harness::Smoke| {
        s.read(|r| r.rects.borrow_mut().remove(&A_SEARCH_FIELD));
        s.cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear();
        });
        s.draw();
        at(s, A_SEARCH_FIELD)
    };
    let in_band = |s: &mut harness::Smoke, why: &str| {
        s.draw();
        let (bar, band) = (drawn(s).unwrap_or_else(|| panic!("{why}: no bar drawn")), at(s, A_BAND).expect("the band"));
        assert_eq!(role(s), Role::SearchInput, "{why}: the bar, not its button");
        assert!(bar.left() > band.left() && bar.right() < band.right() && bar.bottom() <= band.bottom(), "{why}: in the band: {bar:?}, band {band:?}");
    };
    let folded = |s: &mut harness::Smoke, why: &str| {
        s.draw();
        let (button, side) = (drawn(s).unwrap_or_else(|| panic!("{why}: no button drawn")), at(s, A_SIDE).expect("the sidebar"));
        assert_eq!(role(s), Role::Button, "{why}: folded to its button");
        assert!(button.left() >= gpui::px(Shell::LIGHTS_ROOM) && button.right() < side.right(), "{why}: in the sidebar, clear of the traffic lights: {button:?}, sidebar {side:?}");
        assert!(button.bottom() <= side.top() + gpui::px(Shell::TOOLBAR), "{why}: in its toolbar: {button:?}");
        let first = s.panels()[0];
        let panel = at(s, panels::panel_node(first, panels::P_PANEL)).expect("the panel");
        assert!(panel.top() < gpui::px(Shell::TOOLBAR), "{why}: the panels are still up in the header: {panel:?}");
        button
    };
    let in_list = |s: &mut harness::Smoke, why: &str| {
        s.draw();
        let (bar, list) = (drawn(s).unwrap_or_else(|| panic!("{why}: no bar drawn")), at(s, A_THREADS).expect("the list column"));
        assert_eq!(s.focused().0, A_SEARCH_FIELD, "{why}: the bar has the keys");
        assert_eq!(role(s), Role::SearchInput, "{why}: the bar again");
        assert!(bar.left() >= list.left() && bar.right() <= list.right() && bar.top() >= list.top(), "{why}: at the list column's top: {bar:?}, list {list:?}");
    };
    in_band(&mut s, "one panel");
    s.press("ctrl+w>v");
    s.press("ctrl+w>h");
    let two = s.panels();
    assert_eq!(two.len(), 2, "⌃W v: two panels");
    folded(&mut s, "two panels");
    s.press("cmd+k");
    in_list(&mut s, "⌘K");
    s.press("escape");
    let button = folded(&mut s, "Esc");
    assert_eq!((s.focused_panel(), s.area()), (two[0], Area::Thread), "Esc: the panel's keys are back");
    s.cx.simulate_click(button.center(), gpui::Modifiers::none());
    in_list(&mut s, "a click on the button");
    s.press("escape");
    folded(&mut s, "Esc after the click");
    let press = ActionRequest { action: Action::Click, target_tree: TreeId::ROOT, target_node: NodeId(A_SEARCH_FIELD), data: None };
    s.cx.update(|window, cx| next_ui::a11y::perform(cx, window, press));
    in_list(&mut s, "VoiceOver's press");
    s.press("escape");
    folded(&mut s, "Esc after VoiceOver's press");
    // the sidebar hidden: the band's back over the panels, the bar in it
    s.with_window(|r, window, cx| r.run("view.sidebar", window, cx));
    in_band(&mut s, "two panels, the sidebar hidden");
    s.with_window(|r, window, cx| r.run("view.sidebar", window, cx));
    folded(&mut s, "the sidebar back");
    s.press("ctrl+cmd+f");
    in_band(&mut s, "two panels in full screen");
    s.press("ctrl+cmd+f");
    folded(&mut s, "out of full screen");
    s.press("cmd+w");
    assert_eq!(s.panels().len(), 1, "⌘W: one panel");
    in_band(&mut s, "one panel again");
}

/// VEL-193's narrow half: a channel's band too narrow for the ⌘K bar (an 820 pt window at 200%) folds it to its button,
/// beside ⋯ and not under it; ⌘K gives it the keys at the list column's top, Esc folds it again, and wide again it's in
/// the band.
#[gpui::test]
fn g_search_bar_leaves_a_channels_narrow_band(cx: &mut TestAppContext) {
    use pointman_next::root::search::A_SEARCH_FIELD;
    use pointman_next::root::{A_BAND, A_THREAD_MORE, A_THREADS};
    let mut s = harness::open(cx);
    s.update(|r, _| r.open_place(Place::Channel("ch_28818".into())));
    let at = |s: &mut harness::Smoke, id: u64| s.read(|r| r.rects.borrow().get(&id).copied());
    let resize = |s: &mut harness::Smoke, w: f32, h: f32| {
        s.cx.simulate_resize(gpui::size(gpui::px(w), gpui::px(h)));
        s.draw();
        s.draw();
    };
    let role = |s: &mut harness::Smoke| s.nodes().into_iter().find(|(i, _)| *i == A_SEARCH_FIELD).map(|(_, n)| n.role()).expect("the bar's node");
    let folded = |s: &mut harness::Smoke, why: &str| {
        let (button, band, more) = (at(s, A_SEARCH_FIELD).expect("the button"), at(s, A_BAND).expect("the band"), at(s, A_THREAD_MORE).expect("⋯"));
        assert_eq!(role(s), Role::Button, "{why}: folded to its button");
        assert!(button.left() >= band.left() && button.right() <= more.left(), "{why}: in the band, beside ⋯ and not under it: {button:?}, ⋯ {more:?}, band {band:?}");
        assert!(more.right() <= band.right(), "{why}: ⋯ is still in the band: {more:?}, band {band:?}");
        assert!((button.size.width - button.size.height).abs() < gpui::px(1.), "{why}: the whole button, not cut: {button:?}");
    };
    s.settings("zoom = 2.0\n");
    resize(&mut s, 820., 900.);
    folded(&mut s, "820 pt at 200%");
    s.press("cmd+k");
    s.draw();
    s.draw();
    let (bar, list) = (at(&mut s, A_SEARCH_FIELD).expect("the bar"), at(&mut s, A_THREADS).expect("the list column"));
    assert_eq!(s.focused().0, A_SEARCH_FIELD, "⌘K: the bar has the keys");
    assert!(bar.left() >= list.left() && bar.right() <= list.right(), "at the list column's top: {bar:?}, list {list:?}");
    s.press("escape");
    s.draw();
    s.draw();
    folded(&mut s, "Esc");
    s.settings("zoom = 1.0\n");
    resize(&mut s, 1600., 900.);
    assert_eq!(role(&mut s), Role::SearchInput, "wide at 100%: the bar again");
    let (bar, more) = (at(&mut s, A_SEARCH_FIELD).expect("the bar"), at(&mut s, A_THREAD_MORE).expect("⋯"));
    assert!(bar.right() <= more.left(), "clear of ⋯: {bar:?}, ⋯ {more:?}");
}

/// keys-smoke-ax.sh's g_panels_terminal_by_keys: ⌃W v and 4 make a terminal panel at Open a terminal, with the keys on
/// its first row; 1 opens the board's first terminal there, and the panel's name in the tree says which
#[gpui::test]
fn g_panels_terminal_by_keys(cx: &mut TestAppContext) {
    let mut s = harness::open(cx);
    in_the_posts(&mut s, 1);
    s.press("ctrl+w>v");
    s.press("4");
    let ps = s.panels();
    assert_eq!(panel_kind(&mut s, ps[1]), "terminal", "4: Terminal");
    assert_eq!(s.focused_panel(), ps[1]);
    let label = |s: &mut harness::Smoke, id: u64| s.nodes().into_iter().find(|(i, _)| *i == id).and_then(|(_, n)| n.label().map(str::to_string));
    let name = |s: &mut harness::Smoke| label(s, panels::panel_node(ps[1], panels::P_PANEL));
    assert_eq!(name(&mut s).as_deref(), Some("Panel: Terminal"));
    let focus = s.focused();
    assert_eq!(label(&mut s, focus.0).as_deref(), Some("1 ~/vel29, mac-m4"), "Open a terminal has the keys, on its first row");
    s.press("1");
    assert_eq!(name(&mut s).as_deref(), Some("Panel: Terminal: ~/vel29 on mac-m4"), "1: the board's first terminal, in the panel");
}


// ---- sheets (Next's own: Sheets.swift's NewThreadSheet, NewChannelSheet and NewDMSheet, writing to the fixture's core)

/// ⌘N, ⌥⌘N and ⇧⌘N by keys alone, each writing to the board: New Thread in the open channel (letters type in its
/// fields, never the list's keys; Tab to the text, ↩ breaks its line, ⌘↩ posts and opens the thread); New Channel (↩
/// with a taken name stays, with core's words and what's typed, then a free one opens the channel); New Direct Message
/// (what's typed narrows, ↓ picks, ↩ opens the DM). Esc puts a sheet away and gives the keys back to the reply box.
#[gpui::test]
fn g_sheets_new_thread_channel_dm(cx: &mut TestAppContext) {
    use next_board::Board as _;
    use pointman_next::root::sheets::{A_SHEET, A_SHEET_END, A_SHEET_ERROR, A_SHEET_FIELD0, A_SHEET_ROW0};
    let mut s = harness::open(cx);
    let dialog = |s: &mut harness::Smoke| s.nodes().into_iter().find(|(id, n)| *id == A_SHEET && n.role() == Role::Dialog).map(|(_, n)| n.label().unwrap_or_default().to_string());
    let value = |s: &mut harness::Smoke, id: u64| s.nodes().into_iter().find(|(n, _)| *n == id).and_then(|(_, n)| n.value().map(str::to_string)).unwrap_or_default();
    let label = |s: &mut harness::Smoke, id: u64| s.nodes().into_iter().find(|(n, _)| *n == id).and_then(|(_, n)| n.label().map(str::to_string));
    s.update(|r, _| {
        r.open_place(Place::Channel("ch_31002".into()));
        r.area = Area::Thread;
    });
    let item = s.read(|r| r.item_ix);
    // New Thread
    s.press("cmd+n");
    assert_eq!(dialog(&mut s).as_deref(), Some("New channel"), "⌘N");
    assert_eq!(s.focused().0, A_SHEET_FIELD0, "the name has the keys");
    for k in ["j", "k", "shift+r"] {
        s.press(k);
    }
    assert_eq!(value(&mut s, A_SHEET_FIELD0), "jkR", "letters type in the title");
    assert_eq!(s.read(|r| r.item_ix), item, "no list key acted");
    s.press("cmd+a");
    s.type_text("Launch plan");
    s.press("tab");
    assert_eq!(s.focused().0, A_SHEET_FIELD0 + 1, "Tab: the text");
    s.type_text("Who's on it?");
    s.press("enter");
    s.type_text("Me.");
    assert_eq!(value(&mut s, A_SHEET_FIELD0 + 1), "Who's on it?\nMe.", "↩ breaks the line");
    s.press("cmd+enter");
    assert_eq!(dialog(&mut s), None, "⌘↩ posts");
    let made = s.fixture.borrow().channels().into_iter().find(|c| c.name.as_deref() == Some("Launch plan")).expect("made");
    assert_eq!(next_board::post_text(&s.fixture.borrow().posts(&made.id)[0]), "Who's on it?\nMe.");
    assert_eq!((s.thread(), s.area()), (Some(made.id.clone()), Area::Thread), "the new channel open, the keys in it");
    // New Channel: a taken name, then a free one
    s.press("opt+cmd+n");
    assert_eq!(dialog(&mut s).as_deref(), Some("New channel"), "⌥⌘N");
    s.press("enter");
    assert_eq!(dialog(&mut s).as_deref(), Some("New channel"), "↩ does nothing with no name");
    s.type_text("Look Dev");
    s.press("tab");
    s.type_text("Looks for the app");
    s.press("enter");
    assert_eq!(dialog(&mut s), None, "made");
    let channel = s.fixture.borrow().channels().into_iter().find(|c| c.name.as_deref() == Some("Look Dev")).expect("Look Dev made");
    assert_eq!(channel.topic.as_deref(), Some("Looks for the app"));
    assert_eq!((s.place(), s.area()), (Place::Channel(channel.id.clone()), Area::Thread), "and open");
    assert_eq!(s.sidebar_row(), "Look Dev", "its sidebar row picked");
    // New Direct Message
    s.press("shift+cmd+n");
    assert_eq!(dialog(&mut s).as_deref(), Some("Message someone"), "⇧⌘N");
    s.type_text("vel");
    let rows = A_SHEET_ROW0..A_SHEET_END;
    assert_eq!(s.selected_in(rows.clone()).as_deref(), Some("Velocity, @velocity"), "what's typed narrows, the first picked");
    s.press("down");
    assert_eq!(s.selected_in(rows).as_deref(), Some("Vel29 Reply, @vel29-reply"), "↓ picks the next");
    s.press("enter");
    assert_eq!(dialog(&mut s), None);
    let dm = s.fixture.borrow().channels().into_iter().find(|c| next_board::title(c) == "vel29-reply").expect("the DM");
    assert_eq!(s.place(), Place::Channel(dm.id.clone()), "the DM open");
    // Esc from a sheet opened while typing: the reply box has the keys again
    s.a_channel();
    s.press("opt+cmd+r");
    assert!(s.typing());
    s.press("cmd+n");
    assert!(dialog(&mut s).is_some() && !s.typing());
    s.press("escape");
    assert!(dialog(&mut s).is_none() && s.typing(), "Esc: the sheet goes, the reply box has the keys");
}

// ---- calls (CallStartKeys.swift:66): into a call with no command (VOICE-16; dd-calls, VEL-109)

/// The fixture's thread `thread` open, the keys in its posts.
fn calls_thread(s: &mut harness::Smoke<'_>, thread: &str) {
    use next_board::Board as _;
    let channel = thread.to_string();
    let t = thread.to_string();
    s.update(|r, _| {
        r.open_place(Place::Channel(channel));
        let ix = r.items.iter().position(|i| i.thread.as_deref() == Some(t.as_str())).expect("the thread in its channel");
        r.open_item(ix);
        r.area = Area::Thread;
    });
}

/// what's been asked of core so far
fn calls_acts(s: &mut harness::Smoke<'_>) -> Vec<String> {
    s.fixture.borrow().acts().to_vec()
}

/// this device's call
fn calls_mine(s: &mut harness::Smoke<'_>) -> Option<String> {
    use next_board::Board as _;
    s.fixture.borrow().calls().and_then(|c| c.mine().map(|m| m.id.clone()))
}

/// the call whose panel is up (panels.rs)
fn calls_shown(s: &mut harness::Smoke<'_>) -> Option<String> {
    s.update(|r, cx| r.call_panel_shown(cx))
}

/// main's twice-a-second poll: the board read again, and a call started or joined here brought forward
fn calls_poll(s: &mut harness::Smoke<'_>) {
    s.with_window(|r, window, cx| {
        r.sync_board(cx);
        r.bring_calls_forward(window, cx);
    });
}

/// calls: on "Spike results" (no live call), ⇧⌘H opens Start a Call…'s picker, the thread's agents ticked; j, space and
/// ↩ start the call with those ticked, join it once live, and bring it forward here. In it the Thread menu says Leave
/// the Call; ⌥⌘3 brings it forward again, ⇧⌘H leaves. Esc closes the picker unstarted; ⌥↩ starts it with just you. On
/// "VEL-29 shell", whose call is live, the menu says Join the Call and ⇧⌘H joins it, no picker.
#[gpui::test]
fn g_calls_start_and_join(cx: &mut TestAppContext) {
    use next_board::calls_fixture::{ENDED_THREAD, LIVE_CALL, LIVE_THREAD};
    let mut s = harness::open(cx);
    calls_thread(&mut s, ENDED_THREAD);

    // 1. ⇧⌘H: the picker, the thread's agents ticked; j, space, ↩: StartCall with them, joined, brought forward
    assert_eq!(s.read(|r| r.call_toggle_title()), "Start a Call…");
    s.press("shift+cmd+h");
    let k = s.read(|r| r.call_start.clone()).expect("⇧⌘H opens the picker");
    assert!(!k.picked().is_empty(), "the thread's own agent ticked: {:?}", k.rows);
    s.press("j space");
    let expect = s.read(|r| r.call_start.as_ref().map(|k| k.picked())).expect("still up");
    if k.rows.len() > 1 {
        assert!(expect.contains(&k.rows[1].member), "space ticked the second row: {expect:?}");
    }
    s.press("enter");
    calls_poll(&mut s);
    let call = calls_mine(&mut s).expect("this device's call");
    assert!(s.read(|r| r.call_start.is_none()), "the picker closes once the call is there");
    assert_eq!(calls_acts(&mut s), [format!("StartCall {ENDED_THREAD} {}", expect.join(",")).trim_end().to_string(), format!("JoinCall {call}")]);
    assert_eq!(calls_shown(&mut s), Some(call.clone()), "brought forward here");

    // 2. in it: the menu says Leave the Call; ⌥⌘3 brings it forward, ⇧⌘H leaves
    assert_eq!(s.read(|r| r.call_toggle_title()), "Leave the Call");
    s.press("opt+cmd+3");
    assert_eq!(calls_shown(&mut s), Some(call.clone()), "⌥⌘3: forward");
    s.press("shift+cmd+h");
    assert_eq!(calls_acts(&mut s).last(), Some(&format!("LeaveCall {call}")));
    assert!(calls_mine(&mut s).is_none());

    // 3. Esc closes the picker with nothing started; ⌥↩ starts the call with just you
    let before = calls_acts(&mut s).len();
    s.press("shift+cmd+h");
    assert!(s.read(|r| r.call_start.is_some()));
    s.press("escape");
    assert!(s.read(|r| r.call_start.is_none()) && calls_acts(&mut s).len() == before, "closed, nothing asked");
    s.press("shift+cmd+h");
    s.press("opt+enter");
    assert_eq!(calls_acts(&mut s).get(before).cloned(), Some(format!("StartCall {ENDED_THREAD}")), "with just you");
    assert!(calls_mine(&mut s).is_some());
    s.press("shift+cmd+h");
    assert!(calls_mine(&mut s).is_none(), "left");

    // 4. a live call here: the menu says Join the Call; ⇧⌘H joins it and brings it forward, no picker
    calls_thread(&mut s, LIVE_THREAD);
    assert_eq!(s.read(|r| r.call_toggle_title()), "Join the Call");
    let before = calls_acts(&mut s).len();
    s.press("shift+cmd+h");
    calls_poll(&mut s);
    assert!(s.read(|r| r.call_start.is_none()));
    assert_eq!(calls_acts(&mut s)[before..], [format!("JoinCall {LIVE_CALL}")]);
    assert_eq!(calls_shown(&mut s).as_deref(), Some(LIVE_CALL));
}

/// calls (Show in Call, Calls.swift's ShowInCallKeys): C on the selected post shows it in your call, "Shown in the
/// call" once core has it; in no call, "You're not in a call".
#[gpui::test]
fn g_calls_show_in_call(cx: &mut TestAppContext) {
    use next_board::Board as _;
    use next_board::calls_fixture::{LIVE_CALL, LIVE_THREAD};
    let mut s = harness::open(cx);
    calls_thread(&mut s, LIVE_THREAD);
    s.press("g>g");
    assert_eq!(s.read(|r| r.post_ix), Some(0), "the thread's first post");
    s.press("c");
    assert_eq!(s.read(|r| r.status.clone()), "You're not in a call");
    s.fixture.borrow_mut().join_call(LIVE_CALL).expect("joined");
    s.draw();
    s.press("c");
    assert_eq!(calls_acts(&mut s).last().cloned(), Some(format!("ShowCall {LIVE_CALL} 1 block")));
    assert_eq!(s.read(|r| r.status.clone()), "Shown in the call");
}

/// read (ReadCards.swift): a read card's banner picks its card in Needs you (Swift opens it in a sheet; Next keeps one
/// place for approvals, so there's no Esc to close it); ↩ asks the owner's check for its 12 h, then approves, and the card
/// stays with how long it reads; a kind Next can't sign (an upgrade card) has Approve off, ↩ says why and sends nothing,
/// and ⌫ denies it with no check
#[gpui::test]
fn g_read_approval_card(cx: &mut TestAppContext) {
    use next_board::Board as _;
    use next_board::approvals as rules;
    use pointman_next::root::notify::Clicked;
    let mut s = needs_you_with_approvals(cx);
    s.with_window(|r, window, cx| r.banner_clicked(Clicked::Pick(rules::FIXTURE_READ.into()), window, cx));
    s.draw();
    s.press("enter");
    assert_eq!(s.fixture.borrow().approvals.checks, vec!["let jamess-macbook-air read as you for 12 h".to_string()]);
    assert_eq!(s.fixture.borrow().approvals.decided, vec![(rules::FIXTURE_READ.to_string(), true)]);
    let shown = s.fixture.borrow().approvals().into_iter().find(|a| a.id == rules::FIXTURE_READ).expect("still shown");
    assert_eq!(shown.state, rules::State::Approved);
    assert!(shown.outcome(&|_| "20:40".into()).starts_with("Approved: read-only until"), "how long it reads");
    s.with_window(|r, window, cx| r.banner_clicked(Clicked::Pick(rules::FIXTURE_UPGRADE.into()), window, cx));
    s.draw();
    s.press("enter");
    assert_eq!(s.read(|r| r.status.clone()), rules::IN_THE_APP, "Approve is off: it says why");
    assert_eq!(s.fixture.borrow().approvals.decided.len(), 1, "and sends nothing");
    s.press("delete");
    assert_eq!(s.fixture.borrow().approvals.decided.last(), Some(&(rules::FIXTURE_UPGRADE.to_string(), false)), "⌫ denies it");
    assert_eq!(s.fixture.borrow().approvals.checks.len(), 1, "with no check");
}

/// extform (Next's own, EXT-197): `/browser add spacesheep` and Return in the reply box opens browser's test login,
/// posting nothing, its label spacesheep, on Sign in yourself with the keys in its Sign-in page; ⌘2 is Enter values, the
/// keys in its first value's name. An open form (MB-926): Return goes on from a name to its value, ⇧⌘. shows or hides the value, ⌥⌘A adds one (hidden, the keys in its name), ⇧⌘⌫ takes one
/// away; Return stores the values as browser.spacesheep's record, none of them said to core
#[gpui::test]
fn g_extform_a_form_verb_opens_its_open_form(cx: &mut TestAppContext) {
    use pointman_next::root::sheets::{A_SHEET, field_node};
    let mut s = harness::open(cx);
    s.a_channel();
    s.press("opt+cmd+r");
    s.type_text("/browser add spacesheep");
    s.press("enter");
    let acts = |s: &harness::Smoke| s.fixture.borrow().acts().to_vec();
    assert!(!acts(&s).iter().any(|a| a.starts_with("CreatePost")), "nothing posted: {:?}", acts(&s));
    assert_eq!(s.reply_text(), "", "the box empties");
    let node = |s: &mut harness::Smoke, id: u64| s.nodes().into_iter().find(|(i, _)| *i == id).map(|(_, n)| n);
    let said = |s: &mut harness::Smoke, id: u64| node(s, id).map(|n| (n.role(), n.label().unwrap_or_default().to_string(), n.value().unwrap_or_default().to_string()));
    assert_eq!(s.read(|r| r.sheet_title()), "Add a Test login", "browser's form");
    assert_eq!(said(&mut s, field_node(0)), Some((Role::TextInput, "Label".into(), "spacesheep".into())), "the label filled in");
    assert_eq!(s.read(|r| r.sheet.as_ref().map(|s| s.at)), Some(4), "on Sign in yourself, the keys in its Sign-in page");
    assert!(node(&mut s, A_SHEET).is_some());
    assert_eq!(said(&mut s, field_node(1)), None, "Enter values' fields aren't shown");
    s.press("cmd+2");
    assert_eq!(s.read(|r| r.sheet.as_ref().map(|s| s.at)), Some(1), "⌘2: Enter values, the keys in the first value's name");
    assert_eq!(said(&mut s, field_node(4)), None, "and the Sign-in page isn't shown");

    // a value named and typed, shown; a second, hidden
    s.type_text("url");
    s.press("enter");
    s.type_text("https://spacesheep.dev");
    assert_eq!(said(&mut s, field_node(2)).map(|n| (n.0, n.1)), Some((Role::PasswordInput, "URL".into())), "hidden to start with, said by its name");
    s.press("shift+cmd+.");
    assert_eq!(said(&mut s, field_node(2)), Some((Role::TextInput, "URL".into(), "https://spacesheep.dev".into())), "⇧⌘. shows it");
    s.press("opt+cmd+a");
    assert_eq!(s.read(|r| r.sheet.as_ref().map(|s| (s.fields.len(), s.at))), Some((7, 3)), "a new row, the keys in its name (Sign-in page last)");
    s.type_text("password");
    s.press("enter");
    s.type_text("hunter 2");
    assert_eq!(said(&mut s, field_node(4)), Some((Role::PasswordInput, "PASSWORD".into(), "••••••••".into())), "a hidden one is dots");

    // a third, taken away again; then Return stores it
    s.press("opt+cmd+a");
    s.type_text("extra");
    s.press("shift+cmd+delete");
    assert_eq!(s.read(|r| r.sheet.as_ref().map(|s| s.fields.len())), Some(7), "⇧⌘⌫ takes it away");
    assert_eq!(s.read(|r| r.sheet.as_ref().map(|s| s.at)), Some(5), "the keys go on to who else may use it");
    assert!(s.update(|r, cx| r.sheet_can_go(cx)), "ready to add");
    s.press("enter");
    let last = acts(&s).last().cloned();
    assert_eq!(last.as_deref(), Some("StoreSecret browser.spacesheep vars URL,PASSWORD"), "one record, its values by name");
    assert!(!acts(&s).iter().any(|a| a.contains("hunter")), "core never hears a value");
    assert!(node(&mut s, A_SHEET).is_none(), "the sheet goes");
}

/// extform (Next's own, EXT-197): Sign in yourself from `/browser add spacesheep`'s form, by keys. It opens on its
/// Sign-in page; Return there asks core to sign browser's login in on its machine at that page (CreateSignIn),
/// whose pane opens beside the thread with a bar over it (Cancel, Save) as the form steps aside. Esc puts the pane away
/// and brings the form back as it was, as closing its panel does; started again, ⌘S saves the session there (AnswerSignIn "save"), the pane goes
/// and the form comes back saying what's in the vault, Return its Done. A page that isn't https starts nothing
#[gpui::test]
fn g_extform_sign_in_yourself_by_keys(cx: &mut TestAppContext) {
    use pointman_next::root::sheets::field_node;
    let mut s = harness::open(cx);
    s.a_channel();
    s.press("opt+cmd+r");
    s.type_text("/browser add spacesheep");
    s.press("enter");
    assert_eq!(s.read(|r| r.sheet.as_ref().map(|s| (s.at, s.fields.len()))), Some((4, 5)), "it opens on Sign in yourself, the keys in its page");
    s.press("shift+tab");
    s.press("tab");
    assert_eq!(s.read(|r| r.sheet.as_ref().map(|s| s.at)), Some(4), "Tab goes round the fields shown (Label, Sign-in page, who else)");
    let named = s.nodes().into_iter().find(|(i, _)| *i == field_node(4)).and_then(|(_, n)| n.label().map(String::from));
    assert_eq!(named.as_deref(), Some("Sign-in page"));
    let form_acts = |s: &harness::Smoke| s.fixture.borrow().agents.form_acts.clone();
    s.type_text("http://spacesheep.dev");
    s.press("enter");
    assert!(form_acts(&s).is_empty(), "not https: nothing starts");
    assert_eq!(s.read(|r| r.sheet.as_ref().and_then(|s| s.error.clone())).as_deref(), Some("The sign-in page is an https:// link."));
    s.press("cmd+a");
    s.type_text("https://spacesheep.dev/login");
    s.press("enter");
    s.draw();
    assert_eq!(form_acts(&s), ["CreateSignIn browser/login spacesheep on mac-m4 at https://spacesheep.dev/login"]);
    let aside = |s: &mut harness::Smoke| s.read(|r| r.sheet.as_ref().map(|s| s.aside));
    assert_eq!(aside(&mut s), Some(true), "the form steps aside, kept");
    assert_eq!(s.read(|r| r.signing.as_ref().map(|g| (g.opened, g.tile.is_some()))), Some((true, true)), "its pane opens beside the thread");
    let panels = s.panels().len();
    // Esc: the pane goes, the form's back as it was
    s.press("escape");
    assert_eq!((aside(&mut s), s.read(|r| r.signing.is_none()), s.panels().len()), (Some(false), true, panels - 1), "Esc cancels");
    assert_eq!(s.read(|r| r.sheet.as_ref().map(|s| s.at)), Some(4), "the keys back in the Sign-in page");
    s.press("enter");
    s.draw();
    assert_eq!(aside(&mut s), Some(true), "started again");
    // its panel closed any other way: Cancel too
    close_focused_panel(&mut s);
    assert_eq!((aside(&mut s), s.read(|r| r.signing.is_none()), s.panels().len()), (Some(false), true, panels - 1), "closing its pane cancels");
    s.press("enter");
    s.draw();
    assert_eq!(aside(&mut s), Some(true), "and again");
    s.press("cmd+s");
    s.draw();
    assert_eq!(form_acts(&s).last().map(String::as_str), Some("AnswerSignIn sgn_1 save"), "⌘S saves the session");
    assert!(s.read(|r| r.signing.is_none()), "done");
    assert_eq!(s.panels().len(), panels - 1, "its pane goes");
    let saved = s.read(|r| r.sheet.as_ref().map(|s| (s.aside, s.saved.clone())));
    assert_eq!(saved, Some((false, Some("Signed in: browser.spacesheep v1 is in the vault".into()))), "the form's back, saying so");
    s.press("enter");
    assert!(s.read(|r| r.sheet.is_none()), "Done");
}

/// extform (Next's own, EXT-197): an extension's command with a value missing and no machine opens the picker, the
/// words staying in the reply box: a labelled field for each value it needs, the URL typed filled in and the keys in the
/// Checklist (several lines: Return breaks the line), the machines online first and nixos greyed with why; ⇧Tab to the
/// URL, ↓ picks the next machine, Return runs the whole line from the box, which empties. The machine is kept for
/// `/browser test`, picked again next time; Esc sends nothing
#[gpui::test]
fn g_extform_picker_by_keys(cx: &mut TestAppContext) {
    use pointman_next::root::sheets::{A_SHEET_ROW0, Kind, field_node};
    let mut s = harness::open(cx);
    let _ = std::fs::remove_file(next_theme::settings::path().with_file_name("machine-picks.json"));
    s.a_channel();
    s.press("opt+cmd+r");
    s.type_text("/browser test https://spacesheep.dev");
    s.press("enter");
    let thread = s.thread().expect("a thread");
    let posts = |s: &mut harness::Smoke| {
        let t = thread.clone();
        s.read(|r| r.board.borrow().posts(&t).iter().filter(|p| next_board::post_text(p).starts_with("/browser")).count())
    };
    assert_eq!(posts(&mut s), 0, "nothing posted yet");
    assert_eq!(s.reply_text(), "/browser test https://spacesheep.dev", "the words stay in the box");
    assert_eq!(s.read(|r| (r.sheet.as_ref().map(|s| (s.kind, s.at)), r.sheet_title())), (Some((Kind::Machine, 1)), "/browser test".into()), "the keys in the checklist");
    let field = |s: &mut harness::Smoke, i: usize| s.nodes().into_iter().find(|(id, _)| *id == field_node(i)).map(|(_, n)| (n.label().unwrap_or_default().to_string(), n.value().unwrap_or_default().to_string()));
    assert_eq!(field(&mut s, 0), Some(("URL".into(), "https://spacesheep.dev".into())), "labelled in words, the typed value in it");
    assert_eq!(field(&mut s, 1), Some(("Checklist".into(), String::new())));
    let row = |s: &mut harness::Smoke, i: u64| s.nodes().into_iter().find(|(id, _)| *id == A_SHEET_ROW0 + i).map(|(_, n)| (n.label().unwrap_or_default().to_string(), n.is_selected()));
    assert_eq!(row(&mut s, 0), Some(("jamess-macbook-air".into(), Some(true))), "online first, the first picked");
    assert_eq!(row(&mut s, 1).map(|r| r.0), Some("mac-m4".into()));
    assert!(row(&mut s, 2).is_some_and(|r| r.0.starts_with("nixos, offline")), "{:?}", row(&mut s, 2));
    assert!(!s.update(|r, cx| r.sheet_can_go(cx)), "Run waits for the checklist");
    s.type_text("Open the page");
    s.press("enter");
    s.type_text("Check the title");
    assert_eq!(posts(&mut s), 0, "Return in the checklist breaks the line, never runs");
    s.press("shift+tab");
    s.press("down");
    assert_eq!(row(&mut s, 1).and_then(|r| r.1), Some(true), "↓ picks mac-m4");
    s.press("enter");
    let posted = s.read(|r| r.board.borrow().posts(&thread).last().map(next_board::post_text));
    assert_eq!(posted.as_deref(), Some("/browser test url=https://spacesheep.dev checklist=\"Open the page\nCheck the title\" mac-m4"));
    assert_eq!((posts(&mut s), s.reply_text()), (1, String::new()), "the box sends it and empties");
    assert!(s.read(|r| r.sheet.is_none()));
    // next time: mac-m4 picked; Esc sends nothing and keeps the words
    s.press("opt+cmd+r");
    s.type_text("/browser test https://x");
    s.press("enter");
    assert_eq!(row(&mut s, 1).and_then(|r| r.1), Some(true), "the last one used");
    s.press("escape");
    assert_eq!((posts(&mut s), s.reply_text()), (1, "/browser test https://x".into()));
}

/// Keyboard hints (MB-1242): a click on `/` or `@` types it into the reply box, as the key does; Undo's toast stands
/// clear of the bar; and moving fast through the posts leaves one flash, on the last one.
#[gpui::test]
fn g_keyboard_hints(cx: &mut TestAppContext) {
    use pointman_next::root::{hints::A_HINTS, writes::A_TOAST};
    let mut s = harness::open(cx);
    every_block(&mut s);
    s.press("opt+cmd+up g>g");
    // held: each move takes the flash with it, so there's never more than one
    s.press("j j j j j k");
    let posts = s.read(|r| r.posts_view()).expect("the posts");
    let (flashing, ix) = s.cx.read_entity(&posts, |v, _| (v.flashing().map(str::to_string), v.selected()));
    let here = ix.map(|i| s.read(|r| r.board.borrow().posts("ch_30003")[i].id.clone()));
    assert!(flashing.is_some() && flashing == here, "the flash is on the post you're on: {flashing:?}, {here:?}");

    s.press("shift+p");
    s.draw();
    let bounds = |s: &mut harness::Smoke, id: u64| s.nodes().into_iter().find(|(i, _)| *i == id).and_then(|(_, n)| n.bounds()).expect("drawn");
    let (toast, bar) = (bounds(&mut s, A_TOAST), bounds(&mut s, A_HINTS));
    assert!(toast.y1 <= bar.y0, "Undo's toast is over the bar: toast {toast:?}, bar {bar:?}");

    s.press("opt+cmd+r");
    for (hint, typed) in [("hint-Commands", "/"), ("hint-Mention", "@")] {
        let at = s.cx.debug_bounds(hint).unwrap_or_else(|| panic!("{hint}: drawn")).center();
        s.cx.simulate_click(at, gpui::Modifiers::none());
        s.draw();
        assert_eq!(s.reply_text(), typed, "a click on {hint} types it");
        s.press("cmd+a delete");
        assert_eq!(s.reply_text(), "");
    }
}
