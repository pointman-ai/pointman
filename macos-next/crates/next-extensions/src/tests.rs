use std::cell::RefCell;

use gpui::{TestAppContext, VisualTestContext};
use next_board::FixtureBoard;
use serde_json::json;

use super::*;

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
    cx.update(|cx| next_theme::install(cx, "night"));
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

fn button_words(v: &Entity<ManagerView>, cx: &mut VisualTestContext) -> Vec<String> {
    v.read_with(cx, |v, _| v.buttons().into_iter().map(|b| b.words).collect())
}

#[gpui::test]
fn whats_installed_what_needs_you_first_then_whats_not_added(cx: &mut TestAppContext) {
    let (v, _, _, cx) = shown(cx, 500., with_demo);
    let n = nodes(&v, cx);
    let rows: Vec<String> = n.iter().filter(|(id, _)| (A_ROW0..A_LINE0).contains(id)).map(|(_, x)| x.label().unwrap_or_default().to_string()).collect();
    assert!(rows[0].starts_with("DaVinci Resolve, 0.12.0, Not working on mac-m4"), "{rows:?}");
    assert!(rows[1].starts_with("Demo Deck, 0.9.0, Not working on jamess-macbook-air, update to 0.10.0"), "the oldest machine's version: {rows:?}");
    assert!(rows.last().unwrap().starts_with("ElevenLabs"), "not added, last: {rows:?}");
    assert!(n.iter().all(|(id, _)| (A_ROOT..A_END).contains(id)), "its own ids only");
    assert!(!n.iter().any(|(id, _)| *id == A_PAGE), "narrow: the list alone");
}

#[gpui::test]
fn keys_move_through_the_list_and_into_a_page_and_back(cx: &mut TestAppContext) {
    let (v, _, said, cx) = shown(cx, 500., with_demo);
    assert_eq!(at(&v, cx).as_deref(), Some("resolve"), "on the first");
    cx.simulate_keystrokes("j");
    assert_eq!(at(&v, cx).as_deref(), Some("demo"));
    cx.simulate_keystrokes("k k");
    assert_eq!(at(&v, cx).as_deref(), Some("resolve"), "stays at the top");
    cx.simulate_keystrokes("shift-g g g j enter");
    assert!(v.read_with(cx, |v, _| v.on_page), "its page");
    let n = nodes(&v, cx);
    assert!(n.iter().any(|(id, x)| *id == A_NAME && x.label().is_some_and(|l| l.starts_with("Demo Deck, Extension · 0.9.0, Shows things"))), "{n:?}");
    assert!(!n.iter().any(|(id, _)| *id == A_LIST), "narrow: in the list's place");
    cx.simulate_keystrokes("j j");
    assert_eq!(v.read_with(cx, |v, _| v.button), 2, "through its buttons");
    cx.simulate_keystrokes("escape");
    assert!(!v.read_with(cx, |v, _| v.on_page), "back to the list");
    assert_eq!(at(&v, cx).as_deref(), Some("demo"), "on its row");
    cx.simulate_keystrokes("h");
    assert_eq!(*said.borrow(), [ManagerEvent::Left], "from the list, to the sidebar");
}

#[gpui::test]
fn wide_the_page_of_the_row_shows_beside_the_list(cx: &mut TestAppContext) {
    let (v, _, _, cx) = shown(cx, 1000., with_demo);
    let n = nodes(&v, cx);
    assert!(n.iter().any(|(id, _)| *id == A_LIST) && n.iter().any(|(id, _)| *id == A_PAGE), "both");
    assert!(!n.iter().any(|(id, _)| *id == A_BACK), "nothing to go back from");
    cx.simulate_keystrokes("j");
    let n = nodes(&v, cx);
    assert!(n.iter().any(|(id, x)| *id == A_PAGE && x.label() == Some("Demo Deck")), "follows the row");
}

#[gpui::test]
fn the_page_says_each_machine_and_opens_its_panes(cx: &mut TestAppContext) {
    let (v, _, said, cx) = shown(cx, 500., with_demo);
    point_at(&v, cx, "demo");
    let rows: Vec<(String, String, bool)> = v.read_with(cx, |v, _| {
        v.lines().into_iter().filter_map(|l| if let Line::Row { title, detail, alert, .. } = l { Some((title, detail, alert)) } else { None }).collect()
    });
    let row = |t: &str| rows.iter().find(|r| r.0 == t).map(|r| (r.1.as_str(), r.2));
    assert_eq!(row("mac-m4"), Some(("0.10.0 · running", false)));
    assert_eq!(row("jamess-macbook-air").map(|r| (r.0.starts_with("0.9.0 · not working"), r.1)), Some((true, true)), "{rows:?}");
    assert_eq!(row("Card"), Some(("Opens from a link and a command", false)));
    assert_eq!(row("demo.show"), Some(("Show it", false)));
    let words = button_words(&v, cx);
    assert_eq!(words[0], "Update to 0.10.0");
    let open = words.iter().position(|w| w == "Open").expect("Deck opens by hand");
    cx.update(|_, cx| v.update(cx, |v, _| v.button = open));
    cx.simulate_keystrokes("enter");
    let spec = json!({"extension": "demo", "open": "deck", "target": {}});
    assert_eq!(*said.borrow(), [ManagerEvent::OpenPane(spec.as_object().unwrap().clone())]);
}

#[gpui::test]
fn update_goes_at_once_and_its_buttons_wait(cx: &mut TestAppContext) {
    let (v, fb, _, cx) = shown(cx, 500., with_demo);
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
    let (v, fb, _, cx) = shown(cx, 500., with_demo);
    cx.simulate_keystrokes("j backspace");
    assert!(v.read_with(cx, |v, _| v.on_page && v.asking == Some(None)), "on its page, from every machine");
    let n = nodes(&v, cx);
    assert!(n.iter().any(|(id, x)| *id == A_ASK && x.label().is_some_and(|l| l.starts_with("Remove Demo Deck from every machine?"))));
    cx.simulate_keystrokes("u escape");
    assert!(v.read_with(cx, |v, _| v.asking.is_none() && v.on_page), "Esc: no, and still on its page");
    assert!(fb.borrow().agents.changes.is_empty(), "nothing sent, nor by a key under the question");
    cx.simulate_keystrokes("d d enter");
    assert_eq!(fb.borrow().agents.changes, [("demo".to_string(), Change::Remove(None))]);
}

#[gpui::test]
fn add_goes_where_m_says(cx: &mut TestAppContext) {
    let (v, fb, _, cx) = shown(cx, 500., |_| {});
    let first = v.read_with(cx, |v, _| v.shown.online[0].clone());
    point_at(&v, cx, "elevenlabs");
    cx.simulate_keystrokes("m i");
    assert_eq!(fb.borrow().agents.changes, [("elevenlabs".to_string(), Change::Add(Some(vec![first])))]);
}

#[gpui::test]
fn a_member_changes_nothing_and_is_told_why(cx: &mut TestAppContext) {
    let (v, fb, said, cx) = shown(cx, 500., |b| {
        with_demo(b);
        b.workspace.role = next_board::pb::member::Role::ROLE_MEMBER;
    });
    point_at(&v, cx, "demo");
    assert!(button_words(&v, cx).iter().all(|w| w == "Open"), "only its pane");
    assert!(v.read_with(cx, |v, _| v.lines().contains(&Line::Note(page::MEMBERS))));
    cx.simulate_keystrokes("u");
    assert_eq!(*said.borrow(), [ManagerEvent::Notice(page::MEMBERS.into())]);
    assert!(fb.borrow().agents.changes.is_empty());
}

#[gpui::test]
fn a_refused_change_says_so_in_the_window(cx: &mut TestAppContext) {
    let (v, fb, said, cx) = shown(cx, 500., with_demo);
    fb.borrow_mut().agents.refuse = Some("not now".into());
    point_at(&v, cx, "demo");
    cx.simulate_keystrokes("u");
    assert_eq!(*said.borrow(), [ManagerEvent::Notice("Couldn't update it: not now".into())]);
}

#[gpui::test]
fn loading_failed_empty_and_offline_each_say_so(cx: &mut TestAppContext) {
    let label = |v: &Entity<ManagerView>, cx: &mut VisualTestContext| nodes(v, cx).iter().find(|(id, _)| *id == A_STATE).and_then(|(_, x)| x.label().map(str::to_string));
    let (v, fb, _, cx) = shown(cx, 500., |b| {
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
    assert!(n.iter().any(|(id, _)| *id == A_LIST) && n.iter().any(|(id, _)| *id == A_RETRY), "the list, and Retry over it");
}

#[gpui::test]
fn an_mcp_server_made_here_opens_settings(cx: &mut TestAppContext) {
    let (v, _, said, cx) = shown(cx, 500., |b| {
        b.extensions = vec![serde_json::from_value(json!({"id": "notes", "name": "notes", "kind": "KIND_MCP", "runsIn": "RUNS_IN_NODE", "state": "STATE_READY",
            "mcpServer": {"name": {"id": "notes"}, "transport": "TRANSPORT_HTTP", "url": "https://mcp.example.com"}}))
        .unwrap()];
    });
    cx.simulate_keystrokes("enter");
    assert_eq!(*said.borrow(), [ManagerEvent::OpenSettings]);
    assert!(!v.read_with(cx, |v, _| v.on_page));
}

#[test]
fn monograms() {
    assert_eq!((monogram("Dark Sky", "x"), monogram("Camera", "x"), monogram("", "notes")), ("DS".into(), "C".into(), "N".into()));
}
