//! The scenarios. Each test is named for the SwiftUI keys-smoke's own name for it: a numbered section of its default
//! run (`s02_…` for "// 2." in main.swift), or a `KEYS_SMOKE_ONLY=<name>` group (`g_<name>_…`). SCENARIOS.md has the
//! table: the key, where the focus starts, what must happen, and why an ignored one is.
//!
//! A scenario that needs a screen or an action Next doesn't have yet is ignored with what it needs; a scenario Next has
//! only part of is split, the part it has here, the rest ignored.

use std::time::Instant;

use gpui::{ClipboardItem, TestAppContext, VisualTestContext};
use next_actions::{Outcome, Stroke};

use crate::harness::{self, Area, Place};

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
    s.channel_with_threads(1);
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
    s.channel_with_threads(1);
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
    s.channel_with_threads(1);
    s.press("opt+cmd+r");
    let posts = s.read(|r| r.posts.len());
    s.type_text("a");
    s.press("shift+enter");
    s.type_text("b");
    s.press("opt+enter");
    assert_eq!(s.reply_text(), "a\nb\n", "two new lines");
    assert_eq!(s.read(|r| r.posts.len()), posts, "nothing sent");
}

/// 1b (vim off). Esc in the reply box gives the keys to the posts, the draft kept
#[gpui::test]
fn s01b_esc_leaves_the_reply_box(cx: &mut TestAppContext) {
    let mut s = harness::open(cx);
    s.channel_with_threads(1);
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
    s.channel_with_threads(1);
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

needs! {
    /// 1b. vim keys in the reply box: Esc for normal mode, a block cursor, b d w u 0 c w y i w p, ↩ sends
    s01b_vim_keys_in_the_reply_box => "needs vim mode in the reply box";
    /// 1c. Show more opens a long post and stays open through an edit, a new post and reopening
    s01c_show_more_stays_open => "needs Show more on long posts";
    /// 1e. a click on a decision card's Other… opens its field, not the picture under it; a face opens the profile
    s01e_decision_card_other_click => "needs decision cards' Other… field and profiles";
    /// 1f. own words on a decision card take ⇧↩ and ⌥↩ as new lines
    s01f_decision_card_own_words_newlines => "needs decision cards' Other… field";
}

// ---- 2. the thread list (main.swift:4446)

/// 2. j and k move, ⇧G to the bottom, gg to the top, with nothing typed
#[gpui::test]
fn s02_thread_list_keys(cx: &mut TestAppContext) {
    let mut s = harness::open(cx);
    s.channel_with_threads(4);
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
    s.channel_with_threads(2);
    s.update(|r, _| r.open_item(0));
    s.press("enter");
    assert!(s.typing(), "↩ on the list gives the reply box the keys");
    assert_eq!(s.reply_text(), "", "and types nothing");
}

needs! {
    /// 2. l on the thread list goes into the thread's posts
    s02_l_goes_into_the_posts => "needs list.select_post (l) in Root::run";
    /// 3. ⌃W v adds a panel, ⌃W h moves the keys to the left one
    s03_ctrl_w_v_and_h_panels => "needs panels in the main window";
    /// 4. ⌘D opens a new panel
    s04_cmd_d_new_panel => "needs panels in the main window";
    /// 5. a terminal with the keys keeps ⌃W and ⌃C, and ⌘D still splits
    s05_terminal_keeps_ctrl_w_and_ctrl_c => "needs the terminal in the main window";
    /// 6. New Panel moved to ⌘E by your keys: ⌘E opens a panel, ⌘D no longer, the menu says ⌘E
    s06_your_key_for_new_panel => "needs panels in the main window";
    /// 7. ⌥H ⌥L set by config.updated move the keys from a panel, the reply box and a terminal
    s07_your_opt_h_opt_l_move_the_keys => "needs panels and the terminal in the main window";
    /// 8. two threads side by side: ⌥H takes the reply box to the left reply box, posts to posts
    s08_typing_goes_with_the_focus => "needs panels in the main window";
    /// 8b. raised panels in the window's header: buttons clear, a title click selects, no window drag
    s08b_panels_in_the_header => "needs panels in the main window";
    /// 8c. the title bar's drag region leaves out raised panels
    s08c_title_bar_drag_region => "needs panels in the main window";
    /// 8c (2). an empty panel (What goes here?) moves with ⌃⇧⌘←, its × closes it
    s08c_empty_panel_moves => "needs panels and the What goes here? picker";
    /// 8d. full screen: panels stay under the toolbar
    s08d_full_screen_panels => "needs full screen (view.full_screen) and panels";
    /// 8d (2). a picker's numbers pick its rows: 2 with the caret, 1 with the panel focused
    s08d_picker_numbers => "needs the What goes here? picker";
    /// 8e. 4 picks Terminal with a terminal panel open; two terminal panels draw their own shells
    s08e_many_terminal_panels => "needs terminal panels";
    /// 8f. an agent's terminal from its thread is a read-only panel with Take over / Give back
    s08f_agent_terminal_panel => "needs terminal panels";
    /// 9. app.links.open: a web link opens a page panel beside the thread, or the browser
    s09_links_open_in_a_page_panel => "needs the page panel";
    /// 10. ⌃⌘N goes to Today and types a todo; ⇧⌘Y opens its history, Esc closes it
    s10_today_by_keys => "needs Today's todos (today.add_todo, today.history)";
}

// ---- 4. ⌘B (main.swift:4489)

/// 4. ⌘B hides the sidebar and shows it again
#[gpui::test]
fn s04_cmd_b_hides_and_shows_the_sidebar(cx: &mut TestAppContext) {
    let mut s = harness::open(cx);
    assert!(s.read(|r| r.sidebar_shown));
    s.press("cmd+b");
    assert!(!s.read(|r| r.sidebar_shown), "⌘B hides the sidebar");
    assert_ne!(s.area(), Area::Sidebar, "the keys leave the hidden sidebar");
    s.press("cmd+b");
    assert!(s.read(|r| r.sidebar_shown), "⌘B shows it again");
    assert_eq!(s.place(), Place::Today, "and nothing else moved");
}

// ---- 11. the View menu as a browser's (main.swift:5007)

/// 11. its items in order, each with its title
#[gpui::test]
fn s11_the_view_menu(cx: &mut TestAppContext) {
    let _ = cx;
    let view = crate::menus::layout(&[]).into_iter().find(|(t, _)| *t == "View").expect("a View menu").1;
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

/// 11. ⌥⌘R goes to the reply box from the list; ⇧⌘I opens the inbox
#[gpui::test]
fn s11_opt_cmd_r_replies_and_shift_cmd_i_is_the_inbox(cx: &mut TestAppContext) {
    let mut s = harness::open(cx);
    s.channel_with_threads(1);
    s.press("opt+cmd+r");
    assert!(s.typing(), "⌥⌘R: the reply box has the keys");
    s.press("escape");
    s.press("shift+cmd+i");
    assert_eq!(s.place(), Place::Inbox, "⇧⌘I: the inbox");
}

needs! {
    /// 11. ⌘= ⌘0 in a terminal size its font, not the app
    s11_terminal_font_zoom => "needs the terminal in the main window";
    /// 12. text in a post selects with the mouse and copies; y copies the post; a table copies tab-separated
    s12_select_and_copy_post_text => "needs text selection in posts and post.copy_text (y)";
    /// 13. Needs you's records: j through posts and records, ↩ presses a record's button, e keeps or dismisses
    s13_needs_you_records_by_keys => "needs Needs you's records (need records, needs.complete, list.done)";
    /// the lead of the last checks: the sidebar's look behind other windows, a new panel where there's room, zoomed clicks
    s13x_sidebar_look_and_zoomed_clicks => "needs panels in the main window";
    /// 14. an approval: j onto its card, ↩ approves after the owner's check, ⌫ denies, e dismisses a decided one
    s14_approvals_by_keys => "needs approvals in Needs you";
}

// ---- KEYS_SMOKE_ONLY groups

/// sidebar: gg j k ⇧G move on the sidebar and open what they land on; f folds a heading; ⌥⌘1 takes the keys back
#[gpui::test]
fn g_sidebar_keys(cx: &mut TestAppContext) {
    let mut s = harness::open(cx);
    s.press("g>g");
    assert_eq!(s.sidebar_row(), "Today", "gg: the top");
    s.press("j");
    assert_eq!((s.sidebar_row(), s.place()), ("Inbox".into(), Place::Inbox), "j moves down and opens Inbox");
    s.press("k");
    assert_eq!((s.sidebar_row(), s.place()), ("Today".into(), Place::Today), "k moves up");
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
    s.channel_with_threads(1);
    s.press("opt+cmd+1");
    assert_eq!(s.area(), Area::Sidebar, "⌥⌘1: the sidebar has the keys");
    s.press("opt+cmd+2");
    assert_eq!(s.area(), Area::List, "⌥⌘2: the thread list has them");
}

/// navkeys (the columns' part): h from the list to the sidebar, l back; ⌥⌘↑ selects a post; Esc from the posts to the
/// reply box and Esc from the reply box back to the posts
#[gpui::test]
fn g_navkeys_columns(cx: &mut TestAppContext) {
    let mut s = harness::open(cx);
    let channel = s.channel_with_threads(1);
    s.press("h");
    assert_eq!(s.area(), Area::Sidebar, "h: from the list to the sidebar");
    s.update(|r, _| r.cursor = r.rows.iter().position(|row| row.place() == Some(&Place::Channel(channel.clone()))).unwrap());
    s.press("l");
    assert_eq!((s.area(), s.place()), (Area::List, Place::Channel(channel)), "l: back into the channel's list");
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

/// workflows (the list's part): from the sidebar into Workflows, j and k move, ↩ opens one
#[gpui::test]
fn g_workflows_list_keys(cx: &mut TestAppContext) {
    let mut s = harness::open(cx);
    s.sidebar_to("Workflows");
    s.press("l");
    let rows = 170_100..171_000;
    let first = s.selected_in(rows.clone());
    assert!(first.is_some(), "a workflow is selected");
    s.press("j");
    assert_ne!(s.selected_in(rows.clone()), first, "j moves down");
    s.press("k");
    assert_eq!(s.selected_in(rows.clone()), first, "k moves up");
    s.press("enter");
    assert!(s.nodes().iter().any(|(id, _)| *id == 170_003), "↩ opens its steps");
}

/// graph (from the sidebar): a workflow opens on its graph; l and h step through its steps; Esc gives the list its keys
#[gpui::test]
fn g_graph_keys(cx: &mut TestAppContext) {
    let mut s = harness::open(cx);
    s.sidebar_to("Workflows");
    s.press("l");
    s.press("enter");
    let nodes = 171_000..172_000;
    assert!(s.nodes().iter().any(|(id, _)| nodes.contains(id)), "↩ opens the workflow on its graph");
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

/// clicks (the thread list's part): a click on a row's words opens it as a click on its padding does
#[gpui::test]
fn g_clicks_on_a_thread_rows_words(cx: &mut TestAppContext) {
    let mut s = harness::open(cx);
    s.channel_with_threads(3);
    s.update(|r, _| r.open_item(0));
    let rect = s.read(|r| r.rects.borrow().get(&(crate::root::A_THREAD_ROW + 2)).copied()).expect("the third row is drawn");
    let words = gpui::point(rect.origin.x + gpui::px(24.), rect.origin.y + gpui::px(12.));
    s.cx.simulate_click(words, gpui::Modifiers::none());
    s.draw();
    assert_eq!(s.read(|r| r.item_ix), Some(2), "the click on its title opened it");
}

needs! {
    /// sidebar: n makes a group, ⇧J ⇧K move, m moves to a group, r renames, d d deletes, u restores; ⇧⌘X Extensions
    g_sidebar_editing => "needs sidebar editing (sidebar.new_group, move, rename, delete, undo) and Extensions";
    /// navkeys: ⌥⌘← ⌥⌘→ and ⌃W h l move panel→list→sidebar; ↩ opens a side thread; ⇧↩ quotes; h l ring a post's items
    g_navkeys_panels_and_side_threads => "needs panels, side threads and post.item_next/previous";
    /// newest: a long thread opens at its newest post and stays there through resizes; your own new post comes into view
    g_newest_post_in_sight => "needs the thread view's scroll position to read (newest post in sight)";
    /// drop: Rota dropped on each half of a page panel at 100% and 150%
    g_drop_on_a_page_panel => "needs panels and the page panel";
    /// media: scroll and ⌘= ⌘0 zoom an image or video at the pointer; a PDF's ⌘-scroll
    g_media_zoom => "needs the file viewer's zoom keys (⌘= ⌘0 on an image)";
    /// files: a member link opens their profile in a focused panel; again adds none
    g_files_profile_panel => "needs profiles and panels";
    /// market: Extensions' search, ↩ I h T ⌫ B; ⇧⌘X opens it; the sidebar's lists open as panels
    g_market_extensions_by_keys => "needs the Extensions marketplace (go.extensions)";
    /// updates: a ready build waits while a reply is half typed; the prompt's Esc and ↩; ⌃⌘U checks
    g_updates_prompt => "needs the updates prompt";
    /// node: This Mac's node registers from Applications only, names, settings carried over (no keys)
    g_node_this_mac => "needs This Mac's node";
    /// profiles: Tab in the reply box completes /spawn's --profile and then the profile
    g_profiles_spawn_tab_completion => "needs /spawn completion in the reply box";
    /// replies: ↩ on a post opens its side thread to read, i types, the reply answers its root; Q quotes; F follows
    g_replies_side_threads => "needs side threads (post.open_side, post.quote, post.follow)";
    /// sidelong: a long paste posts whole in a side thread, its panel never blank, the post in sight
    g_sidelong_side_thread_paste => "needs side threads in their own panel";
    /// control: ⌃⌘R takes control of a Mac in a screen pane; keys go to it; Esc Esc gives it back
    g_control_screen_pane => "needs the screen pane";
    /// sideinpanel: a side thread inside its thread's panel; ⌥⌘← → move the keys; ⇧⌘O takes it out; ⌘W closes it
    g_sideinpanel_side_thread_keys => "needs side threads and panels";
    /// signinkeep: /github add opens a sign-in form; ↩ opens its page; the code closes both
    g_signinkeep_sign_in_form => "needs the reply box's sign-in form and the page panel";
    /// tracekeep: Settings › Privacy's trace retention by → ←, with a confirm on shorter
    g_tracekeep_trace_retention => "needs Settings › Privacy & Security's trace retention";
    /// awake: Settings › Machines › Keep awake: 2 and 4 pick modes, Z sleeps, Esc back
    g_awake_keep_awake_keys => "needs Keep awake's keys (modes, Z) in Settings › Machines";
    /// settings: the General rows change zoom and notifications by keys; the GitHub sheet; MCP servers' form
    g_settings_rows_and_sheets => "needs Settings' row keys (space, →) and its GitHub and MCP sheets";
    /// sideheader: a side thread's header stays at its panel's top while replies scroll
    g_sideheader_stays_put => "needs side threads in their own panel";
    /// tasks: T on a post opens its task card; ↩ opens the newest post; ⌘I project settings
    g_tasks_task_card_from_a_post => "needs the task card from a post (post.task)";
    /// search: ⌘F, AGC-16 ↩ opens the task card, ↓ gives the results the keys; ⌘K puts a typed ref first
    g_search_tasks_and_jump => "needs search (go.search) and Jump To (go.jump)";
    /// jumps: a post link lands on the post, marked, in other panels and side threads; ⌥⌘U to the side thread's post
    g_jumps_post_links => "needs post links (pointman://) and thread.side_root";
    /// pickers: What goes here?'s 4 swaps in the Terminal picker; ↓↓↩ picks a machine; Esc back
    g_pickers_what_goes_here => "needs panels and the What goes here? picker";
    /// opens: an opened thread lands on its newest or first unread post, marked; layouts mark only new posts
    g_opens_open_marks => "needs panels, saved layouts and the post mark";
    /// read: a read approval's card: ↩ approves after the owner's check, Esc closes, ⌫ denies
    g_read_approval_card => "needs approvals (the read card)";
    /// clicks: inbox, Needs you, search results, project and Today cards open on a click on their words
    g_clicks_on_other_cards => "needs inbox and Needs you panels, search and Today cards";
    /// refposts: @ on a channel row opens its next mention; P the author, U the post answered, T task, W workflow
    g_refposts_mentions_and_post_refs => "needs sidebar.mention and post.author, replied_to, task, workflow";
    /// refs: ⌥⌘L lists what has the keys' references; ↩ opens a thread, profile, Machines or task
    g_refs_references_picker => "needs the references picker (⌥⌘L)";
    /// finder: ⇧F reveals a post's file in Finder, and from the file page
    g_finder_show_in_finder => "needs post.show_in_finder (⇧F) on a post";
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
    /// pinned: ⇧P pins, ⌥⇧P pins a side thread's root; the Pinned panel, ↩ opens, ⌫ unpins
    g_pinned_posts => "needs pinned posts (post.pin) and the Pinned panel";
    /// paneldrag: every kind of panel drags onto the thread's half; Esc cancels
    g_paneldrag_every_panel => "needs panels in the main window";
    /// taskclose: ⌥⌘X closes a task as not needed, ⌥⌘O as a duplicate, ⌥⌘⌫ deletes it
    g_taskclose_close_and_delete => "needs task closing keys on the project board (⌥⌘X ⌥⌘O ⌥⌘⌫)";
    /// termcopy: a drag in a terminal panel copies on mouse-up; a double-click copies a word
    g_termcopy_copy_on_select => "needs terminal panels";
    /// linktask: ⇧T on a post suggests tasks; Esc links none; ↩ links one; the menu unlinks
    g_linktask_link_to_task => "needs Link to Task (post.link_task)";
    /// movetask: ⌥⌘P moves a task to another project, under an epic
    g_movetask_move_to_project => "needs Move to Project (⌥⌘P) on the project board";
    /// refcards: ⌥⌘L on a board's card lists its references; ↩ opens a task or a profile
    g_refcards_card_references => "needs the references picker (⌥⌘L) on a card";
    /// panelfocus: one mark, where the keys are, as ⌥H and ⌥L go through panels, the list and the sidebar
    g_panelfocus_one_mark => "needs panels in the main window";
    /// tracefocus: a trace panel below a thread keeps j and ↓; ⌥⌘↑ gives j back to the thread
    g_tracefocus_trace_panel_keeps_keys => "needs trace panes beside a thread";
    /// graph: a workflow's graph by keys: hjkl, gg G, ↩ details, o d wires, f fits, [ ] passes, v values
    g_graph_go_workflows_and_graph_extras => "needs go.workflows (⇧⌘E) in Root, and the graph's Test pass, draft diff and reject";
    /// workflows: ⇧⌘E opens Workflows; ⌃⌘↩ dry run; ⌃⌘O and ⌘↩ the summary; Space; d d deletes
    g_workflows_editor_keys => "needs go.workflows (⇧⌘E) in Root, and the editor's keys (toggle, test, delete, save, run_test say not built yet)";
    /// instructions: a pane's instructions card; Esc hides it; ⌘↩ marks it done
    g_instructions_pane_card => "needs panes' instructions cards";
    /// voice: an agent's voice picker: ↑↓ jk, Space plays, ⌥← ⌥→ speed, ↩ saves, ⌥⌘V from a profile
    g_voice_picker => "needs the voice picker";
    /// call: a call's pane: M mutes, H raises a hand; F and ↩ force-invite; ⌥⇧⌘H ends
    g_call_pane_keys => "needs calls";
    /// share: in a call, ] cycles shares; S and C share the screen and camera; ⇧S stops
    g_share_in_a_call => "needs calls";
    /// calls: the call keys, plus ⇧⌘H's picker, start, join, ⌥⌘3, Esc, ⌥↩
    g_calls_start_and_join => "needs calls (thread.start_call, go.call)";
    /// statuspill: a thread's status lines as one pill; ⌥⌘S opens and folds it
    g_statuspill_status_lines => "needs the thread's status pill (thread.status)";
    /// threadarchive: the Archived fold, ⌃⌘E archives and unarchives; R is blocked; the More menu
    g_threadarchive_archived_threads => "needs thread archiving (thread.archive)";
    /// video: video panes attach, draw aspect-fit, follow sight; sound in step; leaving panels closes them (no keys)
    g_video_panes => "needs video panes";
}
