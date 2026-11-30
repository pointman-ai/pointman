use std::cell::RefCell;

use gpui::{TestAppContext, VisualTestContext};
use next_board::FixtureBoard;
use serde_json::json;

use super::*;
use gpui::{IntoElement, Render, div};

struct Host(Entity<ManagerView>);

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child(self.0.clone())
    }
}

type Said = Rc<RefCell<Vec<ManagerEvent>>>;

/// A made-up one on two machines, the second failing on an older version, with panes and commands.
fn demo() -> Extension {
    serde_json::from_value(json!({"id": "demo", "name": "Demo Deck", "version": "0.10.0", "summary": "Shows things", "kind": "KIND_EXTENSION",
        "runsIn": "RUNS_IN_NODE", "state": "STATE_READY", "adds": ["ADDS_COMMANDS"],
        "commands": [{"kind": "demo.show", "title": "Show it"}],
        "panes": [{"id": "deck", "title": "Deck", "opens": ["OPENS_MENU"]}, {"id": "card", "title": "Card", "opens": ["OPENS_LINK", "OPENS_COMMAND"]}],
        "nodes": [{"node": {"id": "node_1"}, "machine": {"name": "mac-m4"}, "state": "running", "version": "0.10.0"},
                  {"node": {"id": "node_2"}, "machine": {"name": "jamess-macbook-air"}, "state": "failed", "version": "0.9.0"}]}))
    .unwrap()
}

/// The manager `w` points wide on the fixture (changed by `f`), drawn, with the keys, and what it asked the window.
fn shown(cx: &mut TestAppContext, w: f32, f: impl FnOnce(&mut FixtureBoard)) -> (Entity<ManagerView>, Rc<RefCell<FixtureBoard>>, Said, &mut VisualTestContext) {
    cx.update(|cx| {
        next_theme::install(cx, "night");
        next_ui::text_input::bind_keys(cx);
    });
    let mut fixture = FixtureBoard::new();
    f(&mut fixture);
    let fb = Rc::new(RefCell::new(fixture));
    let board: SharedBoard = fb.clone();
    let (host, cx) = cx.add_window_view(|_, cx| Host(view(board, cx)));
    cx.simulate_resize(gpui::size(px(w), px(900.)));
    let v = host.read_with(cx, |h, _| h.0.clone());
    let said: Said = Rc::default();
    let got = said.clone();
    cx.update(|_, cx| cx.subscribe(&v, move |_, e: &ManagerEvent, _| got.borrow_mut().push(e.clone())).detach());
    cx.update(|window, cx| v.update(cx, |v, cx| v.take_keys(window, cx)));
    cx.run_until_parked();
    (v, fb, said, cx)
}

fn with_demo(b: &mut FixtureBoard) {
    b.extensions.push(demo());
}

fn nodes(v: &Entity<ManagerView>, cx: &mut VisualTestContext) -> Vec<(u64, Node)> {
    cx.run_until_parked();
    v.read_with(cx, |v, cx| v.fragment(cx).nodes.into_iter().map(|(n, x)| (n.0, x)).collect())
}

fn at(v: &Entity<ManagerView>, cx: &mut VisualTestContext) -> Option<String> {
    v.read_with(cx, |v, _| v.at.clone())
}

fn point_at(v: &Entity<ManagerView>, cx: &mut VisualTestContext, id: &str) {
    cx.update(|_, cx| v.update(cx, |v, cx| assert!(v.point_at(id, cx), "{id}")));
    cx.run_until_parked();
}

fn card_words(v: &Entity<ManagerView>, cx: &mut VisualTestContext) -> Vec<String> {
    nodes(v, cx).iter().filter(|(id, _)| (A_CARD0..A_LINE0).contains(id)).map(|(_, x)| x.label().unwrap_or_default().to_string()).collect()
}

fn button_words(v: &Entity<ManagerView>, cx: &mut VisualTestContext) -> Vec<String> {
    v.read_with(cx, |v, cx| v.buttons(cx).into_iter().map(|b| b.words).collect())
}

#[gpui::test]
fn a_card_each_what_needs_you_first_with_its_state(cx: &mut TestAppContext) {
    let (v, _, _, cx) = shown(cx, 900., with_demo);
    let cards = card_words(&v, cx);
    assert!(cards[0].starts_with("DaVinci Resolve, Extension · 0.12.0, Needs you, Not working on mac-m4"), "{cards:?}");
    assert!(cards[1].starts_with("Demo Deck, Extension · 0.9.0, Needs you"), "the oldest machine's version: {cards:?}");
    assert!(cards.iter().any(|c| c.starts_with("Desktop, Extension · 0.9.1, Installed")), "{cards:?}");
    assert!(cards.last().unwrap().starts_with("ElevenLabs, Extension · 0.3.0, Voices"), "not added: last, no state: {cards:?}");
    let n = nodes(&v, cx);
    assert!(n.iter().all(|(id, _)| (A_ROOT..A_END).contains(id)), "its own ids only");
    assert!(!n.iter().any(|(id, _)| *id == A_PAGE), "the grid alone");
}

/// 3 columns from 760 points with a rail, 2 under it and 1 under 460 with chips over the grid; a row's cards as high.
#[gpui::test]
fn the_columns_follow_the_width(cx: &mut TestAppContext) {
    for (w, cols) in [(900., 3), (700., 2), (400., 1)] {
        let (v, _, _, cx) = shown(cx, w, with_demo);
        nodes(&v, cx);
        let (a, b, c, f, f2) = v.read_with(cx, |v, _| {
            let r = v.rects.borrow();
            let at = |id: u64| r.get(&id).copied();
            (at(A_CARD0).unwrap(), at(A_CARD0 + cols - 1).unwrap(), at(A_CARD0 + cols).unwrap(), at(A_FILTER0).unwrap(), at(A_FILTER0 + 1).unwrap())
        });
        assert!((a.top() - b.top()).abs() < px(0.5) && (a.size.height - b.size.height).abs() < px(0.5), "{w}: one row, one height: {a:?} {b:?}");
        assert!(c.top() > a.top(), "{w}: the next row starts after {cols}");
        if w >= WIDE {
            assert!(f.right() <= a.left() && f2.top() > f.top(), "{w}: a rail left of the grid");
        } else {
            assert!(f.bottom() <= a.top() && f2.left() > f.left(), "{w}: chips over it");
        }
    }
}

#[gpui::test]
fn keys_move_in_the_grid_out_to_the_filters_and_into_a_page(cx: &mut TestAppContext) {
    let (v, _, said, cx) = shown(cx, 900., with_demo);
    let order: Vec<String> = cx.update(|_, cx| v.read(cx).cards(cx).into_iter().map(|e| e.id).collect());
    let is = |v: &Entity<ManagerView>, cx: &mut VisualTestContext, i: usize, after: &str| assert_eq!(at(v, cx).as_deref(), Some(order[i].as_str()), "after {after}");
    for (keys, i) in [("l", 1), ("right", 2), ("l", 2), ("j", 5), ("h", 4), ("up", 1), ("down", 4), ("g g", 0), ("shift-g", order.len() - 1), ("down", order.len() - 1), ("home", 0)] {
        cx.simulate_keystrokes(keys);
        is(&v, cx, i, keys);
    }
    cx.simulate_keystrokes("l enter");
    assert_eq!(v.read_with(cx, |v, _| v.zone), Zone::Page, "its page, over the grid");
    let n = nodes(&v, cx);
    assert!(n.iter().any(|(id, x)| *id == A_NAME && x.label().is_some_and(|l| l.starts_with("Demo Deck, Extension · 0.9.0, Shows things"))), "{n:?}");
    assert!(!n.iter().any(|(id, _)| *id == A_GRID), "in the grid's place");
    cx.simulate_keystrokes("j j");
    assert_eq!(v.read_with(cx, |v, _| v.button), 2, "through its buttons");
    cx.simulate_keystrokes("escape");
    assert_eq!(v.read_with(cx, |v, _| v.zone), Zone::Grid);
    is(&v, cx, 1, "Esc: back on its card");
    // past the left edge: the filters, each taken as the keys move; right, back in the grid
    cx.simulate_keystrokes("h h");
    assert_eq!(v.read_with(cx, |v, _| v.zone), Zone::Filters);
    cx.simulate_keystrokes("j j");
    assert_eq!(v.read_with(cx, |v, _| v.filter), Filter::NeedsYou);
    assert!(card_words(&v, cx).iter().all(|c| c.contains("Needs you")));
    cx.simulate_keystrokes("l");
    assert_eq!(v.read_with(cx, |v, _| v.zone), Zone::Grid);
    cx.simulate_keystrokes("h left");
    assert_eq!(*said.borrow(), [ManagerEvent::Left], "left of the filters: the sidebar");
}

#[gpui::test]
fn filters_and_search_narrow_the_grid(cx: &mut TestAppContext) {
    let (v, _, _, cx) = shown(cx, 900., |b| {
        let mut e = demo();
        e.source = serde_json::from_value::<Extension>(json!({"id": "x", "source": {"repo": "someone/pointman-demo", "tag": "v1", "addedAt": "2099-01-01T00:00:00Z"}})).unwrap().source;
        b.extensions.push(e);
    });
    let filters: Vec<&str> = v.read_with(cx, |v, _| v.filters().into_iter().map(Filter::words).collect());
    assert_eq!(filters[..4], ["All", "Installed", "Needs you", "Just added"]);
    assert!(filters.contains(&"Panes") && filters.contains(&words::HARNESS.1) && !filters.contains(&"Video"), "the kinds there are: {filters:?}");
    let pick = |v: &Entity<ManagerView>, cx: &mut VisualTestContext, f: Filter| cx.update(|_, cx| v.update(cx, |v, cx| v.set_filter(f, cx)));
    pick(&v, cx, Filter::JustAdded);
    assert_eq!(card_words(&v, cx).len(), 1, "the one whose release came in now");
    pick(&v, cx, Filter::Installed);
    assert!(card_words(&v, cx).iter().all(|c| !c.starts_with("ElevenLabs")));
    cx.simulate_keystrokes("c");
    assert_eq!(v.read_with(cx, |v, _| v.filter), Filter::Kind(0), "c: the first kind");
    cx.simulate_keystrokes("b");
    assert_eq!(v.read_with(cx, |v, _| v.filter), Filter::All, "b: all");
    // / then words; Esc clears them, again gives the grid the keys
    cx.simulate_keystrokes("/");
    cx.simulate_input("voices");
    assert_eq!(card_words(&v, cx).len(), 1, "its summary matches");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert_eq!((at(&v, cx).as_deref(), v.read_with(cx, |v, _| v.zone)), (Some("elevenlabs"), Zone::Page), "Return opens the first");
    cx.simulate_keystrokes("escape escape");
    assert!(card_words(&v, cx).len() > 5, "cleared");
    // ↑ stays in the search; ↓ goes into the cards, though the filters had the keys before
    let typing = |v: &Entity<ManagerView>, cx: &mut VisualTestContext| cx.update(|w, cx| v.read(cx).field.focus_handle(cx).is_focused(w));
    cx.simulate_keystrokes("/");
    v.update(cx, |v, _| v.zone = Zone::Filters);
    cx.simulate_keystrokes("up");
    cx.run_until_parked();
    assert!(typing(&v, cx), "up: still typing");
    cx.simulate_keystrokes("down");
    cx.run_until_parked();
    assert!(!typing(&v, cx), "down: the cards have the keys");
    assert_eq!(v.read_with(cx, |v, _| v.zone), Zone::Grid);
    cx.simulate_keystrokes("l");
    assert_eq!(at(&v, cx), cx.update(|_, cx| v.read(cx).cards(cx).get(1).map(|e| e.id.clone())), "and move from the first");
    cx.simulate_keystrokes("/");
    cx.simulate_input("zzz");
    let n = nodes(&v, cx);
    assert!(n.iter().any(|(id, x)| *id == A_STATE && x.label() == Some("Nothing here. No extension matches All.")));
}

#[gpui::test]
fn very_wide_the_page_stands_beside_the_grid(cx: &mut TestAppContext) {
    let (v, _, _, cx) = shown(cx, 1400., with_demo);
    point_at(&v, cx, "demo");
    let n = nodes(&v, cx);
    assert!(n.iter().any(|(id, _)| *id == A_GRID) && n.iter().any(|(id, x)| *id == A_PAGE && x.label() == Some("Demo Deck")), "both");
}

#[gpui::test]
fn the_page_says_each_machine_and_opens_its_panes(cx: &mut TestAppContext) {
    let (v, _, said, cx) = shown(cx, 900., with_demo);
    point_at(&v, cx, "demo");
    let rows: Vec<(String, String, bool)> = v.read_with(cx, |v, cx| {
        v.lines(cx).into_iter().filter_map(|l| if let Line::Row { title, detail, alert, .. } = l { Some((title, detail, alert)) } else { None }).collect()
    });
    let row = |t: &str| rows.iter().find(|r| r.0 == t).map(|r| (r.1.as_str(), r.2));
    assert_eq!(row("mac-m4"), Some(("0.10.0 · running", false)));
    assert_eq!(row("jamess-macbook-air").map(|r| (r.0.starts_with("0.9.0 · not working"), r.1)), Some((true, true)), "{rows:?}");
    assert_eq!(row("Card"), Some(("Opens from a link and a command", false)));
    assert_eq!(row("demo.show"), Some(("Show it", false)));
    let words = button_words(&v, cx);
    assert_eq!(words[0], "Update All to 0.10.0");
    let open = words.iter().position(|w| w == "Open").expect("Deck opens by hand");
    cx.update(|_, cx| v.update(cx, |v, _| v.button = open));
    cx.simulate_keystrokes("enter");
    let spec = json!({"extension": "demo", "open": "deck", "target": {}});
    assert_eq!(*said.borrow(), [ManagerEvent::OpenPane(spec.as_object().unwrap().clone())]);
}

/// The row with `title` and its first button, as drawn: the button with its border, which its rect is inside of.
fn row_and_button(v: &Entity<ManagerView>, cx: &mut VisualTestContext, title: &str) -> (gpui::Bounds<gpui::Pixels>, gpui::Bounds<gpui::Pixels>) {
    cx.run_until_parked();
    v.read_with(cx, |v, cx| {
        let mut ix = 0;
        for (i, l) in v.lines(cx).into_iter().enumerate() {
            match l {
                Line::Row { title: t, .. } if t == title => return (v.rects.borrow()[&(A_LINE0 + i as u64)], v.rects.borrow()[&(A_BUTTON0 + ix)].dilate(px(1.))),
                Line::Actions(b) | Line::Row { buttons: b, .. } => ix += b.len() as u64,
                _ => {}
            }
        }
        panic!("no row {title}")
    })
}

#[gpui::test]
fn a_rows_buttons_go_under_its_words_where_they_dont_fit_beside_them(cx: &mut TestAppContext) {
    // the same panel at the app's 100% and 200%: by what fits, so a short row stays one line at both
    let (v, _, _, cx) = shown(cx, 480., with_demo);
    point_at(&v, cx, "demo");
    let beside = |(row, b): (gpui::Bounds<gpui::Pixels>, gpui::Bounds<gpui::Pixels>)| (row.right() - b.right()).abs() < px(1.) && b.left() > row.center().x;
    for title in ["jamess-macbook-air", "Deck"] {
        let at = row_and_button(&v, cx, title);
        assert!(beside(at), "100%, {title}: {at:?}");
    }
    cx.update(|window, _| {
        window.set_rem_size(px(32.));
        window.refresh();
    });
    let (row, b) = row_and_button(&v, cx, "jamess-macbook-air");
    assert!((row.left() - b.left()).abs() < px(1.) && b.right() <= row.right(), "200%: under its words, in the row: {row:?} {b:?}");
    let (deck, open) = row_and_button(&v, cx, "Deck");
    assert!(beside((deck, open)), "200%, Deck: {deck:?} {open:?}");
    assert!(row.size.height > deck.size.height + b.size.height / 2., "two lines: {row:?} {deck:?}");
}

#[gpui::test]
fn a_cards_name_has_two_lines_then_is_cut_and_its_label_has_it_whole(cx: &mut TestAppContext) {
    let mut tall = |name: &str| {
        let (v, _, _, cx) = shown(cx, 900., |b| {
            // the only card, so its row is as high as it is
            let mut e = demo();
            e.name = name.into();
            b.extensions = vec![e];
        });
        assert!(card_words(&v, cx)[0].starts_with(&format!("{name}, ")), "{name}: whole in its label");
        v.read_with(cx, |v, _| v.rects.borrow()[&A_CARD0].size.height)
    };
    let (one, two, cut) = (tall("Demo Deck"), tall(&"Demo Deck ".repeat(4).trim().to_string()), tall(&"Demo Deck ".repeat(40).trim().to_string()));
    assert!(two > one + px(8.), "a second line: {one:?} {two:?}");
    assert!((cut - two).abs() < px(0.5), "and no third: {two:?} {cut:?}");
}

#[gpui::test]
fn update_goes_at_once_and_its_buttons_wait(cx: &mut TestAppContext) {
    let (v, fb, _, cx) = shown(cx, 900., with_demo);
    point_at(&v, cx, "demo");
    cx.simulate_keystrokes("u");
    assert_eq!(fb.borrow().agents.changes, [("demo".to_string(), Change::Update(vec!["jamess-macbook-air".into()]))], "the machine with the older one");
    let n = nodes(&v, cx);
    let step = n.iter().find(|(id, _)| *id == A_STEP).and_then(|(_, x)| x.label().map(str::to_string));
    assert_eq!(step.as_deref(), Some("Updating on jamess-macbook-air: waiting for the machines…"));
    assert!(button_words(&v, cx).iter().all(|w| w == "Open"), "no change while one's on its way");
    cx.simulate_keystrokes("u");
    assert_eq!(fb.borrow().agents.changes.len(), 1, "once");
    // the machine says so
    let mut now = demo();
    now.nodes[1].version = Some("0.10.0".into());
    now.nodes[1].state = Some("running".into());
    fb.borrow_mut().extensions.retain(|e| e.id != "demo");
    fb.borrow_mut().extensions.push(now);
    cx.update(|_, cx| v.update(cx, |v, cx| v.reload(cx)));
    let n = nodes(&v, cx);
    assert_eq!(n.iter().find(|(id, _)| *id == A_STEP).and_then(|(_, x)| x.label()), Some("Updated on jamess-macbook-air"));
}

#[gpui::test]
fn remove_is_asked_on_the_page(cx: &mut TestAppContext) {
    let (v, fb, _, cx) = shown(cx, 900., with_demo);
    cx.simulate_keystrokes("l backspace");
    assert!(v.read_with(cx, |v, _| v.zone == Zone::Page && v.asking == Some(None)), "on its page, from every machine");
    let n = nodes(&v, cx);
    assert!(n.iter().any(|(id, x)| *id == A_ASK && x.label().is_some_and(|l| l.starts_with("Remove Demo Deck from every machine?"))));
    cx.simulate_keystrokes("u escape");
    assert!(v.read_with(cx, |v, _| v.asking.is_none() && v.zone == Zone::Page), "Esc: no, and still on its page");
    assert!(fb.borrow().agents.changes.is_empty(), "nothing sent, nor by a key under the question");
    cx.simulate_keystrokes("d d enter");
    assert_eq!(fb.borrow().agents.changes, [("demo".to_string(), Change::Remove(None))]);
}

#[gpui::test]
fn add_goes_where_m_says(cx: &mut TestAppContext) {
    let (v, fb, _, cx) = shown(cx, 900., |_| {});
    let first = v.read_with(cx, |v, _| v.shown.online[0].clone());
    point_at(&v, cx, "elevenlabs");
    cx.simulate_keystrokes("m i");
    assert_eq!(fb.borrow().agents.changes, [("elevenlabs".to_string(), Change::Add(Some(vec![first])))]);
}

#[gpui::test]
fn a_member_changes_nothing_and_is_told_why(cx: &mut TestAppContext) {
    let (v, fb, said, cx) = shown(cx, 900., |b| {
        with_demo(b);
        b.workspace.role = next_board::pb::member::Role::ROLE_MEMBER;
    });
    point_at(&v, cx, "demo");
    assert!(button_words(&v, cx).iter().all(|w| w == "Open"), "only its pane");
    assert!(v.read_with(cx, |v, cx| v.lines(cx).contains(&Line::Note(page::MEMBERS.into()))));
    cx.simulate_keystrokes("u");
    assert_eq!(*said.borrow(), [ManagerEvent::Notice(page::MEMBERS.into())]);
    assert!(fb.borrow().agents.changes.is_empty());
}

#[gpui::test]
fn a_refused_change_says_so_in_the_window(cx: &mut TestAppContext) {
    let (v, fb, said, cx) = shown(cx, 900., with_demo);
    fb.borrow_mut().agents.refuse = Some("not now".into());
    point_at(&v, cx, "demo");
    cx.simulate_keystrokes("u");
    assert_eq!(*said.borrow(), [ManagerEvent::Notice("Couldn't update it: not now".into())]);
}

#[gpui::test]
fn loading_failed_empty_and_offline_each_say_so(cx: &mut TestAppContext) {
    let label = |v: &Entity<ManagerView>, cx: &mut VisualTestContext| nodes(v, cx).iter().find(|(id, _)| *id == A_STATE).and_then(|(_, x)| x.label().map(str::to_string));
    let (v, fb, _, cx) = shown(cx, 900., |b| {
        b.extensions.clear();
        b.loads.insert("extensions".into(), ListLoad::Loading);
    });
    assert_eq!(label(&v, cx).as_deref(), Some(LOADING));
    fb.borrow_mut().loads.insert("extensions".into(), ListLoad::Failed { why: "page.limit: 1 to 100".into(), offline: false });
    cx.update(|_, cx| v.update(cx, |v, cx| v.reload(cx)));
    assert_eq!(label(&v, cx).as_deref(), Some("Can't load. page.limit: 1 to 100"));
    // Retry reads them again
    let retry = accesskit::ActionRequest { action: A11yAction::Click, target_tree: accesskit::TreeId::ROOT, target_node: NodeId(A_RETRY), data: None };
    cx.update(|_, cx| v.update(cx, |v, cx| assert!(v.act(&retry, cx))));
    assert_eq!(label(&v, cx), Some(format!("{EMPTY_TITLE}. {EMPTY_NOTE}")));
    // offline with the list here: it stays, under the banner
    fb.borrow_mut().extensions.push(demo());
    fb.borrow_mut().loads.insert("extensions".into(), ListLoad::Failed { why: "connection refused".into(), offline: true });
    cx.update(|_, cx| v.update(cx, |v, cx| v.reload(cx)));
    let n = nodes(&v, cx);
    assert!(n.iter().any(|(id, _)| *id == A_GRID) && n.iter().any(|(id, _)| *id == A_RETRY), "the grid, and Retry over it");
}

#[gpui::test]
fn an_mcp_server_made_here_opens_settings(cx: &mut TestAppContext) {
    let (v, _, said, cx) = shown(cx, 900., |b| {
        b.extensions = vec![serde_json::from_value(json!({"id": "notes", "name": "notes", "kind": "KIND_MCP", "runsIn": "RUNS_IN_NODE", "state": "STATE_READY",
            "mcpServer": {"name": {"id": "notes"}, "transport": "TRANSPORT_HTTP", "url": "https://mcp.example.com"}}))
        .unwrap()];
    });
    cx.simulate_keystrokes("enter");
    assert_eq!(*said.borrow(), [ManagerEvent::OpenSettings]);
    assert_eq!(v.read_with(cx, |v, _| v.zone), Zone::Grid);
}

#[test]
fn monograms() {
    assert_eq!((monogram("Dark Sky", "x"), monogram("Camera", "x"), monogram("", "notes")), ("DS".into(), "C".into(), "N".into()));
}

/// Two in the marketplace: a verified one with a page, and one nobody vouches for.
fn with_market(b: &mut FixtureBoard) {
    b.extensions = vec![demo()];
    let cards = json!([
        {"id": "lantern", "publisher": "acme", "publisher_name": "Acme", "name": "Lantern", "summary": "Lights things", "version": "1.2.0", "tier": "verified", "kind": "process", "kinds": ["pane"]},
        {"id": "kite", "publisher": "someone", "name": "Kite", "summary": "Flies", "version": "0.1.0", "tier": "community", "kind": "mcp"},
        {"id": "demo", "publisher": "acme", "name": "Demo Deck", "summary": "Shows things", "version": "0.10.0", "tier": "official", "kind": "process"}]);
    b.market.cards = mk::cards(&cards);
    let detail = json!({"id": "lantern", "publisher": "acme", "name": "Lantern", "tier": "verified", "kind": "process", "manifest": {"permissions": {"network": true}}});
    b.market.details.insert("acme/lantern".into(), mk::Detail::of(&detail).unwrap());
}

fn press(cx: &mut VisualTestContext, keys: &str) {
    cx.simulate_keystrokes(keys);
    cx.run_until_parked();
}

#[gpui::test]
fn all_and_the_kinds_show_the_marketplace_after_whats_here(cx: &mut TestAppContext) {
    let (v, fb, _, cx) = shown(cx, 900., with_market);
    let ids = |v: &Entity<ManagerView>, cx: &mut VisualTestContext| -> Vec<String> { cx.update(|_, cx| v.read(cx).cards(cx).into_iter().map(|e| e.id).collect()) };
    assert_eq!(ids(&v, cx), ["demo", "acme/lantern", "someone/kite"], "the one that's here once, as it is here");
    assert!(card_words(&v, cx)[2].starts_with("Kite, MCP server · 0.1.0 · someone"), "{:?}", card_words(&v, cx));
    let pick = |v: &Entity<ManagerView>, cx: &mut VisualTestContext, f: Filter| cx.update(|_, cx| v.update(cx, |v, cx| v.set_filter(f, cx)));
    pick(&v, cx, Filter::Installed);
    assert_eq!(ids(&v, cx), ["demo"], "this workspace's alone");
    let mcp = words::KINDS.iter().position(|k| k.0 == "mcp").unwrap();
    assert!(v.read_with(cx, |v, _| v.filters().contains(&Filter::Kind(mcp))), "a kind only the marketplace has");
    pick(&v, cx, Filter::Kind(mcp));
    assert_eq!(ids(&v, cx), ["someone/kite"]);
    assert_eq!(v.read_with(cx, |v, _| v.query.clone()), Query { words: String::new(), kind: Some("mcp") });
    // the words, once they settle
    pick(&v, cx, Filter::All);
    cx.simulate_keystrokes("/");
    cx.simulate_input("light");
    assert_eq!(ids(&v, cx), ["acme/lantern"], "what's shown narrows at once");
    assert_eq!(v.read_with(cx, |v, _| v.query.words.clone()), "", "not asked yet");
    cx.executor().advance_clock(SETTLE);
    cx.run_until_parked();
    assert_eq!(v.read_with(cx, |v, _| v.query.words.clone()), "light");
    // the index can't be asked: what's here stays, with why and Retry; more pages
    press(cx, "escape escape");
    fb.borrow_mut().market.load = Some(ListLoad::Failed { why: mk::UNREACHABLE.into(), offline: true });
    cx.update(|_, cx| v.update(cx, |v, cx| v.reload(cx)));
    assert_eq!(v.read_with(cx, |v, _| v.market_line()), (mk::UNREACHABLE.to_string(), Some("Retry")));
    assert!(nodes(&v, cx).iter().any(|(id, x)| *id == A_MARKET && x.label() == Some(mk::UNREACHABLE)));
    fb.borrow_mut().market.more = true;
    press(cx, "b");
    assert_eq!((fb.borrow().market.retried, v.read_with(cx, |v, _| v.market_line().1)), (1, Some(MORE)), "b asks again");
    press(cx, "shift-g l");
    assert_eq!(fb.borrow().market.asked_more, 1, "the keys on the last row bring the next page");
}

#[gpui::test]
fn a_verified_one_installs_at_once_and_is_the_workspaces_from_then(cx: &mut TestAppContext) {
    let (v, fb, _, cx) = shown(cx, 900., with_market);
    point_at(&v, cx, "acme/lantern");
    let said = nodes(&v, cx);
    assert!(said.iter().any(|(id, x)| *id == A_NAME && x.label().is_some_and(|l| l.starts_with("Lantern, Extension · 1.2.0 · ✓ Verified · Acme"))));
    let lines = v.read_with(cx, |v, cx| v.lines(cx));
    assert!(lines.contains(&Line::Heading(page::CAN)) && lines.iter().any(|l| matches!(l, Line::Row { title, .. } if title == "Uses the network")), "before it's installed");
    assert_eq!((button_words(&v, cx), v.read_with(cx, |v, _| v.listing())), (vec!["Install on Every Machine".to_string()], Some("acme/lantern".into())));
    press(cx, "enter");
    assert_eq!(fb.borrow().market.added, [("acme/lantern".to_string(), None, false)]);
    assert!(button_words(&v, cx).is_empty(), "its button waits");
    assert!(nodes(&v, cx).iter().any(|(id, x)| *id == A_STEP && x.label() == Some("Adding to every machine: waiting for the machines…")));
    // in the workspace's list: the same page is the workspace's own
    let here = json!({"id": "lantern", "name": "Lantern", "version": "1.2.0", "kind": "KIND_EXTENSION", "source": {"repo": "acme/pointman-lantern"}});
    fb.borrow_mut().extensions.push(serde_json::from_value(here).unwrap());
    cx.update(|_, cx| v.update(cx, |v, cx| v.reload(cx)));
    assert_eq!((at(&v, cx).as_deref(), v.read_with(cx, |v, _| v.zone)), (Some("lantern"), Zone::Page));
}

#[gpui::test]
fn an_unverified_one_is_asked_about_on_its_page(cx: &mut TestAppContext) {
    let (v, fb, _, cx) = shown(cx, 900., with_market);
    point_at(&v, cx, "someone/kite");
    assert!(v.read_with(cx, |v, cx| v.lines(cx).contains(&Line::Note(mk::UNVERIFIED_NOTE.into()))));
    press(cx, "i");
    assert!(nodes(&v, cx).iter().any(|(id, x)| *id == A_ASK && x.label().is_some_and(|l| l.starts_with("Install Kite? someone on GitHub isn't a publisher Pointman has verified"))));
    press(cx, "escape");
    assert!(v.read_with(cx, |v, _| v.warning.is_none() && v.zone == Zone::Page) && fb.borrow().market.added.is_empty(), "Esc: no");
    press(cx, "i");
    press(cx, "enter");
    assert_eq!(fb.borrow().market.added, [("someone/kite".to_string(), None, true)], "Return: confirmed");
    // core wants it confirmed where the index didn't: the next Install asks
    fb.borrow_mut().agents.changing.insert(
        "lantern".into(),
        words::Changing { change: Change::Add(None), since: next_board::unix_now(), taken: false, refused: Some(mk::UNVERIFIED.into()) },
    );
    point_at(&v, cx, "acme/lantern");
    press(cx, "i");
    assert!(v.read_with(cx, |v, _| v.warning.is_some()));
    // a page that isn't there says so
    cx.update(|_, cx| v.update(cx, |v, cx| assert!(v.point_at("nobody/nothing", cx))));
    assert!(nodes(&v, cx).iter().any(|(id, _)| *id == A_BACK));
    press(cx, "escape");
    assert_eq!(v.read_with(cx, |v, _| v.zone), Zone::Grid);
}
