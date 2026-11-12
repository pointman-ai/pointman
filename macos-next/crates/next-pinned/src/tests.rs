use std::cell::RefCell;
use std::rc::Rc;

use gpui::{Keystroke, TestAppContext, VisualTestContext, px};
use next_board::{FixtureBoard, SharedBoard};

use super::*;

struct Host(Entity<PinnedView>);

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child(self.0.clone())
    }
}

/// 2026-11-07 12:00 UTC: the fixture's newest pin is 2 h 48 min before
const NOW: i64 = 1_794_052_800;

type Opened = Rc<RefCell<Vec<PinnedEvent>>>;

/// Pinned in a window 700×800, drawn, on the fixture (changed by `f`), with what it asked the window to open.
fn shown(
    cx: &mut TestAppContext,
    f: impl FnOnce(&mut FixtureBoard),
) -> (Entity<PinnedView>, Rc<RefCell<FixtureBoard>>, Opened, &mut VisualTestContext) {
    cx.update(|cx| next_theme::install(cx, "night"));
    let mut fixture = FixtureBoard::new();
    f(&mut fixture);
    let fb = Rc::new(RefCell::new(fixture));
    let board: SharedBoard = fb.clone();
    let (host, cx) = cx.add_window_view(|_, cx| Host(view(board, cx)));
    cx.simulate_resize(gpui::size(px(700.), px(800.)));
    let v = host.read_with(cx, |h, _| h.0.clone());
    v.update(cx, |v, _| v.now = Some(NOW));
    let opened: Opened = Rc::default();
    let got = opened.clone();
    cx.update(|_, cx| cx.subscribe(&v, move |_, e: &PinnedEvent, _| got.borrow_mut().push(e.clone())).detach());
    cx.run_until_parked();
    (v, fb, opened, cx)
}

fn picked(v: &Entity<PinnedView>, cx: &mut VisualTestContext) -> Option<String> {
    v.read_with(cx, |v, _| v.selected.clone())
}

fn nodes(v: &Entity<PinnedView>, cx: &mut VisualTestContext) -> Vec<(u64, Node)> {
    v.read_with(cx, |v, cx| v.fragment(cx).nodes.into_iter().map(|(n, x)| (n.0, x)).collect())
}

fn open(thread: &str, post: &str, side: bool) -> PinnedEvent {
    PinnedEvent::Open { thread: thread.into(), post: post.into(), side }
}

#[gpui::test]
fn your_pins_newest_first_each_a_row_with_its_author_words_and_where(cx: &mut TestAppContext) {
    let (v, _, _, cx) = shown(cx, |_| {});
    let n = nodes(&v, cx);
    let get = |id: u64| n.iter().find(|(x, _)| *x == id).map(|(_, x)| x.clone()).unwrap_or_else(|| panic!("no node {id}"));
    assert_eq!(get(A_ROOT).label(), Some("Pinned, 6 pinned"), "the panel's title and subtitle");
    let list = get(A_LIST);
    assert_eq!((list.role(), list.author_id()), (Role::List, Some("pinned-list")));
    let rows: Vec<Node> = list.children().iter().map(|c| get(c.0)).collect();
    assert_eq!(
        rows.iter().map(|r| r.author_id().unwrap().to_string()).collect::<Vec<_>>(),
        ["pinned-37436", "pinned-30065", "pinned-50000", "pinned-29600", "pinned-17425", "pinned-28841"],
        "Swift's identifiers, the newest pin first"
    );
    assert!(rows.iter().all(|r| r.role() == Role::ListItem && r.bounds().is_some() && !r.is_selected().unwrap_or(false)));
    assert_eq!(
        rows[0].label(),
        Some("@velocity please share as a spacesheep space, by James, in Planning · #pm-velocity · with its side thread, pinned 2 hr. ago")
    );
    assert_eq!(rows[2].label(), Some("Can you look at the sidebar?, by James Briggs, in Direct · a DM, pinned 1 day ago"));
    assert_eq!(rows[3].label(), Some("Deleted post, by Corequery, in Planning · #pm-velocity, pinned 4 days ago"));
    assert!(rows[5].label().unwrap().contains(", by someone who's gone, in Planning"), "{:?}", rows[5].label());
    assert!(n.iter().all(|(id, _)| (A_ROOT..A_END).contains(id)), "its own ids only");
    assert!(n.iter().all(|(id, _)| *id != A_EMPTY));
}

#[gpui::test]
fn keys_move_through_the_pins_and_stop_at_the_ends(cx: &mut TestAppContext) {
    let (v, _, opened, cx) = shown(cx, |_| {});
    cx.update(|window, cx| v.update(cx, |v, cx| v.take_keys(window, cx)));
    cx.run_until_parked();
    assert_eq!(picked(&v, cx).as_deref(), Some("post_37436"), "the newest, with the keys");
    cx.update(|window, cx| assert!(v.read(cx).has_keys(window, cx)));
    let steps = [
        ("j", "post_30065"),
        ("down", "post_50000"),
        ("k", "post_30065"),
        ("up", "post_37436"),
        ("up", "post_37436"), // the top: stays
        ("shift-g", "post_28841"),
        ("j", "post_28841"), // the bottom: stays
        ("g g", "post_37436"),
        ("end", "post_28841"),
        ("home", "post_37436"),
    ];
    for (keys, want) in steps {
        cx.simulate_keystrokes(keys);
        assert_eq!(picked(&v, cx).as_deref(), Some(want), "after {keys}");
    }
    assert!(opened.borrow().is_empty(), "moving opens nothing");
    // the selected row is the focused node, and says it's selected
    cx.simulate_keystrokes("j");
    cx.update(|window, cx| assert_eq!(v.read(cx).focus(window, cx), Some(NodeId(A_ROW0 + 1))));
    let n = nodes(&v, cx);
    assert_eq!(n.iter().filter(|(_, x)| x.is_selected() == Some(true)).map(|(id, _)| *id).collect::<Vec<_>>(), [A_ROW0 + 1]);
}

#[gpui::test]
fn return_or_l_opens_the_selected_pin_where_it_opens(cx: &mut TestAppContext) {
    let (v, _, opened, cx) = shown(cx, |_| {});
    cx.update(|window, cx| v.update(cx, |v, cx| assert!(!v.run("pinned.open", window, cx), "nothing selected: not Pinned's")));
    cx.update(|window, cx| v.update(cx, |v, cx| v.take_keys(window, cx)));
    cx.simulate_keystrokes("enter");
    cx.simulate_keystrokes("j");
    cx.simulate_keystrokes("l");
    cx.simulate_keystrokes("j j enter");
    assert_eq!(
        *opened.borrow(),
        [
            open("thr_28818", "post_37436", true),  // a side pin: its side thread beside its thread
            open("thr_28818", "post_30065", false), // a post: where it is
            open("thr_28818", "post_28818", false), // deleted since: its thread, at its start
        ]
    );
    // what run says it does, by keys.toml's ids
    cx.update(|window, cx| {
        v.update(cx, |v, cx| {
            assert!(v.run("pinned.first", window, cx));
            assert!(v.run("pinned.open", window, cx));
            assert!(v.run("pinned.unpin", window, cx), "Unpin: the selected one");
            assert!(!v.run("list.next", window, cx));
        })
    });
    let got = opened.borrow();
    assert_eq!(&got[got.len() - 2..], [open("thr_28818", "post_37436", true), PinnedEvent::Unpin { post: "post_37436".into() }]);
}

/// ⌫ (or ⇧P) unpins the selected pin: the window does the write; once it has, Pinned reads the board again and the
/// selection is on the next pin (PinnedKeys.swift's 7).
#[gpui::test]
fn delete_unpins_the_selected_one_and_the_selection_goes_on_to_the_next(cx: &mut TestAppContext) {
    let (v, fb, opened, cx) = shown(cx, |_| {});
    cx.update(|window, cx| v.update(cx, |v, cx| v.take_keys(window, cx)));
    cx.simulate_keystrokes("j");
    assert_eq!(picked(&v, cx).as_deref(), Some("post_30065"));
    cx.simulate_keystrokes("backspace");
    assert_eq!(opened.borrow().last(), Some(&PinnedEvent::Unpin { post: "post_30065".into() }));
    // the window's write, then Pinned reads again
    next_board::Board::unpin_post(&mut *fb.borrow_mut(), "post_30065").unwrap();
    v.update(cx, |v, cx| v.reload(cx));
    assert_eq!(picked(&v, cx).as_deref(), Some("post_50000"), "on to the next");
    assert!(!v.read_with(cx, |v, _| v.pins().iter().any(|p| p.post == "post_30065")));
    cx.simulate_keystrokes("shift-p");
    assert_eq!(opened.borrow().last(), Some(&PinnedEvent::Unpin { post: "post_50000".into() }), "⇧P too");
}

#[gpui::test]
fn a_click_on_a_row_selects_and_opens_it(cx: &mut TestAppContext) {
    let (v, _, opened, cx) = shown(cx, |_| {});
    let at = v.read_with(cx, |v, _| *v.rects.borrow().get(&(A_ROW0 + 4)).unwrap());
    cx.simulate_click(at.center(), gpui::Modifiers::default());
    assert_eq!(picked(&v, cx).as_deref(), Some("post_17425"));
    assert_eq!(*opened.borrow(), [open("thr_17421", "post_17425", true)]);
    cx.update(|window, cx| assert!(v.read(cx).has_keys(window, cx), "the keys come with the click"));
    // VoiceOver's press on a row does the same
    v.update(cx, |v, cx| assert!(v.act(&accesskit::ActionRequest { action: A11yAction::Click, target_tree: accesskit::TreeId::ROOT, target_node: NodeId(A_ROW0 + 2), data: None }, cx)));
    assert_eq!(opened.borrow().last(), Some(&open("thr_35001", "post_50000", false)));
}

#[gpui::test]
fn pinneds_keys_are_its_own_and_the_rest_go_on_to_the_window(cx: &mut TestAppContext) {
    let (v, fb, opened, cx) = shown(cx, |_| {});
    cx.update(|window, cx| v.update(cx, |v, cx| v.take_keys(window, cx)));
    cx.run_until_parked();
    let ks = |s: &str| Keystroke::parse(s).unwrap();
    cx.update(|window, cx| {
        let v = v.read(cx);
        for k in ["j", "k", "down", "up", "enter", "l", "home", "end", "shift-g", "g", "backspace", "shift-p"] {
            assert!(owns(&ks(k), v, window, cx), "{k} is Pinned's");
        }
        for k in ["cmd-k", "h", "x", "cmd-backspace"] {
            assert!(!owns(&ks(k), v, window, cx), "{k} isn't Pinned's");
        }
    });
    // Unpin asks the window, which does the write: the panel itself changes nothing
    cx.simulate_keystrokes("backspace");
    assert_eq!(opened.borrow().last(), Some(&PinnedEvent::Unpin { post: "post_37436".into() }));
    assert_eq!(fb.borrow().pins.as_ref().map(Vec::len), Some(6));
    // a sequence waiting (g of gg): its next key and its Esc are Pinned's
    cx.simulate_keystrokes("g");
    cx.update(|window, cx| {
        let v = v.read(cx);
        assert!(owns(&ks("g"), v, window, cx) && owns(&ks("escape"), v, window, cx));
    });
    // without the keys, nothing is
    cx.update(|window, cx| {
        window.blur();
        assert!(!owns(&ks("j"), v.read(cx), window, cx));
    });
}

#[gpui::test]
fn one_unpinned_elsewhere_moves_the_selection_to_the_one_in_its_place(cx: &mut TestAppContext) {
    let (v, fb, _, cx) = shown(cx, |_| {});
    cx.update(|window, cx| v.update(cx, |v, cx| v.take_keys(window, cx)));
    cx.simulate_keystrokes("j j");
    assert_eq!(picked(&v, cx).as_deref(), Some("post_50000"));
    fb.borrow_mut().pins.as_mut().unwrap().retain(|p| p.post != "post_50000");
    v.update(cx, |v, cx| v.reload(cx));
    assert_eq!(picked(&v, cx).as_deref(), Some("post_29600"));
    // the last one gone: the one before it
    cx.simulate_keystrokes("shift-g");
    fb.borrow_mut().pins.as_mut().unwrap().pop();
    v.update(cx, |v, cx| v.reload(cx));
    assert_eq!(picked(&v, cx).as_deref(), Some("post_17425"));
    // all gone: none, and the empty list says so
    fb.borrow_mut().pins = Some(vec![]);
    v.update(cx, |v, cx| v.reload(cx));
    cx.run_until_parked();
    assert_eq!(picked(&v, cx), None);
    let n = nodes(&v, cx);
    let empty = n.iter().find(|(id, _)| *id == A_EMPTY).map(|(_, x)| x.clone()).unwrap();
    assert_eq!((empty.label(), empty.description()), (Some(EMPTY_TITLE), Some(EMPTY_NOTE)));
    assert_eq!(n.iter().find(|(id, _)| *id == A_ROOT).and_then(|(_, x)| x.label().map(str::to_string)).as_deref(), Some("Pinned"));
    cx.simulate_keystrokes("j enter");
    assert_eq!(picked(&v, cx), None, "nothing to move to");
}

#[gpui::test]
fn before_the_board_reads_them_it_says_loading(cx: &mut TestAppContext) {
    let (v, _, _, cx) = shown(cx, |f| f.pins = None);
    let n = nodes(&v, cx);
    let empty = n.iter().find(|(id, _)| *id == A_EMPTY).map(|(_, x)| x.clone()).unwrap();
    assert_eq!((empty.label(), empty.author_id(), empty.description()), (Some(LOADING), Some("loading"), None));
    assert!(n.iter().all(|(id, _)| *id != A_LIST));
}

#[test]
fn moves_land_as_listkeys_does() {
    use Move::*;
    assert_eq!([Next, Previous, First, Last].map(|m| m.index(None, 3)), [Some(0), Some(2), Some(0), Some(2)]);
    assert_eq!([Next, Previous].map(|m| m.index(Some(2), 3)), [None, Some(1)]);
    assert_eq!(Previous.index(Some(0), 3), None);
    assert_eq!([Next, Previous, First, Last].map(|m| m.index(None, 0)), [None; 4]);
}

#[test]
fn ago_is_swifts_short_relative_time() {
    let now = 1_000_000_000;
    let at = |s: i64| ago(now - s, now);
    assert_eq!(
        [at(10), at(50), at(600), at(3_600 * 3 + 100), at(86_400 + 5), at(86_400 * 3), at(86_400 * 8), at(86_400 * 40), at(86_400 * 400)],
        ["just now", "1 min. ago", "10 min. ago", "3 hr. ago", "1 day ago", "3 days ago", "1 wk. ago", "1 mo. ago", "1 yr. ago"]
    );
    assert_eq!(ago(0, now), "never");
}

/// dd-tasks (VEL-104): a row right-clicked opens its menu, Open Post (a side pin's Open Side Thread) then Unpin; Unpin
/// asks the window to unpin it, and Esc closes the menu.
#[gpui::test]
fn a_rows_menu_opens_or_unpins_it(cx: &mut TestAppContext) {
    let (v, _, opened, cx) = shown(cx, |_| {});
    let at = v.read_with(cx, |v, _| *v.rects.borrow().get(&(A_ROW0 + 4)).unwrap()).center();
    cx.simulate_mouse_down(at, gpui::MouseButton::Right, gpui::Modifiers::default());
    cx.run_until_parked();
    assert_eq!(v.read_with(cx, |v, _| v.menu.as_ref().map(|m| m.0.clone())).as_deref(), Some("post_17425"));
    let labels: Vec<String> = nodes(&v, cx)
        .into_iter()
        .filter(|(id, n)| *id > menu::A_MENU && *id < menu::A_MENU + 10 && n.role() == Role::MenuItem)
        .map(|(_, n)| n.label().unwrap_or_default().to_string())
        .collect();
    assert_eq!(labels, ["Open Side Thread", "Unpin"], "a side pin's");
    v.update(cx, |v, cx| assert!(v.act(&accesskit::ActionRequest { action: A11yAction::Click, target_tree: accesskit::TreeId::ROOT, target_node: NodeId(menu::A_MENU + 2), data: None }, cx)));
    assert_eq!(opened.borrow().last(), Some(&PinnedEvent::Unpin { post: "post_17425".into() }));
    assert!(v.read_with(cx, |v, _| v.menu.is_none()), "closed");
    v.update(cx, |v, cx| assert!(v.act(&accesskit::ActionRequest { action: A11yAction::ShowContextMenu, target_tree: accesskit::TreeId::ROOT, target_node: NodeId(A_ROW0 + 2), data: None }, cx)));
    assert!(v.read_with(cx, |v, _| v.menu.is_some()));
    cx.update(|window, cx| v.update(cx, |v, cx| v.take_keys(window, cx)));
    cx.simulate_keystrokes("escape");
    assert!(v.read_with(cx, |v, _| v.menu.is_none()), "Esc closes it");
    assert_eq!(menu::items(false)[0].0, "Open Post");
}

/// dd-tasks (VEL-104): a failed read of the pins puts the stale banner over those already here; none while it's fine.
#[gpui::test]
fn a_failed_read_puts_the_stale_banner_over_the_pins(cx: &mut TestAppContext) {
    let banner = |v: &Entity<PinnedView>, cx: &mut VisualTestContext| {
        v.update(cx, |v, cx| {
            let p = palette(cx).clone();
            v.stale_el(&p, cx).is_some()
        })
    };
    let (v, fb, _, cx) = shown(cx, |b| {
        b.loads.insert("pins".into(), next_board::ListLoad::Failed { why: "Core is restarting".into(), offline: false });
    });
    assert!(v.read_with(cx, |v, _| !v.pins().is_empty()), "the pins already here stay");
    assert!(banner(&v, cx), "the banner over them");
    fb.borrow_mut().loads.remove("pins");
    assert!(!banner(&v, cx), "read again: gone");
}
