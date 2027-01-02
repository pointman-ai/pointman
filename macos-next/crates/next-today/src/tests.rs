use std::cell::RefCell;
use std::rc::Rc;

use gpui::{Entity, TestAppContext, VisualTestContext, px};
use next_board::{FixtureBoard, SharedBoard};

use super::*;

struct Host(Entity<TodayView>);

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child(self.0.clone())
    }
}

/// Today in a window 900×800, drawn, with the fixture it reads (to see what went to core).
fn shown(cx: &mut TestAppContext, f: impl FnOnce(&mut FixtureBoard)) -> (Entity<TodayView>, Rc<RefCell<FixtureBoard>>, &mut VisualTestContext) {
    cx.update(|cx| {
        next_theme::install(cx, "night");
        next_ui::text_input::bind_keys(cx);
    });
    let mut fixture = FixtureBoard::new();
    f(&mut fixture);
    let fb = Rc::new(RefCell::new(fixture));
    let board: SharedBoard = fb.clone();
    let (host, cx) = cx.add_window_view(|_, cx| Host(view(board, cx)));
    cx.simulate_resize(gpui::size(px(900.), px(800.)));
    cx.run_until_parked();
    let v = host.read_with(cx, |h, _| h.0.clone());
    (v, fb, cx)
}

fn sent(fb: &Rc<RefCell<FixtureBoard>>) -> Vec<String> {
    fb.borrow().today.inputs.iter().map(|(s, b, i)| format!("{s}/{b} {}", today::words(i))).collect()
}

fn texts(v: &Entity<TodayView>, cx: &mut VisualTestContext) -> Vec<(String, bool)> {
    v.read_with(cx, |v, _| v.todos().iter().map(|i| (i.text.clone(), i.done)).collect())
}

fn node(v: &Entity<TodayView>, cx: &mut VisualTestContext, id: u64) -> Option<Node> {
    v.read_with(cx, |v, cx| v.fragment(cx).nodes.into_iter().find(|(n, _)| n.0 == id).map(|(_, n)| n))
}

#[gpui::test]
fn todays_sections_in_your_order_drawn_with_their_nodes(cx: &mut TestAppContext) {
    let (v, _, cx) = shown(cx, |_| {});
    v.read_with(cx, |v, cx| {
        let page = v.shown().unwrap();
        assert_eq!(page.sections.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(), ["rings", "needs_you", "todos", "done"]);
        let f = v.fragment(cx);
        let label = |id: u64| f.nodes.iter().find(|(n, _)| n.0 == id).and_then(|(_, n)| n.label().map(str::to_string));
        assert_eq!(label(A_HEADER).as_deref(), Some("Today, Saturday 7 November"));
        assert_eq!(label(A_SECTION0).as_deref(), Some("Summary"));
        assert_eq!(label(A_SECTION0 + 1).as_deref(), Some("Waiting on you"));
        assert_eq!(label(A_SECTION0 + 2).as_deref(), Some("Todos"));
        assert_eq!(label(A_SECTION0 + 3).as_deref(), Some("Done today"));
        // the rings' words: each its number and line
        let rings = f.nodes.iter().find(|(n, _)| n.0 == A_BLOCK0).map(|(_, n)| n.description().unwrap_or_default().to_string()).unwrap();
        assert_eq!(rings, "Needs you. 2, 2 decisions; Asked. 1, 1 question; Agents. 2, 2 busy; Nodes. 2, 2 of 3 online");
        // the todos: a check box each (Swift's identifiers), then Add a todo
        let rows: Vec<_> = f.nodes.iter().filter(|(n, _)| (A_ROW0..A_ROW0 + 10).contains(&n.0)).map(|(_, n)| n.clone()).collect();
        assert_eq!(rows.len(), 4);
        assert_eq!(rows[0].role(), Role::CheckBox);
        assert_eq!(rows[0].author_id(), Some("pane-check-todos-todo_1"));
        assert_eq!(rows[3].toggled(), Some(accesskit::Toggled::True), "Merge round 12 is done");
        let add = f.nodes.iter().find(|(n, _)| n.0 == A_ADD).map(|(_, n)| n.clone()).unwrap();
        assert_eq!((add.role(), add.label(), add.author_id()), (Role::TextInput, Some("Add a todo"), Some("pane-add-todos")));
    });
}

/// Swift's keys-smoke 10, here: New Todo puts the typing in Add a todo, and what's typed and Return goes to core as
/// `add`; the field is empty for the next one, which shows at once.
#[gpui::test]
fn new_todo_types_a_todo_that_goes_to_core(cx: &mut TestAppContext) {
    let (v, fb, cx) = shown(cx, |_| {});
    cx.update(|window, cx| v.update(cx, |v, cx| assert!(v.run("today.add_todo", window, cx))));
    cx.run_until_parked();
    cx.update(|window, cx| assert!(v.read(cx).typing(window, cx), "the add field has the keys"));
    cx.simulate_input("milk");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert_eq!(sent(&fb), ["todos/todos add milk"]);
    assert_eq!(texts(&v, cx)[3], ("milk".to_string(), false), "after the open ones");
    cx.update(|window, cx| {
        assert_eq!(v.read(cx).add.read(cx).value(), "", "ready for the next");
        assert!(v.read(cx).typing(window, cx), "still in the field");
    });
    // blank: nothing goes
    cx.simulate_input("   ");
    cx.simulate_keystrokes("enter");
    assert_eq!(sent(&fb).len(), 1);
}

#[gpui::test]
fn keys_on_a_todo_tick_edit_move_and_delete_it(cx: &mut TestAppContext) {
    let (v, fb, cx) = shown(cx, |_| {});
    cx.update(|window, cx| v.update(cx, |v, cx| v.take_keys(window, cx)));
    cx.run_until_parked();
    assert_eq!(v.read_with(cx, |v, _| v.at.clone()), Some(At::Row("todo_1".into())));
    cx.simulate_keystrokes("space");
    // core's answer puts it among the done ones, and the keys stay on it
    assert_eq!(texts(&v, cx)[2..], [("Review VEL-48's list".to_string(), true), ("Merge round 12".to_string(), true)]);
    assert_eq!(v.read_with(cx, |v, _| v.at.clone()), Some(At::Row("todo_1".into())));
    cx.simulate_keystrokes("up");
    assert_eq!(v.read_with(cx, |v, _| v.at.clone()), Some(At::Row("todo_3".into())));
    cx.simulate_keystrokes("cmd-alt-up");
    assert_eq!(texts(&v, cx)[0].0, "Answer the Planning thread", "moved above");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    cx.update(|window, cx| assert!(v.read(cx).typing(window, cx), "↩ edits"));
    cx.simulate_keystrokes("cmd-a");
    cx.simulate_input("Answer Planning");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert_eq!(texts(&v, cx)[0].0, "Answer Planning");
    cx.update(|window, cx| assert!(v.read(cx).focus.is_focused(window), "the keys back on the row"));
    cx.simulate_keystrokes("cmd-backspace");
    cx.run_until_parked();
    assert_eq!(texts(&v, cx).len(), 3);
    assert_eq!(sent(&fb), [
        "todos/todos check todo_1",
        "todos/todos move todo_3 before todo_2",
        "todos/todos edit todo_3 Answer Planning",
        "todos/todos delete todo_3",
    ]);
    // the keys on the next row; ↓ past the last to Add a todo, ↩ there types
    assert_eq!(v.read_with(cx, |v, _| v.at.clone()), Some(At::Row("todo_2".into())));
    cx.simulate_keystrokes("down down down");
    assert_eq!(v.read_with(cx, |v, _| v.at.clone()), Some(At::Add));
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    cx.update(|window, cx| assert!(v.read(cx).typing(window, cx)));
}

/// A change shows at once while core thinks, and goes back, with core's reason under the list, when it says no.
#[gpui::test]
fn a_change_shows_at_once_and_goes_back_when_core_says_no(cx: &mut TestAppContext) {
    let (v, fb, cx) = shown(cx, |f| {
        f.today.delay = std::time::Duration::from_secs(600);
        f.today.refuse = Some("Core is busy: try again.".into());
    });
    v.update(cx, |v, cx| v.tick("todo_2", cx));
    assert_eq!(texts(&v, cx)[1], ("Try Pointman Next's Today on the Air".to_string(), true), "shown at once");
    assert!(v.read_with(cx, |v, _| v.waiting()));
    cx.executor().advance_clock(std::time::Duration::from_millis(500));
    cx.run_until_parked();
    assert!(v.read_with(cx, |v, _| v.waiting()), "still thinking: shown as done meanwhile");
    assert_eq!(texts(&v, cx)[1].1, true);
    fb.borrow_mut().today.delay = std::time::Duration::ZERO; // core answers
    cx.executor().advance_clock(std::time::Duration::from_millis(200));
    cx.run_until_parked();
    assert_eq!(texts(&v, cx)[1].1, false, "put back");
    assert!(!v.read_with(cx, |v, _| v.waiting()));
    assert_eq!(v.read_with(cx, |v, _| v.refusal.clone().map(|r| r.reason)).as_deref(), Some("Core is busy: try again."));
    let said = node(&v, cx, A_REFUSED).expect("the reason has a node");
    assert_eq!((said.label(), said.author_id()), (Some("Core is busy: try again."), Some("pane-refused-todos")));
    // core takes the next one: the reason goes
    fb.borrow_mut().today.refuse = None;
    v.update(cx, |v, cx| v.tick("todo_2", cx));
    cx.run_until_parked();
    assert!(texts(&v, cx).contains(&("Try Pointman Next's Today on the Air".to_string(), true)));
    assert!(v.read_with(cx, |v, _| v.refusal.is_none()));
}

/// Waiting on you's Done swipe goes to core and the card goes, at once and in core's answer.
#[gpui::test]
fn done_on_a_card_goes_to_core(cx: &mut TestAppContext) {
    let (v, fb, cx) = shown(cx, |f| f.today.delay = std::time::Duration::from_secs(600));
    let cards = |v: &Entity<TodayView>, cx: &mut VisualTestContext| -> Vec<String> {
        v.read_with(cx, |v, _| {
            let page = v.shown().unwrap();
            let s = page.sections.iter().find(|s| s.id == "needs_you").unwrap();
            let j = serde_json::to_value(s).unwrap();
            j["blocks"][0]["list"]["items"].as_array().map(|a| a.iter().map(|i| i["id"].as_str().unwrap().to_string()).collect()).unwrap_or_default()
        })
    };
    let before = cards(&v, cx);
    assert_eq!(before.len(), 2);
    let contexts = v.read_with(cx, |v, _| {
        let j = serde_json::to_value(v.shown().unwrap().sections.iter().find(|s| s.id == "needs_you").unwrap()).unwrap();
        j["blocks"][0]["list"]["items"].as_array().unwrap().iter().map(|i| i["context"].as_str().unwrap_or_default().to_string()).collect::<Vec<_>>()
    });
    assert_eq!(contexts, ["Planning", "DM"], "where each is: a channel, or a DM");
    v.update(cx, |v, cx| v.send("needs_you", "needs_you", today::swipe(&before[0], "done"), cx));
    assert_eq!(sent(&fb), [format!("needs_you/needs_you swipe {} done", before[0])]);
    assert_eq!(cards(&v, cx), [before[1].clone()], "gone at once");
    fb.borrow_mut().today.delay = std::time::Duration::ZERO;
    cx.executor().advance_clock(std::time::Duration::from_millis(200));
    cx.run_until_parked();
    assert!(!v.read_with(cx, |v, _| v.waiting()));
    assert_eq!(cards(&v, cx), [before[1].clone()], "and in core's answer");
}

/// ⇧⌘Y: the days beside the day picked, ↓ older and ↑ newer, Esc back.
#[gpui::test]
fn todo_history_by_keys(cx: &mut TestAppContext) {
    let (v, _, cx) = shown(cx, |_| {});
    cx.update(|window, cx| v.update(cx, |v, cx| assert!(v.run("today.history", window, cx))));
    cx.run_until_parked();
    let dialog = node(&v, cx, A_HISTORY).expect("the sheet");
    assert_eq!((dialog.role(), dialog.label()), (Role::Dialog, Some("Todo history")));
    assert_eq!(node(&v, cx, A_DAY0).and_then(|n| n.label().map(str::to_string)).as_deref(), Some("Today: 1 done · 3 open"));
    assert_eq!(node(&v, cx, A_DAY0 + 1).and_then(|n| n.label().map(str::to_string)).as_deref(), Some("Yesterday: 3 done · 2 open"));
    assert_eq!(node(&v, cx, A_DAY0 + 2).and_then(|n| n.label().map(str::to_string)).as_deref(), Some("Thursday 5 November: 1 done"));
    assert_eq!(v.read_with(cx, |v, _| v.picked_day().map(|d| d.0)).as_deref(), Some("2026-11-07"));
    cx.simulate_keystrokes("down");
    assert_eq!(v.read_with(cx, |v, _| v.picked_day().map(|(d, t)| (d, t.map(|t| (t.done.len(), t.open.len()))))), Some(("2026-11-06".into(), Some((3, 2)))));
    cx.simulate_keystrokes("left left left");
    assert_eq!(v.read_with(cx, |v, _| v.picked_day().map(|d| d.0)).as_deref(), Some("2026-11-03"), "stops at the oldest");
    cx.simulate_keystrokes("up");
    assert_eq!(v.read_with(cx, |v, _| v.picked_day().map(|d| d.0)).as_deref(), Some("2026-11-05"));
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert!(v.read_with(cx, |v, _| v.history.is_none()));
    assert!(node(&v, cx, A_HISTORY).is_none());
}

#[test]
fn days_are_named_as_the_history_names_them() {
    assert_eq!(long_day("2026-11-07", None), "Saturday 7 November");
    assert_eq!(long_day("2025-12-31", Some(2026)), "Wednesday 31 December 2025");
    assert_eq!(long_day("2024-02-29", None), "Thursday 29 February");
    assert_eq!(day_label("2026-11-07", "2026-11-07"), "Today");
    assert_eq!(day_label("2026-10-31", "2026-11-01"), "Yesterday");
    assert_eq!(day_label("2026-11-03", "2026-11-07"), "Tuesday 3 November");
    assert_eq!(long_day("nope", None), "nope");
}

/// On the Mac, a day in the locale's own order, as Swift's Today writes it: month first in the US, day first in Britain.
#[cfg(target_os = "macos")]
#[test]
fn the_mac_writes_the_day_in_its_locales_order() {
    assert_eq!(crate::mac_day("2026-11-07", None, Some("en_US")).as_deref(), Some("Saturday, November 7"));
    assert_eq!(crate::mac_day("2026-11-07", None, Some("en_GB")).as_deref(), Some("Saturday 7 November"));
    assert_eq!(crate::mac_day("nope", None, Some("en_US")), None);
}

/// As TodayContent: an empty section isn't drawn (bar the todos, which keep their Add field), "Nothing's waiting on
/// you." once every one of core's sections bar the rings is empty, and while core hasn't answered, the rings at nought.
#[test]
fn empty_sections_go_and_the_page_says_its_quiet() {
    let section = |v: serde_json::Value| -> pb::TodaySection { serde_json::from_value(v).unwrap() };
    let empty = section(serde_json::json!({"id": "needs_you", "title": "Waiting on you", "blocks": [{"name": "needs_you", "empty": {"title": "Nothing's waiting on you."}}]}));
    let no_lines = section(serde_json::json!({"id": "done", "title": "Done today", "blocks": [{"name": "done", "list": {"style": "STYLE_LINES", "limit": 5, "items": []}}]}));
    let no_todos = section(serde_json::json!({"id": "todos", "title": "Todos", "blocks": [{"name": "todos", "input": {"checklist": {"items": [], "add": true}}}]}));
    let a_line = section(serde_json::json!({"id": "done", "title": "Done today", "blocks": [{"name": "done", "list": {"style": "STYLE_LINES", "limit": 5, "items": [{"id": "x", "title": "✅ shipped"}]}}]}));
    assert!(!drawn(&empty) && !drawn(&no_lines));
    assert!(drawn(&no_todos), "the todos keep their Add field");
    assert!(drawn(&a_line));
    assert_eq!(limited_len(&a_line), Some(1), "Done today's count");
    assert!(in_lines(&a_line) && !in_lines(&empty));
    let rings = loading_page();
    assert_eq!(rings.sections.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(), ["rings"]);
    let page = |ss: Vec<pb::TodaySection>| Today { sections: [rings.sections.clone(), ss].concat(), ..Default::default() };
    assert!(quiet(&page(vec![empty.clone(), no_lines.clone(), no_todos.clone()])));
    assert!(!quiet(&page(vec![empty, a_line])));
}

/// As StaleBanner over Today (Today.swift:185): while Today's load has failed, a line over the page says so (grey and
/// "Offline" when core is out of reach, else core's words), the page keeping what it had, and Retry asks again.
#[gpui::test]
fn a_failed_load_puts_the_stale_banner_over_the_page_and_retry_asks_again(cx: &mut TestAppContext) {
    let (v, fb, cx) = shown(cx, |f| {
        f.loads.insert("today".into(), ListLoad::Failed { why: "The board isn't answering.".into(), offline: true });
    });
    cx.update(|window, cx| window.draw(cx).clear());
    let banner = node(&v, cx, A_STALE).expect("the banner is drawn");
    assert_eq!(banner.label(), Some("Offline: this may be out of date"));
    assert!(node(&v, cx, A_RETRY).is_some_and(|n| n.supports_action(A11yAction::Click)));
    v.read_with(cx, |v, _| assert!(v.shown().is_some(), "the page it had stays"));
    // core turned it down: its words, in the alert
    fb.borrow_mut().loads.insert("today".into(), ListLoad::Failed { why: "not yours".into(), offline: false });
    cx.update(|window, cx| window.draw(cx).clear());
    assert_eq!(node(&v, cx, A_STALE).and_then(|n| n.label().map(str::to_string)).as_deref(), Some("Couldn't refresh: not yours"));
    // core answers again; Retry reads it, and the banner goes
    fb.borrow_mut().loads.remove("today");
    let ask = accesskit::ActionRequest { action: A11yAction::Click, target_tree: accesskit::TreeId::ROOT, target_node: NodeId(A_RETRY), data: None };
    v.update(cx, |v, cx| assert!(v.act(&ask, cx)));
    cx.update(|window, cx| window.draw(cx).clear());
    assert!(node(&v, cx, A_STALE).is_none(), "loaded: no banner");
}


/// Today's summary as James picked it (VEL-75 c): Needs you, Asked and Agents are their numbers, in their tone when
/// there's something to count and secondary at nought (as an unlit ring); only Nodes, a part of a whole, keeps its
/// ring. The row's words for VoiceOver are what they were, on the summary's own node.
#[gpui::test]
fn the_summary_is_plain_counts_with_a_ring_only_for_nodes(cx: &mut TestAppContext) {
    let (v, _, cx) = shown(cx, |_| {});
    cx.update(|window, cx| window.draw(cx).clear());
    let p = cx.update(|_, cx| palette(cx).clone());
    v.read_with(cx, |v, _| {
        let page = v.shown().unwrap();
        let charts = summary_charts(&page.sections[0]);
        assert_eq!(charts.iter().map(|c| c.title.as_str()).collect::<Vec<_>>(), ["Needs you", "Asked", "Agents", "Nodes"]);
        assert_eq!(charts.iter().map(is_nodes).collect::<Vec<_>>(), [false, false, false, true], "a ring for Nodes only");
        let (two, red) = count_number(&charts[0], &p);
        assert_eq!((two.as_str(), red), ("2", next_posts::blocks::tone_color(&p, charts[0].tone.to_i32())), "Needs you's 2, in its tone");
    });
    // while it loads, every count at nought: secondary, not red
    let nought = summary_charts(&loading_page().sections[0]);
    assert_eq!(nought.iter().map(is_nodes).collect::<Vec<_>>(), [false, false, false, true]);
    assert_eq!(count_number(&nought[0], &p), ("0".to_string(), p.dim));
    let words = node(&v, cx, A_BLOCK0).expect("the summary's node");
    assert_eq!(words.description(), Some("Needs you. 2, 2 decisions; Asked. 1, 1 question; Agents. 2, 2 busy; Nodes. 2, 2 of 3 online"));
    assert!(words.bounds().is_some_and(|b| b.y1 - b.y0 > 60.), "where the row is drawn: {:?}", words.bounds());
}

/// The summary's four share one line while their names fit; where they don't (a narrow panel, Next at its largest
/// zoom) the row wraps onto another line, so it grows taller rather than cutting a name, and Waiting on you moves down
/// with it.
#[gpui::test]
fn the_summary_wraps_rather_than_cut_where_its_names_dont_fit(cx: &mut TestAppContext) {
    let (v, _, cx) = shown(cx, |_| {});
    let row = |cx: &mut VisualTestContext| {
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear());
        let b = node(&v, cx, A_BLOCK0).and_then(|n| n.bounds()).expect("the summary is drawn");
        let next = node(&v, cx, A_SECTION0 + 1).and_then(|n| n.bounds()).expect("Waiting on you is drawn");
        (b.y1 - b.y0, next.y0)
    };
    let (one_line, under) = row(cx);
    // a panel 200 points wide: Today's 168 inside its margins can't hold four names side by side
    cx.simulate_resize(gpui::size(px(200.), px(800.)));
    let (narrow, narrow_under) = row(cx);
    assert!(narrow > one_line * 1.6, "wrapped onto another line: {narrow} high, {one_line} on one");
    assert!(narrow_under > under, "Waiting on you below it");
    // at 900 wide again but Next's largest zoom (200%): the same wrap, at twice the size
    cx.simulate_resize(gpui::size(px(900.), px(800.)));
    assert_eq!(row(cx).0, one_line, "one line again at 900");
    cx.update(|window, _| next_theme::zoom::apply(window, 2.0));
    cx.simulate_resize(gpui::size(px(400.), px(800.)));
    let (zoomed, _) = row(cx);
    assert!(zoomed > narrow * 1.6, "at 200% in a 400-wide panel it wraps too, each line twice as tall: {zoomed} vs {narrow}");
}

/// dd-tasks (VEL-104): a todo right-clicked opens its menu; Done ticks it, Edit (from the tree) opens its text box on
/// the next draw, Delete deletes it; Esc closes the menu.
#[gpui::test]
fn a_todos_menu_ticks_edits_and_deletes_it(cx: &mut TestAppContext) {
    let (v, fb, cx) = shown(cx, |_| {});
    cx.update(|window, cx| v.update(cx, |v, cx| v.take_keys(window, cx)));
    cx.run_until_parked();
    let at = v.read_with(cx, |v, _| *v.rects.borrow().get(&A_ROW0).unwrap()).center();
    cx.simulate_mouse_down(at, gpui::MouseButton::Right, gpui::Modifiers::default());
    cx.run_until_parked();
    assert_eq!(v.read_with(cx, |v, _| v.menu.as_ref().map(|m| m.0.clone())).as_deref(), Some("todo_1"));
    let menu = node(&v, cx, menu::A_MENU).expect("its menu in the tree");
    assert_eq!(menu.role(), Role::Menu);
    let press = |v: &Entity<TodayView>, cx: &mut VisualTestContext, id: u64, action: A11yAction| {
        v.update(cx, |v, cx| v.act(&accesskit::ActionRequest { action, target_tree: accesskit::TreeId::ROOT, target_node: NodeId(id), data: None }, cx))
    };
    assert_eq!(node(&v, cx, menu::A_MENU + 1).and_then(|n| n.label().map(str::to_string)).as_deref(), Some("Done"));
    assert!(press(&v, cx, menu::A_MENU + 1, A11yAction::Click));
    cx.run_until_parked();
    assert_eq!(sent(&fb), ["todos/todos check todo_1"]);
    assert!(v.read_with(cx, |v, _| v.menu.is_none()), "closed");
    // Show Menu on the first row, then Edit: its box on the next draw
    assert!(press(&v, cx, A_ROW0, A11yAction::ShowContextMenu));
    cx.run_until_parked();
    assert!(press(&v, cx, menu::A_MENU + 2, A11yAction::Click));
    cx.update(|window, cx| window.draw(cx).clear());
    cx.run_until_parked();
    assert!(v.read_with(cx, |v, _| v.editing.is_some()), "Edit opens its text box");
    assert!(press(&v, cx, A_ROW0, A11yAction::ShowContextMenu));
    cx.update(|window, cx| v.update(cx, |v, cx| v.take_keys(window, cx)));
    cx.simulate_keystrokes("escape");
    assert!(v.read_with(cx, |v, _| v.menu.is_none()), "Esc closes it");
}

/// Today beside a 300 pt sidebar, as the window has it: not at the window's corner.
struct Beside(Entity<TodayView>);

impl Render for Beside {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().flex().child(div().flex_none().w(px(300.)).h_full()).child(div().flex_1().h_full().child(self.0.clone()))
    }
}

/// dd-tasks (VEL-104): a todo's menu opens where it was right-clicked in the window, with Today away from the window's
/// corner too (it was off by Today's own place, under the panels beside it), and one opened at the window's foot is
/// moved up into it.
#[gpui::test]
fn a_todos_menu_opens_where_it_was_right_clicked(cx: &mut TestAppContext) {
    cx.update(|cx| next_theme::install(cx, "night"));
    let board: SharedBoard = Rc::new(RefCell::new(FixtureBoard::new()));
    let (host, cx) = cx.add_window_view(|_, cx| Beside(view(board, cx)));
    cx.simulate_resize(gpui::size(px(900.), px(800.)));
    cx.run_until_parked();
    let v = host.read_with(cx, |h, _| h.0.clone());
    cx.update(|window, cx| window.draw(cx).clear());
    cx.run_until_parked();
    let row = v.read_with(cx, |v, _| *v.rects.borrow().get(&A_ROW0).unwrap());
    assert!(row.origin.x >= px(300.), "Today beside the sidebar: {row:?}");
    let at = row.center();
    cx.simulate_mouse_down(at, gpui::MouseButton::Right, gpui::Modifiers::default());
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear());
    cx.run_until_parked();
    let menu = v.read_with(cx, |v, _| v.rects.borrow().get(&menu::A_MENU).copied()).expect("the menu's box");
    // its box is inside its 1 pt edge
    let near = |a: gpui::Pixels, b: gpui::Pixels| (a - b).abs() <= px(2.);
    assert!(near(menu.origin.x, at.x) && near(menu.origin.y, at.y), "at the click {at:?}: {menu:?}");
    let id = v.read_with(cx, |v, _| v.todos()[0].id.clone());
    let foot = gpui::point(px(860.), px(796.));
    v.update(cx, |v, cx| v.open_menu(&id, foot, cx));
    cx.update(|window, cx| window.draw(cx).clear());
    cx.run_until_parked();
    let menu = v.read_with(cx, |v, _| v.rects.borrow().get(&menu::A_MENU).copied()).expect("the menu's box");
    assert!(menu.origin.y + menu.size.height <= px(800.) && menu.origin.x + menu.size.width <= px(900.), "inside the window: {menu:?}");
}

/// dd-tasks (VEL-104): a todo dragged onto another's row takes its place: before it from below, after it from above,
/// as ⌥⌘↑ ⌥⌘↓ write it; dropped on itself, nothing goes.
#[gpui::test]
fn a_todo_dropped_on_another_takes_its_place(cx: &mut TestAppContext) {
    let (v, fb, cx) = shown(cx, |_| {});
    v.update(cx, |v, cx| v.drop_todo("todo_3", "todo_1", cx));
    cx.run_until_parked();
    assert_eq!(texts(&v, cx)[0].0, "Answer the Planning thread", "on top now");
    v.update(cx, |v, cx| v.drop_todo("todo_3", "todo_3", cx));
    v.update(cx, |v, cx| v.drop_todo("todo_3", "todo_2", cx));
    cx.run_until_parked();
    assert_eq!(sent(&fb), ["todos/todos move todo_3 before todo_1", "todos/todos move todo_3 after todo_2"]);
}

/// MB-1252: the Todos panel's view: the todos alone, under no date and no title, with Today's keys; what's done in it
/// shows in Today once Today reads the board again. With none it says so; with Todos not one of Today's sections, where
/// to turn them on.
#[gpui::test]
fn the_todos_alone_are_todays_own(cx: &mut TestAppContext) {
    let (today, fb, cx) = shown(cx, |_| {});
    let board: SharedBoard = fb.clone();
    let (host, cx) = cx.add_window_view(|_, cx| Host(todos_view(board, cx)));
    cx.run_until_parked();
    let v = host.read_with(cx, |h, _| h.0.clone());
    v.read_with(cx, |v, cx| {
        assert_eq!(v.drawn_page().0.sections.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(), [TODOS]);
        let f = v.fragment(cx);
        let has = |id: u64| f.nodes.iter().any(|(n, _)| n.0 == id);
        assert!(has(A_ROW0) && has(A_ADD) && !has(A_HEADER) && !has(A_QUIET));
    });
    cx.update(|window, cx| v.update(cx, |v, cx| v.take_keys(window, cx)));
    cx.simulate_keystrokes("space");
    assert_eq!(sent(&fb), ["todos/todos check todo_1"]);
    today.update(cx, |t, cx| t.reload(cx));
    assert_eq!(texts(&today, cx), texts(&v, cx), "one list");

    for _ in 0..texts(&v, cx).len() {
        v.update(cx, |v, cx| {
            let first = v.todos()[0].id.clone();
            v.delete(&first, cx);
        });
    }
    cx.run_until_parked();
    assert_eq!(node(&v, cx, A_QUIET).and_then(|n| n.label().map(str::to_string)).as_deref(), Some(NO_TODOS));
    fb.borrow_mut().today_sections = vec!["rings".into()];
    v.update(cx, |v, cx| v.reload(cx));
    cx.run_until_parked();
    assert_eq!(node(&v, cx, A_QUIET).and_then(|n| n.label().map(str::to_string)).as_deref(), Some(HIDDEN));
}
