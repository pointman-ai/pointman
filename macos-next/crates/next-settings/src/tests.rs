use super::*;
use gpui::TestAppContext;

fn open(cx: &mut TestAppContext, name: &str, text: &str) -> (Entity<SettingsView>, PathBuf) {
    let file = scratch_file(name);
    ensure(&file);
    std::fs::write(&file, text).unwrap();
    cx.update(|cx| next_theme::install(cx, "night"));
    let f = file.clone();
    let v = cx.update(|cx| view_with(next_board::fixture(), f, cx));
    (v, file)
}

fn stop_of(v: &SettingsView, id: &str) -> usize {
    v.rows().iter().position(|r| r.id.as_deref() == Some(id)).unwrap_or_else(|| panic!("no {id}"))
}

#[gpui::test]
fn it_opens_on_the_account_with_the_keys_in_the_sidebar(cx: &mut TestAppContext) {
    let (v, _) = open(cx, "opens", "");
    v.read_with(cx, |v, _| {
        assert_eq!(v.page(), Page::Account);
        assert_eq!(v.side(), Side::Pages);
        assert!(matches!(&v.rows()[0].kind, Kind::Card { title, .. } if title == "James Briggs"));
    });
}

#[gpui::test]
fn the_keys_go_through_pages_and_into_one(cx: &mut TestAppContext) {
    let (v, _) = open(cx, "pages", "");
    v.update(cx, |v, cx| {
        v.step_page(1, cx);
        assert_eq!(v.page(), Page::General);
        v.step_page(-2, cx);
        assert_eq!(v.page(), Page::Advanced, "round at the ends");
        v.show(Page::General, cx);
        v.enter_page(cx);
        assert_eq!(v.side(), Side::Page);
        assert_eq!(v.stop_id(), Some("general.links"), "the Mac's first: Open web links in");
        v.move_stop(1, cx);
        assert_eq!(v.stop_id(), Some("general.today"), "then Today's sections, as the Mac's");
        v.move_stop(1, cx);
        assert_eq!(v.stop_id(), Some("general.zoom"), "then Zoom, in the same first section (SettingsPageContent.swift:190-197)");
        v.move_stop(1, cx);
        assert_eq!(v.stop_id(), Some("general.notifications"));
        v.move_stop(1, cx);
        assert_eq!(v.stop_id(), Some("general.share-panes"));
        // Vim keys are on Keys, as the Mac's (its Reply box section)
        v.move_stop(1, cx);
        assert_eq!(v.stop_id(), Some("general.share-panes"), "the last stays");
        v.back(cx);
        assert_eq!(v.side(), Side::Pages);
        assert_eq!(v.stop_id(), None);
    });
}

#[gpui::test]
fn notifications_zoom_and_theme_go_to_the_file(cx: &mut TestAppContext) {
    let (v, file) = open(cx, "write", "# yours\nzoom = 1\n");
    v.update(cx, |v, cx| {
        v.show(Page::General, cx);
        v.enter_page(cx);
        v.activate(None, cx);
        assert_eq!(v.settings().notifications, "all", "Open web links in is a choice: Return there changes nothing (←→ do)");
        v.move_stop(1, cx);
        v.activate(None, cx);
        assert!(v.editing().is_some() && v.settings().notifications == "all", "Return on Today's sections opens its editor, nothing else");
        v.edit_cancel(cx);
        v.move_stop(2, cx);
        assert!(v.change(1, cx));
        assert_eq!(v.settings().notifications, "mentions", "past Zoom, Notify me about: → its next level (MB-1122)");
        v.move_stop(-1, cx);
        assert_eq!(v.stop_id(), Some("general.zoom"), "Zoom, in the first section with the links, as the Mac's");
        assert!(v.change(1, cx));
        assert_eq!(v.settings().zoom, 1.125);
        v.show(Page::Appearance, cx);
        v.enter_page(cx);
        v.set_theme("day", cx);
    });
    let s = Settings::load_from(&file);
    assert_eq!(s.notifications, "mentions");
    assert_eq!(s.zoom, 1.125);
    assert_eq!(s.theme, "day");
    assert!(std::fs::read_to_string(&file).unwrap().contains("# yours"));
    cx.update(|cx| assert_eq!(palette(cx).id, "day"));
}

#[gpui::test]
fn the_vim_keys_switch_goes_to_the_file_and_keeps_the_rest(cx: &mut TestAppContext) {
    let (v, file) = open(cx, "vim", "# yours\nzoom = 1.5\n[keys]\ngo.inbox = [\"opt+cmd+9\"]\n");
    v.update(cx, |v, cx| {
        v.show(Page::Keys, cx);
        v.enter_page(cx);
        while v.stop_id() != Some("keys.vim") {
            v.move_stop(1, cx);
        }
        assert!(matches!(v.rows()[v.stop.unwrap()].kind, Kind::Toggle { on: false, .. }), "off unless turned on");
        v.activate(None, cx);
        assert!(v.settings().vim);
        assert_eq!(v.settings().notifications, "all", "only its own switch");
        // your keys are core's now (VEL-108): an old [keys] in the file isn't read
        assert_eq!(v.keys.keys("go.inbox"), v.keys.action("go.inbox").unwrap().defaults);
    });
    let s = Settings::load_from(&file);
    assert!(s.vim);
    assert_eq!(s.zoom, 1.5);
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(text.contains("# yours") && text.contains("go.inbox"), "the rest kept as you wrote it");
    v.update(cx, |v, cx| v.activate(None, cx));
    assert!(!Settings::load_from(&file).vim, "and off again");
    v.update(cx, |v, cx| {
        v.set_query("vim", cx);
        assert_eq!(v.hits()[0], "keys.vim", "a search finds it");
    });
}

#[gpui::test]
fn a_recorded_key_is_saved_in_core_and_a_clash_is_not(cx: &mut TestAppContext) {
    let (v, file) = open(cx, "keys", "");
    let yours = |v: &Entity<SettingsView>, cx: &mut TestAppContext| v.read_with(cx, |v, _| v.board.borrow().your_keys());
    let ks = |s: &str| Keystroke::parse(s).unwrap();
    v.update(cx, |v, cx| {
        v.show(Page::Keys, cx);
        let ix = v.rows().iter().position(|r| matches!(&r.kind, Kind::Key { action, .. } if action == "go.inbox")).unwrap();
        v.select(ix, cx);
        v.activate(None, cx);
        assert_eq!(v.recording(), Some("go.inbox"));
        // a window action's key needs ⌃, ⌥ or ⌘: a plain letter is turned down, and it keeps recording
        v.press(&ks("i"), cx);
        assert_eq!(v.recording(), Some("go.inbox"));
        v.press(&ks("ctrl-alt-cmd-i"), cx);
        v.finish(cx);
        assert_eq!(v.recording(), None);
    });
    assert_eq!(yours(&v, cx)["app.keys.go.inbox"], vec!["ctrl+opt+cmd+i"], "app.keys.go.inbox in core, as the Swift app's");
    assert!(!std::fs::read_to_string(&file).unwrap().contains("go.inbox"), "not in this Mac's file");
    v.update(cx, |v, cx| {
        // the key another action has: not saved, and it says why
        let other = v.keys.keys("go.inbox")[0].text();
        v.set_keys("view.sidebar", Some(vec![other]), cx);
        assert!(v.problem("view.sidebar").unwrap().contains("a key does one thing"), "{:?}", v.problem("view.sidebar"));
        // none, then its own again
        v.set_keys("go.inbox", Some(vec![]), cx);
        assert_eq!(v.keys.keys("go.inbox"), vec![]);
        v.set_keys("go.inbox", None, cx);
        assert_eq!(v.keys.keys("go.inbox"), v.keys.action("go.inbox").unwrap().defaults);
    });
    let mine = yours(&v, cx);
    assert!(!mine.contains_key("app.keys.view.sidebar") && !mine.contains_key("app.keys.go.inbox"), "{mine:?}");
}

#[gpui::test]
fn a_key_changed_on_another_device_shows_here(cx: &mut TestAppContext) {
    let (v, _) = open(cx, "keys-elsewhere", "");
    v.update(cx, |v, cx| {
        // core's config.updated, read again: the board has it
        v.board.borrow_mut().set_config(vec![("app.keys.go.inbox".into(), serde_json::json!(["ctrl+cmd+9"]))]).unwrap();
        v.reload(cx);
        assert_eq!(v.keys.label("go.inbox"), "⌃⌘9");
        v.show(Page::Keys, cx);
        let shown = v.rows().iter().find_map(|r| match &r.kind {
            Kind::Key { action, keys, .. } if action == "go.inbox" => Some(keys.clone()),
            _ => None,
        });
        assert_eq!(shown, Some(vec!["⌃⌘9".to_string()]));
    });
}

#[gpui::test]
fn esc_stops_recording(cx: &mut TestAppContext) {
    let (v, _) = open(cx, "esc", "");
    v.update(cx, |v, cx| {
        v.record("go.inbox".into(), false, None, cx);
        v.press(&Keystroke::parse("escape").unwrap(), cx);
        assert_eq!(v.recording(), None);
    });
}

#[gpui::test]
fn search_lands_on_its_row(cx: &mut TestAppContext) {
    let (v, _) = open(cx, "search", "");
    v.update(cx, |v, cx| {
        v.set_query("dark", cx);
        assert_eq!(v.hits()[0], "appearance.theme");
        let item = pages::search("awake")[0];
        v.go(item, cx);
        assert_eq!(v.page(), Page::Machines);
        assert_eq!(v.side(), Side::Page);
        assert_eq!(v.stop_id(), Some("machines.list"));
        assert!(v.hits().is_empty(), "the search is cleared");
    });
}

#[gpui::test]
fn the_tree_clicks_and_sets_values(cx: &mut TestAppContext) {
    let (v, file) = open(cx, "a11y", "");
    let req = |id: u64, action: A11yAction, value: Option<&str>| accesskit::ActionRequest {
        action,
        target_tree: accesskit::TreeId::ROOT,
        target_node: NodeId(id),
        data: value.map(|s| ActionData::Value(s.into())),
    };
    v.update(cx, |v, cx| {
        assert!(v.act(&req(A_PAGE0 + 1, A11yAction::Click, None), cx));
        assert_eq!(v.page(), Page::General);
        // Notify me about is its third choice: its options' ids are the third hundred (MB-1122)
        assert!(v.act(&req(A_OPTION0 + 200 + 2, A11yAction::Click, None), cx));
        assert_eq!(v.settings().notifications, "decisions");
        // Zoom is General's second choice (Open web links in is its first): its options' ids are the second hundred
        assert!(v.act(&req(A_OPTION0 + 100 + 10, A11yAction::Click, None), cx));
        assert_eq!(v.settings().zoom, 2.0);
        v.show(Page::Keys, cx);
        let ix = v.rows().iter().position(|r| matches!(&r.kind, Kind::Key { action, .. } if action == "go.inbox")).unwrap();
        assert!(v.act(&req(A_ROW0 + ix as u64, A11yAction::SetValue, Some("opt+cmd+9")), cx));
        assert!(v.act(&req(A_SEARCH, A11yAction::SetValue, Some("zoom")), cx));
        assert_eq!(v.hits()[0], "general.zoom");
        assert!(!v.act(&req(42, A11yAction::Click, None), cx), "not ours");
    });
    assert_eq!(v.read_with(cx, |v, _| v.board.borrow().your_keys())["app.keys.go.inbox"], vec!["opt+cmd+9"]);
    assert_eq!(Settings::load_from(&file).zoom, 2.0);
}

#[test]
fn its_actions_are_named_and_clash_with_none() {
    let mut k = Keys::builtin();
    let added = k.register(actions());
    assert_eq!(added, vec!["settings.open"]);
    assert!(k.clash(&HashMap::new()).is_none(), "{:?}", k.clash(&HashMap::new()));
}

/// the view as a test window's root, with the keys the app binds
struct Host(Entity<SettingsView>);
impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        gpui::div().size_full().child(self.0.clone())
    }
}

#[gpui::test]
fn esc_in_the_search_clears_it_then_gives_the_keys_back(cx: &mut TestAppContext) {
    let file = scratch_file("esc-search");
    ensure(&file);
    std::fs::write(&file, "").unwrap();
    cx.update(|cx| {
        next_theme::install(cx, "night");
        next_ui::text_input::bind_keys(cx);
    });
    let (host, cx) = cx.add_window_view(|_, cx| Host(view_with(next_board::fixture(), file.clone(), cx)));
    let v = host.read_with(cx, |h, _| h.0.clone());
    cx.update(|window, cx| v.update(cx, |v, cx| v.focus_search(window, cx)));
    cx.simulate_input("dark");
    v.read_with(cx, |v, cx| {
        assert_eq!(v.side(), Side::Search);
        assert_eq!(v.query(cx), "dark");
        assert!(!v.hits().is_empty());
    });
    // Esc with text: clears it, and the keys stay in the field
    cx.simulate_keystrokes("escape");
    v.read_with(cx, |v, cx| {
        assert_eq!(v.query(cx), "");
        assert_eq!(v.side(), Side::Search);
    });
    // Esc on an empty field: the keys go back to the pages
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    v.read_with(cx, |v, _| {
        assert_eq!(v.side(), Side::Pages);
    });
    cx.update(|window, cx| assert!(v.read(cx).focus.is_focused(window), "the list has the keys"));
}

#[gpui::test]
fn the_trees_focus_is_the_search_while_it_has_the_keys(cx: &mut TestAppContext) {
    let file = scratch_file("tree-focus");
    ensure(&file);
    std::fs::write(&file, "").unwrap();
    cx.update(|cx| {
        next_theme::install(cx, "night");
        next_ui::text_input::bind_keys(cx);
    });
    let (host, cx) = cx.add_window_view(|_, cx| Host(view_with(next_board::fixture(), file.clone(), cx)));
    let v = host.read_with(cx, |h, _| h.0.clone());
    cx.update(|window, cx| {
        next_ui::a11y::attach_untethered(window, cx, "test");
        next_ui::a11y::add_screen(cx, &v);
        v.update(cx, |v, cx| v.focus_search(window, cx));
        window.draw(cx).clear();
        assert_eq!(next_ui::a11y::focused(cx, window), NodeId(A_SEARCH));
    });
}

// ---- the rows ported in VEL-47: one GPUI test each, through the window's accessibility tree

use gpui::VisualTestContext;
use next_board::{
    Board, Channel, Counts, DeviceState, FixtureBoard, Group, Pane, Post, Project, SharedBoard, Task, Thread,
};

/// The view as a test window's root, drawn once.
fn windowed<'a>(cx: &'a mut TestAppContext, name: &str, board: SharedBoard) -> (Entity<SettingsView>, &'a mut VisualTestContext) {
    let file = scratch_file(name);
    ensure(&file);
    std::fs::write(&file, "").unwrap();
    cx.update(|cx| {
        next_theme::install(cx, "night");
        next_ui::text_input::bind_keys(cx);
    });
    let (host, cx) = cx.add_window_view(|_, cx| Host(view_with(board, file.clone(), cx)));
    let v = host.read_with(cx, |h, _| h.0.clone());
    cx.run_until_parked();
    (v, cx)
}

/// As `windowed`, with the window `size` from its first frame, as the app's opens. `add_window_view` draws it at the
/// test display's 1920 × 1080 first, and a list whose rest fits under its top there moves its top up to fill the
/// window; a resize after keeps that top, so what was at the top can end up under a smaller window's fold.
fn windowed_at<'a>(
    cx: &'a mut TestAppContext,
    name: &str,
    board: SharedBoard,
    size: gpui::Size<gpui::Pixels>,
) -> (Entity<SettingsView>, &'a mut VisualTestContext) {
    let file = scratch_file(name);
    ensure(&file);
    std::fs::write(&file, "").unwrap();
    cx.update(|cx| {
        next_theme::install(cx, "night");
        next_ui::text_input::bind_keys(cx);
    });
    let bounds = gpui::Bounds::new(gpui::point(gpui::px(0.), gpui::px(0.)), size);
    let options = gpui::WindowOptions { window_bounds: Some(gpui::WindowBounds::Windowed(bounds)), ..Default::default() };
    let window = cx.update(|cx| cx.open_window(options, |_, cx| cx.new(|cx| Host(view_with(board, file.clone(), cx))))).unwrap();
    let host = window.root(cx).unwrap();
    let cx = VisualTestContext::from_window(window.into(), cx).into_mut();
    cx.run_until_parked();
    let v = host.read_with(cx, |h, _| h.0.clone());
    (v, cx)
}

/// A row's node in the accessibility tree once its page is shown and the keys are on it (so it's drawn): its role
/// and its label.
fn row_node(v: &Entity<SettingsView>, cx: &mut VisualTestContext, page: Page, id: &str) -> (Role, String) {
    v.update(cx, |v, cx| {
        if v.page() != page {
            v.show(page, cx);
        }
        let ix = stop_of(v, id);
        v.select(ix, cx);
    });
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear());
    let ix = v.read_with(cx, |v, _| stop_of(v, id));
    let f = cx.update(|_, cx| v.read(cx).fragment(cx));
    let (_, n) = f.nodes.iter().find(|(n, _)| n.0 == A_ROW0 + ix as u64).unwrap_or_else(|| panic!("{id} isn't in the tree"));
    assert!(f.focus == Some(NodeId(A_ROW0 + ix as u64)), "{id} has the tree's focus");
    (n.role(), n.label().unwrap_or_default().to_string())
}

/// A board as a live one behaves: the fixture's, with what core answers later (Traces kept for), this Mac's device,
/// the terminals this app holds, and a version that goes up when any of it changes.
struct Later {
    fixture: FixtureBoard,
    version: u64,
    days: Option<i32>,
    device: Option<DeviceState>,
    held: Vec<String>,
}

impl Later {
    fn new() -> std::rc::Rc<std::cell::RefCell<Later>> {
        std::rc::Rc::new(std::cell::RefCell::new(Later { fixture: FixtureBoard::new(), version: 1, days: None, device: None, held: vec![] }))
    }
}

impl Board for Later {
    fn me(&self) -> String { self.fixture.me() }
    fn counts(&self) -> Counts { self.fixture.counts() }
    fn projects(&self) -> Vec<Project> { self.fixture.projects() }
    fn channels(&self) -> Vec<Channel> { self.fixture.channels() }
    fn groups(&self) -> Vec<Group> { self.fixture.groups() }
    fn inbox(&self) -> Vec<Thread> { self.fixture.inbox() }
    fn needs_you(&self) -> Vec<Thread> { self.fixture.needs_you() }
    fn tasks(&self, p: &str) -> Vec<Task> { self.fixture.tasks(p) }
    fn panes(&self) -> Vec<Pane> { self.fixture.panes() }
    fn posts(&self, t: &str) -> Vec<Post> { self.fixture.posts(t) }
    fn reply(&mut self, t: &str, text: &str) -> Option<Post> { self.fixture.reply(t, text) }
    fn read(&mut self, t: &str) { self.fixture.read(t) }
    fn version(&self) -> u64 { self.version }
    fn nodes(&self) -> Vec<next_board::Node> { self.fixture.nodes() }
    fn terminals(&self) -> Vec<next_board::Terminal> { self.fixture.terminals() }
    fn device_state(&self) -> Option<DeviceState> { self.device.clone() }
    fn holds_terminal(&self, id: &str) -> bool { self.held.iter().any(|h| h == id) }
    fn trace_days(&self) -> Option<i32> { self.days }
    fn secrets(&self) -> Vec<next_board::pb::Secret> { self.fixture.secrets() }
}

/// The fixture as itself (for what it's asked of core) and as the view's board.
fn shared(f: FixtureBoard) -> (std::rc::Rc<std::cell::RefCell<FixtureBoard>>, SharedBoard) {
    let f = std::rc::Rc::new(std::cell::RefCell::new(f));
    let shared: SharedBoard = f.clone();
    (f, shared)
}

/// The radio buttons of the choice the keys are on, as (label, picked).
fn options(v: &Entity<SettingsView>, cx: &mut VisualTestContext) -> Vec<(String, bool)> {
    let ix = v.read_with(cx, |v, _| v.stop.unwrap());
    let f = cx.update(|_, cx| v.read(cx).fragment(cx));
    let row = f.nodes.iter().find(|(id, _)| id.0 == A_ROW0 + ix as u64).map(|(_, n)| n.children().to_vec()).unwrap_or_default();
    row.iter()
        .filter_map(|c| f.nodes.iter().find(|(id, _)| id == c))
        .map(|(_, n)| (n.label().unwrap_or_default().to_string(), n.toggled() == Some(Toggled::True)))
        .collect()
}

/// The line under the page.
fn status(v: &Entity<SettingsView>, cx: &mut VisualTestContext) -> Option<String> {
    v.read_with(cx, |v, _| v.status().map(str::to_string))
}

#[gpui::test]
fn open_web_links_in_changes_by_keys_and_goes_to_the_board(cx: &mut TestAppContext) {
    let (fixture, board) = shared(FixtureBoard::new());
    let (v, cx) = windowed(cx, "links", board.clone());
    let (role, label) = row_node(&v, cx, Page::General, "general.links");
    assert_eq!((role, label.as_str()), (Role::RadioGroup, "Open web links in"), "a choice, as the Mac's picker");
    assert_eq!(options(&v, cx), [("A pane beside the channel".into(), true), ("Your browser".into(), false)], "app.toml's default");
    // → your browser, at once; → again goes round, as the Mac's stop
    press(cx, "right");
    assert_eq!(board.borrow().links_open(), next_board::LinksOpen::Browser);
    assert_eq!(options(&v, cx)[1], ("Your browser".into(), true));
    press(cx, "right");
    assert_eq!(board.borrow().links_open(), next_board::LinksOpen::Pane, "round to the first");
    press(cx, "left");
    assert_eq!(fixture.borrow().acts(), [
        r#"UpdateConfig app.links.open="browser""#, r#"UpdateConfig app.links.open="pane""#, r#"UpdateConfig app.links.open="browser""#,
    ]);
    // the tree's click on a picked one sends nothing
    let click = |id: u64| accesskit::ActionRequest { action: A11yAction::Click, target_node: NodeId(id), target_tree: accesskit::TreeId::ROOT, data: None };
    v.update(cx, |v, cx| assert!(v.act(&click(A_OPTION0 + 1), cx)));
    assert_eq!(fixture.borrow().acts().len(), 3);
    v.update(cx, |v, cx| assert!(v.act(&click(A_OPTION0), cx)));
    assert_eq!(board.borrow().links_open(), next_board::LinksOpen::Pane);
    // search finds it, and lands on it
    v.update(cx, |v, cx| {
        v.set_query("browser", cx);
        assert_eq!(v.hits(), vec!["general.links"]);
        v.go(pages::search("browser")[0], cx);
        assert_eq!(v.stop_id(), Some("general.links"));
    });
}

#[gpui::test]
fn a_setting_core_turns_down_goes_back_and_says_why(cx: &mut TestAppContext) {
    let (fixture, board) = shared(FixtureBoard::new());
    let (v, cx) = windowed(cx, "links-refused", board.clone());
    row_node(&v, cx, Page::General, "general.links");
    fixture.borrow_mut().refuse_writes(Some("app.links.open takes pane or browser"));
    press(cx, "right");
    assert_eq!(board.borrow().links_open(), next_board::LinksOpen::Browser, "shown at once");
    // the app's window takes what core turned down at its next poll and hands Settings each line of its
    let lines = board.borrow_mut().take_refused();
    assert_eq!(lines, ["Couldn't save that: app.links.open takes pane or browser"]);
    assert!(lines[0].starts_with(next_board::CONFIG_REFUSED));
    v.update(cx, |v, cx| v.refused(lines[0].clone(), cx));
    cx.run_until_parked();
    assert_eq!(status(&v, cx), Some(lines[0].clone()), "said under the page");
    cx.update(|window, cx| window.draw(cx).clear());
    assert_eq!(options(&v, cx)[0], ("A pane beside the channel".into(), true), "back as it was");
}

#[test]
fn todays_sections_are_said_as_the_mac_says_them() {
    let ids = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    assert_eq!(rows::today_summary(&ids(&next_board::TODAY_DEFAULT), 4), "Summary, Needs you, Todos, Done");
    assert_eq!(rows::today_summary(&ids(&["todos", "", "todos", "ext:github/review_requests"]), 4), "Todos, Review requests", "once each, none blank");
    assert_eq!(rows::today_summary(&ids(&["rings", "needs_you", "todos", "done", "pinned", "ext:linear/my-issues"]), 4), "Summary, Needs you, Todos, Done +2");
    assert_eq!(rows::today_summary(&[], 4), "None, just the date");
}

#[gpui::test]
fn todays_sections_shows_your_order_and_return_edits_it(cx: &mut TestAppContext) {
    let (fixture, board) = shared(FixtureBoard::new());
    let (v, cx) = windowed(cx, "today", board.clone());
    let (role, label) = row_node(&v, cx, Page::General, "general.today");
    assert_eq!(role, Role::Button, "it opens the editor, as the Mac's Edit…");
    assert_eq!(label, "Today's sections, Summary, Needs you, Todos, Done", "the default until you've said");
    v.update(cx, |v, cx| {
        v.set_query("todos", cx);
        assert_eq!(v.hits(), vec!["general.today"]);
        v.go(pages::search("todos")[0], cx);
    });
    press(cx, "enter");
    let edit = |cx: &mut VisualTestContext| {
        let f = cx.update(|_, cx| v.read(cx).fragment(cx));
        let dialog = f.nodes.iter().find(|(id, _)| id.0 == A_EDIT).map(|(_, n)| (n.role(), n.label().map(str::to_string)));
        let rows: Vec<String> = f.nodes.iter().filter(|(id, _)| (A_EDIT_ROW0..A_EDIT_ROW0 + 40).contains(&id.0)).map(|(_, n)| n.label().unwrap_or_default().to_string()).collect();
        let focus = f.focus.and_then(|id| f.nodes.iter().find(|(n, _)| *n == id).map(|(_, n)| n.label().unwrap_or_default().to_string()));
        (dialog, rows, focus)
    };
    let (dialog, rows, focus) = edit(cx);
    assert_eq!(dialog, Some((Role::Dialog, Some("Today's sections".into()))));
    assert_eq!(rows, [
        "Summary, Needs you, asked, agents, nodes, shown, 1",
        "Waiting on you, Decisions, and runs that are stuck, shown, 2",
        "Todos, Yours, ticked off through the day, shown, 3",
        "Done today, Results and tasks closed, shown, 4",
        "Pinned, Your pinned posts and threads, not shown",
    ], "shown in your order, then the rest");
    assert_eq!(focus.as_deref(), Some("Summary, Needs you, asked, agents, nodes, shown, 1"), "the first picked");
    // modal: ↓ picks in the editor, not the page's rows
    press(cx, "down");
    assert_eq!(v.read_with(cx, |v, _| v.stop_id().map(str::to_string)), Some("general.today".into()));
    // ⌥↓ moves Needs you below Todos, Space hides it; ↓ to the last, Pinned, and Space shows it
    press(cx, "alt-down");
    press(cx, "space");
    press(cx, "down");
    press(cx, "down");
    press(cx, "down");
    press(cx, "space");
    let ids = v.read_with(cx, |v, _| v.editing().unwrap().order.ids().to_vec());
    assert_eq!(ids, ["rings", "todos", "done", "pinned"], "Needs you hidden, Pinned shown last");
    assert_eq!(board.borrow().today_sections(), next_board::TODAY_DEFAULT, "nothing sent before Save");
    // ↩ saves: shown at once, core told
    press(cx, "enter");
    assert!(v.read_with(cx, |v, _| v.editing().is_none()), "closed");
    assert_eq!(board.borrow().today_sections(), ["rings", "todos", "done", "pinned"]);
    assert_eq!(fixture.borrow().acts(), [r#"UpdateConfig app.today.sections=["rings","todos","done","pinned"]"#]);
    assert_eq!(row_node(&v, cx, Page::General, "general.today").1, "Today's sections, Summary, Todos, Done, Pinned");
    // Esc cancels, sending nothing; ⌫ hides the one picked
    press(cx, "enter");
    press(cx, "backspace");
    assert_eq!(v.read_with(cx, |v, _| v.editing().unwrap().order.ids().len()), 3);
    press(cx, "escape");
    assert!(v.read_with(cx, |v, _| v.editing().is_none()));
    assert_eq!(fixture.borrow().acts().len(), 1, "nothing more sent");
    assert_eq!(v.read_with(cx, |v, _| v.side()), Side::Page, "the keys back on the row");
    // nothing changed: Save just closes
    press(cx, "enter");
    press(cx, "enter");
    assert!(v.read_with(cx, |v, _| v.editing().is_none()));
    assert_eq!(fixture.borrow().acts().len(), 1);
    // by the tree: the row opens it, a row of it toggles, Save sends
    let click = |id: u64| accesskit::ActionRequest { action: A11yAction::Click, target_node: NodeId(id), target_tree: accesskit::TreeId::ROOT, data: None };
    let ix = v.read_with(cx, |v, _| stop_of(v, "general.today"));
    v.update(cx, |v, cx| assert!(v.act(&click(A_ROW0 + ix as u64), cx)));
    v.update(cx, |v, cx| assert!(v.act(&click(A_EDIT_ROW0 + 4), cx), "Needs you, the first not shown"));
    v.update(cx, |v, cx| assert!(!v.act(&click(A_PAGE0 + 1), cx), "nothing under it"));
    v.update(cx, |v, cx| assert!(v.act(&click(A_EDIT_SAVE), cx)));
    assert_eq!(board.borrow().today_sections(), ["rings", "todos", "done", "pinned", "needs_you"]);
}

#[gpui::test]
fn todays_editor_follows_your_order_changed_elsewhere(cx: &mut TestAppContext) {
    let (fixture, board) = shared(FixtureBoard::new());
    let (v, cx) = windowed(cx, "today-follow", board.clone());
    row_node(&v, cx, Page::General, "general.today");
    press(cx, "enter");
    // app.toml edited meanwhile: followed, nothing having changed here
    fixture.borrow_mut().set_config(vec![(next_board::TODAY_KEY.into(), serde_json::json!(["done"]))]).unwrap();
    cx.executor().advance_clock(FOLLOW);
    cx.run_until_parked();
    assert_eq!(v.read_with(cx, |v, _| v.editing().unwrap().order.ids().to_vec()), ["done"]);
    // a save core turns down: it shows under the page once the app hands it here
    fixture.borrow_mut().refuse_writes(Some("too many sections"));
    press(cx, "space");
    press(cx, "enter");
    let lines = board.borrow_mut().take_refused();
    assert_eq!(lines, ["Couldn't save that: too many sections"]);
    v.update(cx, |v, cx| v.refused(lines[0].clone(), cx));
    assert_eq!(board.borrow().today_sections(), ["done"], "put back");
    assert_eq!(status(&v, cx), Some(lines[0].clone()));
}

#[gpui::test]
fn share_panes_says_whether_this_mac_shares_and_shows_once_core_lists_it(cx: &mut TestAppContext) {
    let shared_on = |v: &Entity<SettingsView>, cx: &mut VisualTestContext| {
        v.read_with(cx, |v, _| match v.rows().iter().find(|r| r.id.as_deref() == Some("general.share-panes")).map(|r| r.kind.clone()) {
            Some(Kind::Toggle { on, .. }) => Some(on),
            _ => None,
        })
    };
    let (v, cx) = windowed(cx, "share-off", next_board::fixture());
    let (role, label) = row_node(&v, cx, Page::General, "general.share-panes");
    assert_eq!((role, label.as_str()), (Role::Switch, "Share panes with my other devices"), "a switch, as Swift's");
    assert_eq!(shared_on(&v, cx), Some(false));
    let (v, cx) = windowed(cx, "share-on", next_board::fixture_with(|f| f.shares_panes = Some(true)));
    row_node(&v, cx, Page::General, "general.share-panes");
    assert_eq!(shared_on(&v, cx), Some(true));
    // core doesn't list this Mac's device yet: no row, as the Mac shows no Panes section without its device
    let (v, cx) = windowed(cx, "share-unknown", next_board::fixture_with(|f| f.shares_panes = None));
    v.update(cx, |v, cx| v.show(Page::General, cx));
    cx.run_until_parked();
    v.read_with(cx, |v, _| {
        assert!(v.rows().iter().all(|r| r.id.as_deref() != Some("general.share-panes")), "no Share panes row");
        assert!(v.rows().iter().any(|r| r.id.as_deref() == Some("general.today")), "the page is drawn");
    });
}

/// VEL-105 step 5: Return turns it on, to the board at once (core's UpdateDevice); one core turns down is put back
/// and says so under the page.
#[gpui::test]
fn share_panes_changes_by_keys_and_a_refusal_puts_it_back(cx: &mut TestAppContext) {
    let (fixture, board) = shared(FixtureBoard::new());
    let (v, cx) = windowed(cx, "share-change", board.clone());
    row_node(&v, cx, Page::General, "general.share-panes");
    press(cx, "enter");
    assert_eq!(board.borrow().shares_panes(), Some(true), "on at once");
    assert_eq!(fixture.borrow().acts().last().map(String::as_str), Some("UpdateDevice shares=true"));
    fixture.borrow_mut().refuse_writes(Some("not your device"));
    press(cx, "enter");
    assert_eq!(board.borrow().shares_panes(), Some(false), "off at once");
    let lines = board.borrow_mut().take_refused();
    assert_eq!(lines, ["Couldn't change that: not your device"]);
    assert_eq!(board.borrow().shares_panes(), Some(true), "put back");
    v.update(cx, |v, cx| v.refused(lines[0].clone(), cx));
    assert_eq!(status(&v, cx), Some(lines[0].clone()));
}

/// VEL-105 step 5: Storage measures the images' copies and the downloads, and its Clear buttons empty them, a file being
/// written aside staying: Clear Images only the copies, Clear Everything, Downloads Too the downloads as well.
#[gpui::test]
fn storage_clears_images_then_everything(cx: &mut TestAppContext) {
    let root = std::env::temp_dir().join(format!("pointman-next-settings-media-{}", std::process::id()));
    let (images, downloads) = (root.join("images"), root.join("offline"));
    for d in [&images, &downloads] {
        std::fs::create_dir_all(d).unwrap();
    }
    std::fs::write(images.join("abc-160"), [0u8; 1000]).unwrap();
    std::fs::write(images.join(".abc-320.part-1-0"), [0u8; 10]).unwrap();
    std::fs::write(downloads.join("abc.png"), [0u8; 2000]).unwrap();
    let mut f = FixtureBoard::new();
    f.media_folders = Some((images.clone(), downloads.clone()));
    let (_, board) = shared(f);
    let (v, cx) = windowed(cx, "storage-clear", board);
    let said = |v: &Entity<SettingsView>, cx: &mut VisualTestContext, which: &str| {
        v.read_with(cx, |v, _| {
            v.rows().iter().find_map(|r| match &r.kind {
                Kind::Info { title, badge: Some((b, _)), .. } if title == which => Some(b.clone()),
                _ => None,
            })
        })
    };
    row_node(&v, cx, Page::Advanced, rows::CLEAR_IMAGES);
    assert_eq!((said(&v, cx, "Images").as_deref(), said(&v, cx, "Downloaded files").as_deref()), (Some("1 KB"), Some("2 KB")), "measured");
    press(cx, "enter");
    cx.run_until_parked();
    let names = |d: &std::path::Path| {
        let mut n: Vec<String> = std::fs::read_dir(d).unwrap().flatten().map(|e| e.file_name().to_string_lossy().to_string()).collect();
        n.sort();
        n
    };
    assert_eq!(names(&images), [".abc-320.part-1-0"], "the copies gone, the one being written kept");
    assert_eq!(names(&downloads), ["abc.png"], "Clear Images leaves the downloads");
    assert_eq!(said(&v, cx, "Images").as_deref(), Some("10 bytes"), "measured again");
    row_node(&v, cx, Page::Advanced, rows::CLEAR_ALL);
    press(cx, "enter");
    cx.run_until_parked();
    assert!(names(&downloads).is_empty(), "Clear Everything takes the downloads too");
    assert_eq!(said(&v, cx, "Downloaded files").as_deref(), Some("Zero KB"));
    assert_eq!(status(&v, cx), None, "nothing failed");
    std::fs::remove_dir_all(&root).ok();
}

#[gpui::test]
fn traces_kept_for_is_the_workspaces(cx: &mut TestAppContext) {
    // a member's row: read only
    let (v, cx) = windowed(cx, "traces", next_board::fixture_with(|f| f.workspace.role = next_board::pb::member::Role::ROLE_MEMBER));
    let (role, label) = row_node(&v, cx, Page::Security, "security.traces");
    assert_eq!(role, Role::Label);
    assert_eq!(label, "Traces kept for, 90 days");
    assert_eq!([0, 1, 30, 365, 730].map(rows::trace_words), ["Forever", "1 day", "30 days", "1 year", "730 days"]);
}

#[gpui::test]
fn traces_kept_for_shows_once_a_live_board_has_it_without_opening_settings_again(cx: &mut TestAppContext) {
    let live = Later::new();
    let (v, cx) = windowed(cx, "traces-later", live.clone());
    assert_eq!(row_node(&v, cx, Page::Security, "security.traces").1, "Traces kept for, Not known yet");
    {
        let mut b = live.borrow_mut();
        b.days = Some(0);
        b.version += 1;
    }
    // not before it looks again (every half second), then without anything else drawing it
    assert_eq!(v.read_with(cx, |v, _| v.data.trace_days), None);
    cx.executor().advance_clock(FOLLOW);
    cx.run_until_parked();
    assert_eq!(v.read_with(cx, |v, _| v.data.trace_days), Some(0));
    assert_eq!(row_node(&v, cx, Page::Security, "security.traces").1, "Traces kept for, Forever", "0 keeps them for good");
}

/// The fixture with you as the workspace's owner, as itself (for what it's asked of core) and as the view's board.
fn owners() -> (std::rc::Rc<std::cell::RefCell<FixtureBoard>>, SharedBoard) {
    let mut f = FixtureBoard::new();
    f.workspace.role = next_board::pb::member::Role::ROLE_OWNER;
    let f = std::rc::Rc::new(std::cell::RefCell::new(f));
    let shared: SharedBoard = f.clone();
    (f, shared)
}

/// Keys pressed in the window, then drawn.
fn press(cx: &mut VisualTestContext, keys: &str) {
    cx.simulate_keystrokes(keys);
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear());
}

#[test]
fn a_press_on_a_sliders_track_sets_it_where_the_pointer_is_in_whole_percents() {
    assert_eq!((rows::slid(0., 0.1), rows::slid(1., 0.1), rows::slid(0.5, 0.1)), (0.1, 1., 0.55));
    assert_eq!((rows::slid(-0.3, 0.1), rows::slid(1.4, 0.)), (0.1, 1.), "past an end is that end");
    assert_eq!(rows::slid(0.333, 0.), 0.33, "whole percents");
}

#[test]
fn traces_kept_for_steps_through_its_choices_without_wrapping_and_shorter_deletes() {
    assert_eq!(rows::trace_choices(90), [30, 90, 365, 0]);
    assert_eq!(rows::trace_choices(7), [7, 30, 90, 365, 0], "a number core holds that isn't a choice is among them");
    assert_eq!(rows::trace_choices(500), [30, 90, 365, 500, 0], "Forever stays last");
    assert_eq!((rows::trace_stepped(90, 1), rows::trace_stepped(365, 1), rows::trace_stepped(0, 1)), (365, 0, 0), "no wrap at Forever");
    assert_eq!((rows::trace_stepped(90, -1), rows::trace_stepped(30, -1)), (30, 30), "nor at the shortest");
    assert!(rows::trace_shortens(0, 365) && rows::trace_shortens(90, 30) && !rows::trace_shortens(90, 365) && !rows::trace_shortens(365, 0));
    assert_eq!(rows::trace_ask(365), "Delete agents' run words older than 1 year?");
}

#[gpui::test]
fn an_owners_traces_kept_for_changes_by_keys_and_a_shorter_time_asks_first(cx: &mut TestAppContext) {
    let (fixture, board) = owners();
    let (v, cx) = windowed(cx, "traces-owner", board.clone());
    let (role, label) = row_node(&v, cx, Page::Security, "security.traces");
    assert_eq!((role, label.as_str()), (Role::RadioGroup, "Traces kept for"), "an owner's is a choice");
    let options = |cx: &mut VisualTestContext| {
        let f = cx.update(|_, cx| v.read(cx).fragment(cx));
        f.nodes.iter().filter(|(_, n)| n.role() == Role::RadioButton).map(|(_, n)| (n.label().unwrap_or_default().to_string(), n.toggled() == Some(Toggled::True))).collect::<Vec<_>>()
    };
    assert_eq!(options(cx), [("30 days".into(), false), ("90 days".into(), true), ("1 year".into(), false), ("Forever".into(), false)]);
    let note = v.read_with(cx, |v, _| v.rows().iter().filter_map(|r| match &r.kind { Kind::Note(t) => Some(t.clone()), _ => None }).next_back().unwrap());
    assert!(note.ends_with("tokens and cost."), "an owner isn't told who changes it: {note}");
    let days = |b: &SharedBoard| b.borrow().trace_days();
    // → a year, → Forever (sent as itself), → again stays: no wrap
    press(cx, "right");
    assert_eq!(days(&board), Some(365), "→: a year, at once");
    press(cx, "right");
    press(cx, "right");
    assert_eq!(days(&board), Some(0), "Forever, and → again stays there");
    assert_eq!(fixture.borrow().acts(), ["UpdateWorkspace traceDays=365", "UpdateWorkspace traceDays=0"]);
    assert_eq!(options(cx).last(), Some(&("Forever".into(), true)));
    // ← to a year is shorter: it asks first, and Esc cancels, sending nothing
    press(cx, "left");
    assert_eq!(v.read_with(cx, |v, _| v.asking()), Some(365));
    assert_eq!(days(&board), Some(0), "nothing changed while it asks");
    let f = cx.update(|_, cx| v.read(cx).fragment(cx));
    let ask = f.nodes.iter().find(|(id, _)| id.0 == A_ASK).map(|(_, n)| n.clone()).expect("the question in the tree");
    assert_eq!((ask.role(), ask.label()), (Role::Dialog, Some("Delete agents' run words older than 1 year?")));
    assert_eq!(f.focus, Some(NodeId(A_ASK_YES)), "Delete Older Words has the focus, as an alert's default");
    assert!(f.nodes.iter().any(|(id, n)| id.0 == A_ASK_CANCEL && n.label() == Some("Cancel")));
    press(cx, "down");
    assert_eq!(v.read_with(cx, |v, _| (v.asking(), v.stop_id().map(str::to_string))), (Some(365), Some("security.traces".into())), "modal: ↓ does nothing");
    press(cx, "escape");
    assert_eq!(v.read_with(cx, |v, _| (v.asking(), v.side())), (None, Side::Page), "Esc cancels, the keys still on the row");
    assert_eq!(fixture.borrow().acts().len(), 2, "and nothing was sent");
    assert!(!cx.update(|_, cx| v.read(cx).fragment(cx)).nodes.iter().any(|(id, _)| id.0 == A_ASK), "the question's gone");
    // ← again and ↩: a year goes
    press(cx, "left");
    press(cx, "enter");
    assert_eq!(v.read_with(cx, |v, _| v.asking()), None);
    assert_eq!(days(&board), Some(365));
    assert_eq!(fixture.borrow().acts().last().map(String::as_str), Some("UpdateWorkspace traceDays=365"));
    // by the tree: 30 days asks too, and its Cancel cancels
    let click = |id: u64| accesskit::ActionRequest { action: A11yAction::Click, target_node: NodeId(id), target_tree: accesskit::TreeId::ROOT, data: None };
    v.update(cx, |v, cx| assert!(v.act(&click(A_OPTION0), cx)));
    assert_eq!(v.read_with(cx, |v, _| v.asking()), Some(30));
    v.update(cx, |v, cx| assert!(v.act(&click(A_ASK_CANCEL), cx)));
    assert_eq!((v.read_with(cx, |v, _| v.asking()), days(&board)), (None, Some(365)));
    assert_eq!(fixture.borrow().acts().len(), 3);
}

#[gpui::test]
fn a_change_core_turns_down_goes_back_and_says_why(cx: &mut TestAppContext) {
    let (fixture, board) = owners();
    let (v, cx) = windowed(cx, "traces-refused", board.clone());
    row_node(&v, cx, Page::Security, "security.traces");
    fixture.borrow_mut().refuse_writes(Some("not yours to change"));
    press(cx, "right");
    assert_eq!(board.borrow().trace_days(), Some(365), "shown at once");
    // the app's window takes what core turned down at its next poll and hands Settings its line
    let lines = board.borrow_mut().take_refused();
    assert_eq!(lines, ["Couldn't change Traces kept for: not yours to change"]);
    v.update(cx, |v, cx| v.refused(lines[0].clone(), cx));
    cx.run_until_parked();
    assert_eq!(v.read_with(cx, |v, _| v.status().map(str::to_string)), Some(lines[0].clone()), "said under the page");
    let current = v.read_with(cx, |v, _| match &v.rows()[stop_of(v, "security.traces")].kind {
        Kind::Choice { options, current, .. } => options[*current].clone(),
        k => format!("{k:?}"),
    });
    assert_eq!(current, "90 days", "back as it was");
}

#[gpui::test]
fn a_members_traces_kept_for_reads_and_says_who_changes_it(cx: &mut TestAppContext) {
    let mut member = next_board::FixtureBoard::new();
    member.workspace.role = next_board::pb::member::Role::ROLE_MEMBER;
    let (v, cx) = windowed(cx, "traces-member", std::rc::Rc::new(std::cell::RefCell::new(member)));
    row_node(&v, cx, Page::Security, "security.traces");
    let note = v.read_with(cx, |v, _| v.rows().iter().filter_map(|r| match &r.kind { Kind::Note(t) => Some(t.clone()), _ => None }).next_back().unwrap());
    assert!(note.ends_with("The workspace's owners and admins change it."), "{note}");
    v.update(cx, |v, cx| {
        assert!(!v.change(1, cx), "→ has nothing to change");
        v.pick_trace(365, cx);
        assert_eq!(v.asking(), None);
    });
    assert_eq!(v.read_with(cx, |v, _| v.board.borrow().trace_days()), Some(90), "nothing sent");
}

#[gpui::test]
fn storage_is_next_s_own_folder_measured_off_the_main_thread(cx: &mut TestAppContext) {
    let file = scratch_file("storage");
    ensure(&file);
    std::fs::write(&file, vec![b'#'; 1200]).unwrap();
    std::fs::write(file.with_file_name("layouts.json"), vec![b' '; 800]).unwrap();
    std::fs::write(file.with_file_name("drafts.json"), vec![b' '; 1000]).unwrap();
    cx.update(|cx| next_theme::install(cx, "night"));
    let folder = file.parent().unwrap().display().to_string();
    let v = cx.update(|cx| view_with(next_board::fixture(), file.clone(), cx));
    let lines = |v: &SettingsView| match &v.rows().iter().find(|r| r.id.as_deref() == Some("advanced.storage")).unwrap().kind {
        Kind::Info { lines, .. } => lines.clone(),
        _ => panic!(),
    };
    v.update(cx, |v, cx| {
        v.show(Page::Advanced, cx);
        // nothing measured on the main thread: the background executor hasn't run yet
        assert_eq!(lines(v), ["Measuring…".to_string(), folder.clone()]);
    });
    cx.run_until_parked();
    v.read_with(cx, |v, _| assert_eq!(lines(v), ["3 KB in 3 files".to_string(), folder.clone()]));
    // and in the tree
    let (host, cx) = cx.add_window_view(|_, _| Host(v.clone()));
    let _ = host;
    let (role, label) = row_node(&v, cx, Page::Advanced, "advanced.storage");
    assert_eq!(role, Role::Label);
    assert_eq!(label, format!("Pointman Next's own, 3 KB in 3 files, {folder}"));
}

#[gpui::test]
fn the_test_board_row_is_the_apps_word_at_launch(cx: &mut TestAppContext) {
    // the app's word, set before Settings opens (Off without it: rows.rs), and kept while the board is read again
    cx.update(|cx| cx.set_global(rows::TestBoard { host: "test.pointman.network".into(), token: Some("Token in the Keychain".into()), problem: None }));
    let (v, cx) = windowed(cx, "test-board", next_board::fixture());
    v.update(cx, |v, cx| v.reload(cx));
    assert_eq!(row_node(&v, cx, Page::Advanced, "advanced.test-board"), (Role::Label, "Test board, test.pointman.network, Token in the Keychain, On".to_string()));
}

#[gpui::test]
fn the_terminals_page_lists_yours_with_where_each_is(cx: &mut TestAppContext) {
    // the fixture signs nothing: each row says its machine, and nixos's (offline) is Away
    let (v, cx) = windowed(cx, "terminals", next_board::fixture());
    let (role, label) = row_node(&v, cx, Page::Terminals, "terminals.list");
    assert_eq!(role, Role::Label);
    assert_eq!(label, "~/vel29, mac-m4 · opened 2026-11-07 08:40");
    assert_eq!(row_node(&v, cx, Page::Terminals, "terminals.terminal.term_11").1, "@velocity's session, jamess-macbook-air · opened 2026-11-07 07:10");
    assert_eq!(row_node(&v, cx, Page::Terminals, "terminals.terminal.term_10").1, "~/pointman, nixos · opened 2026-11-06 21:30, Away");
    // the terminal settings come after them, in the Mac's order
    let (_, app) = row_node(&v, cx, Page::Terminals, "terminals.app");
    assert!(app.starts_with("Open terminals in"), "{app}");
    v.read_with(cx, |v, _| {
        let order = ["terminals.terminal.term_10", "terminals.app", "terminals.on-exit", "terminals.theme", "terminals.opacity"].map(|id| stop_of(v, id));
        assert!(order.windows(2).all(|w| w[0] < w[1]), "{order:?}");
    });
}

/// VEL-105 step 5b, dd-termapp: the Mac's picker (TerminalApps.swift's TerminalAppSection), kept for this Mac in the
/// settings file. The fixture's Mac has Ghostty and Terminal (FixtureBoard::terminal_apps): nothing asks macOS.
#[gpui::test]
fn open_terminals_in_picks_an_app_on_this_mac_and_keeps_it_in_the_file(cx: &mut TestAppContext) {
    let (fixture, board) = shared(FixtureBoard::new());
    let (v, cx) = windowed(cx, "terminal-app", board);
    let (role, label) = row_node(&v, cx, Page::Terminals, "terminals.app");
    assert_eq!((role, label.as_str()), (Role::RadioGroup, "Open terminals in"), "a choice, as the Mac's picker");
    assert_eq!(options(&v, cx), [("Pointman".into(), true), ("Ghostty".into(), false), ("Terminal".into(), false)], "its own pane unless you pick");
    let file = v.read_with(cx, |v, _| v.file.clone());
    press(cx, "right");
    assert_eq!(Settings::load_from(&file).terminal_app, "ghostty", "this Mac's, in its file");
    assert_eq!(fixture.borrow().terminal_app_picked, "ghostty", "and the board's at once, for the next terminal opened");
    assert_eq!(options(&v, cx)[1], ("Ghostty".into(), true));
    press(cx, "left");
    press(cx, "left");
    assert_eq!(Settings::load_from(&file).terminal_app, "terminal", "← from the first goes round, as Swift's `cycled`");
    assert_eq!(options(&v, cx)[2], ("Terminal".into(), true));
    // one picked on a Mac where it's gone: the pane, as terminals then open
    std::fs::write(&file, "[terminal]\napp = \"kitty\"\n").unwrap();
    v.update(cx, |v, _| v.reload_settings());
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear());
    assert_eq!(options(&v, cx)[0], ("Pointman".into(), true));
    v.update(cx, |v, cx| {
        v.set_query("iterm", cx);
        assert_eq!(v.hits(), vec!["terminals.app"]);
        v.go(pages::search("iterm")[0], cx);
        assert_eq!(v.stop_id(), Some("terminals.app"));
    });
}

#[gpui::test]
fn when_a_terminal_ends_changes_by_keys(cx: &mut TestAppContext) {
    let (fixture, board) = shared(FixtureBoard::new());
    let (v, cx) = windowed(cx, "terminal-on-exit", board.clone());
    let (role, label) = row_node(&v, cx, Page::Terminals, "terminals.on-exit");
    assert_eq!((role, label.as_str()), (Role::RadioGroup, "When a terminal ends"));
    assert_eq!(options(&v, cx), [("Close its pane".into(), true), ("Back to Open a terminal".into(), false)], "app.toml's default");
    press(cx, "right");
    assert_eq!(board.borrow().terminal_config().on_exit, next_board::OnExit::Retry, "at once");
    press(cx, "left");
    press(cx, "left");
    assert_eq!(board.borrow().terminal_config().on_exit, next_board::OnExit::Retry, "← from the first goes round");
    assert_eq!(fixture.borrow().acts(), [
        r#"UpdateConfig app.panes.terminal.on_exit="retry""#, r#"UpdateConfig app.panes.terminal.on_exit="close""#,
        r#"UpdateConfig app.panes.terminal.on_exit="retry""#,
    ]);
    v.update(cx, |v, cx| {
        v.set_query("retry", cx);
        assert_eq!(v.hits(), vec!["terminals.on-exit"]);
    });
}

#[gpui::test]
fn terminal_theme_picks_by_name_and_one_it_doesnt_offer_is_automatic(cx: &mut TestAppContext) {
    let themes = rows::terminal_themes();
    assert!(themes.len() < 100, "a choice's options have a hundred node ids");
    let (fixture, board) = shared(FixtureBoard::new());
    let (v, cx) = windowed(cx, "terminal-theme", board.clone());
    let (role, label) = row_node(&v, cx, Page::Terminals, "terminals.theme");
    assert_eq!((role, label.as_str()), (Role::RadioGroup, "Terminal theme"));
    // the page's third choice, after Open terminals in and When a terminal ends: its options are the third hundred
    let f = cx.update(|_, cx| v.read(cx).fragment(cx));
    let picked: Vec<(u64, String)> = f.nodes.iter().filter(|(_, n)| n.toggled() == Some(Toggled::True)).map(|(id, n)| (id.0, n.label().unwrap_or_default().to_string())).collect();
    assert!(picked.contains(&(A_OPTION0 + 200, "Automatic".into())), "{picked:?}");
    // → the first with colours of its own; ← twice goes round to the last
    press(cx, "right");
    assert_eq!(board.borrow().terminal_config().theme, themes[1].0);
    press(cx, "left");
    press(cx, "left");
    assert_eq!(board.borrow().terminal_config().theme, themes.last().unwrap().0);
    assert_eq!(fixture.borrow().acts()[2], format!("UpdateConfig app.panes.terminal.theme={:?}", themes.last().unwrap().0));
    v.update(cx, |v, cx| {
        v.set_query("app.panes.terminal.theme", cx);
        assert_eq!(v.hits(), vec!["terminals.theme"]);
    });
    // one from a newer app, or a theme with no terminal colours of its own: picked as Automatic, and → goes from there
    for id in ["a-theme-from-later", "night"] {
        let mut f = FixtureBoard::new();
        f.terminal_config.theme = id.into();
        let (fixture, board) = shared(f);
        let (v, cx) = windowed(cx, &format!("terminal-theme-{id}"), board.clone());
        row_node(&v, cx, Page::Terminals, "terminals.theme");
        assert_eq!(options(&v, cx).iter().find(|(_, on)| *on).map(|(l, _)| l.as_str()), Some("Automatic"), "{id}");
        press(cx, "right");
        assert_eq!(board.borrow().terminal_config().theme, themes[1].0, "{id}");
        assert_eq!(fixture.borrow().acts().len(), 1);
    }
}

#[gpui::test]
fn terminal_opacity_moves_by_five_percent_and_is_saved_once_it_rests(cx: &mut TestAppContext) {
    let (fixture, board) = shared(FixtureBoard::new());
    let (v, cx) = windowed(cx, "terminal-opacity", board.clone());
    let slider = |v: &Entity<SettingsView>, cx: &mut VisualTestContext| {
        let (role, label) = row_node(v, cx, Page::Terminals, "terminals.opacity");
        let ix = v.read_with(cx, |v, _| stop_of(v, "terminals.opacity"));
        let f = cx.update(|_, cx| v.read(cx).fragment(cx));
        let n = f.nodes.iter().find(|(id, _)| id.0 == A_ROW0 + ix as u64).unwrap().1.clone();
        (role, label, n.value().map(str::to_string), n.numeric_value())
    };
    assert_eq!(slider(&v, cx), (Role::Slider, "Terminal opacity".into(), Some("100%".into()), Some(100.)), "solid: app.toml's default");
    // ← three times: 85%, shown as it moves, nothing sent until it rests
    press(cx, "left");
    press(cx, "left");
    press(cx, "left");
    assert_eq!(slider(&v, cx).2.as_deref(), Some("85%"));
    assert!(fixture.borrow().acts().is_empty(), "held keys are one change");
    cx.executor().advance_clock(OPACITY_REST);
    cx.run_until_parked();
    assert_eq!(fixture.borrow().acts(), ["UpdateConfig app.panes.terminal.opacity=0.85"]);
    assert_eq!(board.borrow().terminal_config().opacity, 0.85);
    // → at 100% stays, sending nothing; the tree sets it, kept to 10%
    for _ in 0..4 {
        press(cx, "right");
    }
    cx.executor().advance_clock(OPACITY_REST);
    cx.run_until_parked();
    press(cx, "right");
    cx.executor().advance_clock(OPACITY_REST);
    cx.run_until_parked();
    assert_eq!(fixture.borrow().acts().len(), 2, "{:?}", fixture.borrow().acts());
    let ix = v.read_with(cx, |v, _| stop_of(v, "terminals.opacity"));
    let set = |value: &str| accesskit::ActionRequest { action: A11yAction::SetValue, target_node: NodeId(A_ROW0 + ix as u64), target_tree: accesskit::TreeId::ROOT, data: Some(ActionData::Value(value.into())) };
    v.update(cx, |v, cx| assert!(v.act(&set("5%"), cx)));
    cx.executor().advance_clock(OPACITY_REST);
    cx.run_until_parked();
    assert_eq!(board.borrow().terminal_config().opacity, next_board::LEAST_OPACITY);
    let up = accesskit::ActionRequest { action: A11yAction::Increment, target_node: NodeId(A_ROW0 + ix as u64), target_tree: accesskit::TreeId::ROOT, data: None };
    v.update(cx, |v, cx| assert!(v.act(&up, cx)));
    cx.executor().advance_clock(OPACITY_REST);
    cx.run_until_parked();
    assert_eq!(board.borrow().terminal_config().opacity, 0.15);
    v.update(cx, |v, cx| {
        v.set_query("see-through", cx);
        assert_eq!(v.hits(), vec!["appearance.pane-opacity", "terminals.opacity"], "the panes' and the terminals', as the Mac's search");
        v.set_query("terminal opacity", cx);
        assert_eq!(v.hits()[0], "terminals.opacity");
    });
}

#[gpui::test]
fn on_a_board_that_signs_a_terminals_row_says_here_elsewhere_or_approve(cx: &mut TestAppContext) {
    let live = Later::new();
    {
        let mut b = live.borrow_mut();
        b.device = Some(DeviceState::Waiting);
        b.held = vec!["term_12".into()];
    }
    let (v, cx) = windowed(cx, "terminals-live", live.clone());
    assert_eq!(row_node(&v, cx, Page::Terminals, "terminals.list").1, "~/vel29, mac-m4 · opened 2026-11-07 08:40, Here");
    assert_eq!(
        row_node(&v, cx, Page::Terminals, "terminals.terminal.term_11").1,
        format!("@velocity's session, jamess-macbook-air · opened 2026-11-07 07:10, {}, Opened elsewhere", next_board::APPROVE)
    );
    assert_eq!(row_node(&v, cx, Page::Terminals, "terminals.terminal.term_10").1, "~/pointman, nixos · opened 2026-11-06 21:30, Away");
    // this Mac let in: nothing waits on approving it
    {
        let mut b = live.borrow_mut();
        b.device = Some(DeviceState::In);
        b.version += 1;
    }
    cx.executor().advance_clock(FOLLOW);
    cx.run_until_parked();
    assert_eq!(row_node(&v, cx, Page::Terminals, "terminals.terminal.term_11").1, "@velocity's session, jamess-macbook-air · opened 2026-11-07 07:10, Opened elsewhere");
}

#[gpui::test]
fn the_vault_lists_names_kinds_who_can_use_them_last_use_and_expiry_in_this_macs_time(cx: &mut TestAppContext) {
    let (v, cx) = windowed(cx, "vault", next_board::fixture());
    let (role, first) = row_node(&v, cx, Page::Security, "security.vault");
    // dd-security (VEL-105 step 3): Return opens the item's own page (VaultItemSheet), its value never shown
    assert_eq!(role, Role::Button, "opens its page: nothing to reveal");
    let labels = [
        first,
        row_node(&v, cx, Page::Security, "security.vault.rota.work").1,
        row_node(&v, cx, Page::Security, "security.vault.YOUTUBE_OAUTH").1,
        row_node(&v, cx, Page::Security, "security.vault.NEW_TOKEN").1,
    ];
    // times are this Mac's own (its zone where the test runs): 2026-11-07 07:55 UTC, 2026-10-20 12:00, 2026-12-31
    // 23:59 and 2026-11-01 00:00, as the window writes them
    let offset = v.read_with(cx, |v, _| v.data.awake.offset);
    let [used, saved, expires, expired] = [1_794_038_100, 1_792_497_600, 1_798_761_540, 1_793_491_200].map(|t: i64| next_board::when(t + offset));
    // Vault.swift's rows: who can use it and its latest use under the name (VEL-130: "name, who can use it, last used")
    assert_eq!(labels, [
        format!("GRAFANA_API_KEY, A value, @velocity, @vel29-trace · @velocity ran a command with v3 on mac-m4 · {used}"),
        format!("rota.work, An .env, @airlane · @airlane saved v1 on jamess-macbook-air · {saved}, Expires {expires}"),
        format!("YOUTUBE_OAUTH, A file, @james, Expired {expired}, Expired"),
        "NEW_TOKEN, No version ready yet, @james".to_string(),
    ]);
    // what the fixture's items also carry (their machines, an .env's variables, versions, notes, what a use ran) never
    // reaches the tree
    for l in &labels {
        for never in ["ROTA_USER", "ROTA_PASSWORD", "nixos", "sec_903", "sec_990", "secret_41", "curl", "~/rota/.env", "grafana.example",
            "Grafana Cloud", "sign-in"] {
            assert!(!l.contains(never), "{l:?} has {never:?}");
        }
    }
}

/// Settings › General › Updates, as the window's updater has them (the Mac app's UpdatesSection): shown once the app
/// says, and as each check moves on.
#[gpui::test]
fn general_shows_how_updates_are_checked_and_follows_them(cx: &mut TestAppContext) {
    let (v, _) = open(cx, "updates-none", "");
    v.update(cx, |v, cx| v.show(Page::General, cx));
    v.read_with(cx, |v, _| assert!(!v.rows().iter().any(|r| r.id.as_deref() == Some("general.updates")), "not until the app says"));
    let said = |status: &str| rows::Updates {
        automatic: true,
        this_build: "0.0.0 (202611061200)".into(),
        status: status.into(),
        footer: "Pointman Next checks its newest build a minute after it opens.".into(),
    };
    cx.update(|cx| cx.set_global(said("Not checked yet")));
    let (v, _) = open(cx, "updates", "");
    v.update(cx, |v, cx| v.show(Page::General, cx));
    let title = |v: &SettingsView, id: &str| match &v.rows()[stop_of(v, id)].kind {
        Kind::Info { title, badge, .. } => (title.clone(), badge.as_ref().map(|b| b.0.clone())),
        k => panic!("{id}: {k:?}"),
    };
    v.read_with(cx, |v, _| {
        assert!(matches!(&v.rows()[stop_of(v, "general.updates")].kind, Kind::Toggle { title, on: true } if title == "Check for updates automatically"));
        assert_eq!(title(v, "general.updates.build"), ("This build".into(), Some("0.0.0 (202611061200)".into())));
        assert_eq!(title(v, "general.updates.check").0, "Not checked yet");
    });
    cx.update(|cx| cx.set_global(said("202611071030 is out")));
    cx.run_until_parked();
    v.read_with(cx, |v, _| assert_eq!(title(v, "general.updates.check").0, "202611071030 is out", "as the check moves on"));
}

// ---- Machines' Keep awake (awake.rs)

fn acts(f: &std::rc::Rc<std::cell::RefCell<FixtureBoard>>) -> Vec<String> {
    f.borrow().awake.acts.clone()
}

fn mode_of(b: &SharedBoard, machine: &str) -> next_board::awake::Mode {
    let nodes = b.borrow().nodes();
    next_board::awake::shown_mode(&next_board::awake::settings(next_board::awake::settings_node(&nodes, machine).unwrap()))
}

/// Settings › Machines with the keys on the page, the Air's page opened from the list.
fn air_page<'a>(cx: &'a mut TestAppContext, name: &str, f: FixtureBoard) -> (std::rc::Rc<std::cell::RefCell<FixtureBoard>>, SharedBoard, Entity<SettingsView>, &'a mut VisualTestContext) {
    let f = std::rc::Rc::new(std::cell::RefCell::new(f));
    let board: SharedBoard = f.clone();
    let (v, cx) = windowed(cx, name, board.clone());
    v.update(cx, |v, cx| {
        v.show(Page::Machines, cx);
        v.enter_page(cx);
        assert_eq!(v.stop_id(), Some("machines.list"), "the list: the Air first, online and by name");
    });
    press(cx, "enter");
    (f, board, v, cx)
}

#[gpui::test]
fn keep_awake_by_keys_picks_the_mode_with_the_version_read_and_esc_goes_back_to_the_list(cx: &mut TestAppContext) {
    let (f, board, v, cx) = air_page(cx, "awake-modes", FixtureBoard::new());
    v.read_with(cx, |v, _| {
        assert_eq!(v.stop_id(), Some("machines.hour"), "its page, the keys on its first row");
        assert!(matches!(&v.rows()[0].kind, Kind::Section(t) if t == "Machines › jamess-macbook-air"));
    });
    let (role, label) = row_node(&v, cx, Page::Machines, "machines.mode.off");
    assert_eq!((role, label.as_str()), (Role::Button, "Off, It sleeps as macOS decides., in force"));
    // 2 and 4 from anywhere on the page, each with the version the last one's answer brought
    press(cx, "2");
    assert_eq!(mode_of(&board, "jamess-macbook-air"), next_board::awake::Mode::MODE_WORKING, "at once");
    assert!(v.read_with(cx, |v, _| v.rows().iter().any(|r| r.id.as_deref() == Some("machines.linger"))), "working: and after work ends for");
    press(cx, "4");
    assert_eq!(acts(&f), [
        r#"UpdateNodeSettings jamess-macbook-air keepAwake.mode {"keepAwake":{"mode":"MODE_WORKING"}} version=v1"#,
        r#"UpdateNodeSettings jamess-macbook-air keepAwake.mode {"keepAwake":{"mode":"MODE_SCHEDULE"}} version=v2"#,
    ]);
    assert_eq!(v.read_with(cx, |v, _| v.stop_id().map(str::to_string)), Some("machines.mode.off".into()), "the keys stay where they were");
    // ↑ to the top, then ↓ to Off, and Return picks it
    v.update(cx, |v, cx| v.move_stop(-20, cx));
    for _ in 0..8 {
        if v.read_with(cx, |v, _| v.stop_id() == Some("machines.mode.off")) {
            break;
        }
        press(cx, "down");
    }
    press(cx, "enter");
    assert_eq!(mode_of(&board, "jamess-macbook-air"), next_board::awake::Mode::MODE_OFF);
    assert!(acts(&f)[2].contains("MODE_OFF") && acts(&f)[2].ends_with("version=v3"));
    // Esc: back to the list, the keys on the Air; Esc again: the pages
    press(cx, "escape");
    v.read_with(cx, |v, _| {
        assert_eq!((v.side(), v.stop_id()), (Side::Page, Some("machines.list")));
        assert!(matches!(&v.rows()[0].kind, Kind::Section(t) if t == "Machines"));
    });
    press(cx, "escape");
    assert_eq!(v.read_with(cx, |v, _| v.side()), Side::Pages);
}

#[gpui::test]
fn keep_awake_z_lets_it_sleep_an_hour_and_the_session_ends_by_its_row_and_s_opens_the_date_row(cx: &mut TestAppContext) {
    let (f, board, v, cx) = air_page(cx, "awake-session", FixtureBoard::new());
    press(cx, "z");
    let slept = acts(&f)[0].clone();
    assert!(slept.contains(r#"keepAwake.session {"keepAwake":{"session":{"awake":false,"until":""#) && slept.contains(r#""by":{"name":"james"}"#), "{slept}");
    let nodes = board.borrow().nodes();
    let s = next_board::awake::session(&next_board::awake::settings(next_board::awake::settings_node(&nodes, "jamess-macbook-air").unwrap())).unwrap();
    assert!(!s.awake && s.until.is_some());
    // the session's row, first on the page; ⌫ there ends it and the keys go on to the row under it
    v.update(cx, |v, cx| v.move_stop(-5, cx));
    assert_eq!(v.read_with(cx, |v, _| v.stop_id().map(str::to_string)), Some("machines.session".into()));
    let (_, label) = row_node(&v, cx, Page::Machines, "machines.session");
    assert!(label.starts_with("Asleep allowed until ") && label.ends_with(", Started by you"), "{label}");
    press(cx, "backspace");
    assert_eq!(acts(&f)[1], r#"UpdateNodeSettings jamess-macbook-air keepAwake.session {"keepAwake":{}} version=v2"#, "the mask names it, the settings leave it out");
    v.read_with(cx, |v, _| {
        assert_eq!(v.stop_id(), Some("machines.hour"));
        assert!(!v.rows().iter().any(|r| r.id.as_deref() == Some("machines.session")));
    });
    // S: the date row under Keep awake until…, ←→ a quarter of an hour, Esc folds it with the keys on its row
    press(cx, "s");
    let until = |v: &Entity<SettingsView>, cx: &mut VisualTestContext| v.read_with(cx, |v, _| v.data.awake.until);
    assert_eq!(v.read_with(cx, |v, _| v.stop_id().map(str::to_string)), Some("machines.untilrow".into()));
    let at = until(&v, cx);
    press(cx, "right");
    assert_eq!(until(&v, cx), at + 900);
    press(cx, "escape");
    v.read_with(cx, |v, _| {
        assert_eq!((v.side(), v.stop_id()), (Side::Page, Some("machines.for")), "Esc folds it: the keys stay on the page");
        assert!(!v.rows().iter().any(|r| r.id.as_deref() == Some("machines.untilrow")));
    });
    // Return on Keep awake until… opens it, Return there keeps it awake till then
    press(cx, "enter");
    let at = until(&v, cx);
    press(cx, "enter");
    assert!(acts(&f)[2].contains(r#""awake":true"#), "{}", acts(&f)[2]);
    assert!(acts(&f)[2].contains(&next_board::awake::rfc3339(at)));
    assert_eq!(v.read_with(cx, |v, _| v.stop_id().map(str::to_string)), Some("machines.for".into()));
}

#[gpui::test]
fn keep_awake_a_refusal_says_why_under_its_row_and_puts_it_back(cx: &mut TestAppContext) {
    let mut fixture = FixtureBoard::new();
    fixture.awake.answer = Some((422, "this machine has no display to keep on".into()));
    let (f, board, v, cx) = air_page(cx, "awake-refused", fixture);
    v.update(cx, |v, cx| {
        let ix = stop_of(v, "machines.display");
        v.select(ix, cx);
    });
    press(cx, "enter");
    let display = |b: &SharedBoard| {
        let nodes = b.borrow().nodes();
        next_board::awake::settings(next_board::awake::settings_node(&nodes, "jamess-macbook-air").unwrap()).display
    };
    assert_eq!(display(&board), Some(true), "at once");
    assert!(v.read_with(cx, |v, _| v.rows().iter().any(|r| matches!(&r.kind, Kind::Note(t) if t == "Saving…"))));
    // core's answer comes at the app's next look
    assert!(f.borrow_mut().take_refused().is_empty());
    v.update(cx, |v, cx| v.reload(cx));
    assert_eq!(display(&board), None, "put back");
    let failed: Vec<String> = v.read_with(cx, |v, _| v.rows().iter().filter_map(|r| match &r.kind {
        Kind::Info { title, badge: Some((b, _)), .. } if b == "Not saved" => Some(title.clone()),
        _ => None,
    }).collect());
    assert_eq!(failed, ["Couldn't change “Keep the display on”."]);
}

#[gpui::test]
fn keep_awake_of_a_machine_you_didnt_approve_reads_the_same_and_changes_nothing(cx: &mut TestAppContext) {
    let mut fixture = FixtureBoard::new();
    fixture.workspace.role = next_board::pb::member::Role::ROLE_MEMBER;
    // nixos, online and reporting its settings: nobody approved its key
    let mut nodes = fixture.nodes();
    let mut nixos = serde_json::to_value(&nodes[2]).unwrap();
    nixos["online"] = serde_json::json!(true);
    nixos["settings"] = serde_json::json!({"keepAwake": {"mode": "MODE_OFF"}});
    nixos["settingsVersion"] = serde_json::json!("v1");
    nodes[2] = serde_json::from_value(nixos).unwrap();
    fixture.awake.nodes = Some(nodes);
    let f = std::rc::Rc::new(std::cell::RefCell::new(fixture));
    let board: SharedBoard = f.clone();
    let (v, cx) = windowed(cx, "awake-member", board.clone());
    v.update(cx, |v, cx| {
        v.show(Page::Machines, cx);
        v.enter_page(cx);
        let ix = stop_of(v, "machines.machine.nixos");
        v.select(ix, cx);
    });
    press(cx, "enter");
    assert!(v.read_with(cx, |v, _| matches!(&v.rows()[0].kind, Kind::Section(t) if t == "Machines › nixos")));
    press(cx, "3");
    press(cx, "z");
    press(cx, "s");
    press(cx, "enter");
    assert!(acts(&f).is_empty(), "1–4, Z, S and Return send nothing: {:?}", acts(&f));
    assert_eq!(mode_of(&board, "nixos"), next_board::awake::Mode::MODE_OFF);
    let last = v.read_with(cx, |v, _| v.rows().iter().filter_map(|r| match &r.kind { Kind::Note(t) => Some(t.clone()), _ => None }).next_back().unwrap());
    assert_eq!(last, "Only the workspace's owners can change this.");
    // the Mac you approved is yours, a member or not
    press(cx, "escape");
    v.update(cx, |v, cx| {
        let ix = stop_of(v, "machines.machine.mac-m4");
        v.select(ix, cx);
    });
    press(cx, "enter");
    press(cx, "3");
    assert_eq!(acts(&f).len(), 1);
    assert_eq!(mode_of(&board, "mac-m4"), next_board::awake::Mode::MODE_ALWAYS);
}

// ---- VEL-105 step 5a, dd-awake: Keep awake's times

fn times_of(b: &SharedBoard, machine: &str) -> Vec<next_board::awake::Window> {
    let nodes = b.borrow().nodes();
    next_board::awake::windows(&next_board::awake::settings(next_board::awake::settings_node(&nodes, machine).unwrap()))
}

/// The ids of Times' rows and the time's editor, in the page's order.
fn time_ids(v: &Entity<SettingsView>, cx: &mut VisualTestContext) -> Vec<String> {
    v.read_with(cx, |v, _| {
        v.rows().iter().filter_map(|r| r.id.clone()).filter(|i| i.starts_with("machines.time.") || i.starts_with("machines.edit.")).collect()
    })
}

fn stop_now(v: &Entity<SettingsView>, cx: &mut VisualTestContext) -> Option<String> {
    v.read_with(cx, |v, _| v.stop_id().map(str::to_string))
}

fn go_to(v: &Entity<SettingsView>, cx: &mut VisualTestContext, id: &str) {
    v.update(cx, |v, cx| {
        let ix = stop_of(v, id);
        v.select(ix, cx);
    });
}

fn title_of(v: &Entity<SettingsView>, cx: &mut VisualTestContext, id: &str) -> String {
    v.read_with(cx, |v, _| match &v.rows()[stop_of(v, id)].kind {
        Kind::Action { title, .. } | Kind::Toggle { title, .. } | Kind::Button { title, .. } => title.clone(),
        k => panic!("{id}: {k:?}"),
    })
}

/// VoiceOver's action on a row of the page, by its id.
fn ax(v: &Entity<SettingsView>, cx: &mut VisualTestContext, id: &str, action: A11yAction, value: Option<&str>) -> bool {
    let done = v.update(cx, |v, cx| {
        let ix = stop_of(v, id);
        let req = accesskit::ActionRequest {
            action,
            target_tree: accesskit::TreeId::ROOT,
            target_node: NodeId(A_ROW0 + ix as u64),
            data: value.map(|s| ActionData::Value(s.into())),
        };
        v.act(&req, cx)
    });
    cx.run_until_parked();
    done
}

/// A row's node in the tree, drawn with the keys on it.
fn ax_node(v: &Entity<SettingsView>, cx: &mut VisualTestContext, id: &str) -> Node {
    go_to(v, cx, id);
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear());
    let ix = v.read_with(cx, |v, _| stop_of(v, id));
    let f = cx.update(|_, cx| v.read(cx).fragment(cx));
    f.nodes.iter().find(|(n, _)| n.0 == A_ROW0 + ix as u64).map(|(_, n)| n.clone()).unwrap_or_else(|| panic!("{id} isn't in the tree"))
}

/// The editor's rows, after its time's row: the days, From and To.
const EDITOR: [&str; 9] = [
    "machines.edit.day.1",
    "machines.edit.day.2",
    "machines.edit.day.3",
    "machines.edit.day.4",
    "machines.edit.day.5",
    "machines.edit.day.6",
    "machines.edit.day.7",
    "machines.edit.from",
    "machines.edit.to",
];

/// A row of buttons' button by what pressing it does: its row, and its node's id.
fn button_of(v: &SettingsView, id: &str) -> (usize, u64) {
    v.rows()
        .iter()
        .enumerate()
        .find_map(|(ix, r)| match &r.kind {
            Kind::Buttons { buttons, .. } => buttons.iter().position(|b| b.id == id).map(|j| (ix, v.button_base(ix) + j as u64)),
            _ => None,
        })
        .unwrap_or_else(|| panic!("no button {id}"))
}

/// VoiceOver's press on a row of buttons' button.
fn ax_button(v: &Entity<SettingsView>, cx: &mut VisualTestContext, id: &str) -> bool {
    let done = v.update(cx, |v, cx| {
        let (_, node) = button_of(v, id);
        let req = accesskit::ActionRequest { action: A11yAction::Click, target_tree: accesskit::TreeId::ROOT, target_node: NodeId(node), data: None };
        v.act(&req, cx)
    });
    cx.run_until_parked();
    done
}

/// A row of buttons' button as VoiceOver has it, its row drawn in sight first.
fn button_node(v: &Entity<SettingsView>, cx: &mut VisualTestContext, id: &str) -> Node {
    let ix = v.read_with(cx, |v, _| button_of(v, id).0);
    v.update(cx, |v, cx| v.select(ix, cx));
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear());
    let node = v.read_with(cx, |v, _| button_of(v, id).1);
    let f = cx.update(|_, cx| v.read(cx).fragment(cx));
    f.nodes.iter().find(|(n, _)| n.0 == node).map(|(_, n)| n.clone()).unwrap_or_else(|| panic!("{id} isn't in the tree"))
}

/// The time's editor's buttons, and the one Return presses.
fn editor_buttons_now(v: &Entity<SettingsView>, cx: &mut VisualTestContext) -> (Vec<rows::RowButton>, usize) {
    v.read_with(cx, |v, _| match &v.rows()[stop_of(v, awake::EDIT_BUTTONS)].kind {
        Kind::Buttons { buttons, picked } => (buttons.clone(), *picked),
        k => panic!("{k:?}"),
    })
}

fn add_a_time_on(v: &Entity<SettingsView>, cx: &mut VisualTestContext) -> bool {
    v.read_with(cx, |v, _| matches!(&v.rows()[stop_of(v, "machines.time.add")].kind, Kind::Button { enabled: true, .. }))
}

#[gpui::test]
fn keep_awake_times_by_keys_are_added_changed_and_removed_each_saved_whole(cx: &mut TestAppContext) {
    let (f, board, v, cx) = air_page(cx, "awake-times", FixtureBoard::new());
    let air = "jamess-macbook-air";
    press(cx, "4");
    assert_eq!(time_ids(&v, cx), ["machines.time.add"], "schedule mode: no times yet, only Add a time…");
    let footer = v.read_with(cx, |v, _| v.rows().iter().any(|r| matches!(&r.kind, Kind::Note(t) if t == "In jamess-macbook-air's own time. Outside these times it sleeps as usual.")));
    assert!(footer, "Swift's footer, without \"not in Pointman Next yet\"");
    // Return on Add a time…: the editor under it as Swift's sheet starts, Mon–Fri 08:00 to 23:00, the keys on Monday
    go_to(&v, cx, "machines.time.add");
    press(cx, "enter");
    let mut want = vec!["machines.time.add"];
    want.extend(EDITOR);
    want.push(awake::EDIT_BUTTONS);
    assert_eq!(time_ids(&v, cx), want);
    let (buttons, picked) = editor_buttons_now(&v, cx);
    let titles: Vec<&str> = buttons.iter().map(|b| b.title.as_str()).collect();
    assert_eq!((titles, picked), (vec!["Cancel", "Save"], 1), "one row, Save picked; a new one has no Delete Time");
    assert_eq!(stop_now(&v, cx).as_deref(), Some("machines.edit.day.1"));
    assert!(!add_a_time_on(&v, cx), "Add a time… is dimmed while a time's editor is open");
    v.read_with(cx, |v, _| {
        assert!(matches!(&v.rows()[stop_of(v, "machines.edit.day.5")].kind, Kind::Toggle { title, on: true } if title == "Friday"));
        assert!(matches!(&v.rows()[stop_of(v, "machines.edit.day.6")].kind, Kind::Toggle { title, on: false } if title == "Saturday"));
    });
    assert_eq!((title_of(&v, cx, "machines.edit.from"), title_of(&v, cx, "machines.edit.to")), ("From 08:00".into(), "To 23:00".into()));
    // the page's own keys rest while it's open, as under Swift's sheet
    press(cx, "1");
    assert_eq!(mode_of(&board, air), next_board::awake::Mode::MODE_SCHEDULE);
    // Saturday on by Return on its switch, To back an hour by ←, nothing sent till it's saved
    go_to(&v, cx, "machines.edit.day.6");
    press(cx, "enter");
    go_to(&v, cx, "machines.edit.to");
    press(cx, "left left left left");
    assert_eq!(title_of(&v, cx, "machines.edit.to"), "To 22:00");
    assert!(v.read_with(cx, |v, cx| v.hints(cx)).contains(&("←→", "a quarter of an hour")));
    assert_eq!(acts(&f).len(), 1, "only the mode so far");
    // Return on To saves it (Swift's Return anywhere in the sheet): the times whole, the version read
    press(cx, "enter");
    assert_eq!(
        acts(&f)[1],
        r#"UpdateNodeSettings jamess-macbook-air keepAwake.windows {"keepAwake":{"windows":[{"days":["WEEKDAY_MON","WEEKDAY_TUE","WEEKDAY_WED","WEEKDAY_THU","WEEKDAY_FRI","WEEKDAY_SAT"],"from":"08:00","to":"22:00"}]}} version=v2"#
    );
    assert_eq!(time_ids(&v, cx), ["machines.time.0", "machines.time.add"], "the editor folded");
    assert_eq!(stop_now(&v, cx).as_deref(), Some("machines.time.0"), "the keys on the time it made");
    assert_eq!(title_of(&v, cx, "machines.time.0"), "Mon–Sat 08:00 to 22:00");
    // Return on it: its editor under it, with Delete Time; Monday off by Space, then Esc folds it away unsaved
    press(cx, "enter");
    let mut want = vec!["machines.time.0"];
    want.extend(EDITOR);
    want.extend([awake::EDIT_BUTTONS, "machines.time.add"]);
    assert_eq!(time_ids(&v, cx), want);
    // Cancel and Save on one row, Save in the accent as Let in and Approve, Delete Time at its far end (loupe)
    let (buttons, _) = editor_buttons_now(&v, cx);
    let looks: Vec<(&str, rows::ButtonRole, bool)> = buttons.iter().map(|b| (b.title.as_str(), b.role, b.end)).collect();
    assert_eq!(
        looks,
        [("Cancel", rows::ButtonRole::Plain, false), ("Save", rows::ButtonRole::Primary, false), ("Delete Time", rows::ButtonRole::Destructive, true)]
    );
    assert!(!add_a_time_on(&v, cx));
    press(cx, "space");
    assert!(v.read_with(cx, |v, _| matches!(&v.rows()[stop_of(v, "machines.edit.day.1")].kind, Kind::Toggle { on: false, .. })));
    // ←→ on the buttons' row pick one, as far as the row goes; the hint bar says so
    go_to(&v, cx, awake::EDIT_BUTTONS);
    assert!(v.read_with(cx, |v, cx| v.hints(cx)).contains(&("←→", "pick a button")));
    press(cx, "left");
    assert_eq!(editor_buttons_now(&v, cx).1, 0, "Cancel");
    press(cx, "left");
    assert_eq!(editor_buttons_now(&v, cx).1, 0, "the row's start");
    press(cx, "right right right");
    assert_eq!(editor_buttons_now(&v, cx).1, 2, "Delete Time, the row's end");
    assert_eq!(stop_now(&v, cx).as_deref(), Some(awake::EDIT_BUTTONS), "the keys stay on the row");
    press(cx, "escape");
    assert_eq!(time_ids(&v, cx), ["machines.time.0", "machines.time.add"]);
    assert_eq!(stop_now(&v, cx).as_deref(), Some("machines.time.0"), "Esc: the keys back on its row, still on the page");
    assert_eq!(acts(&f).len(), 2, "Esc sends nothing");
    assert_eq!(times_of(&board, air)[0].days, [1, 2, 3, 4, 5, 6]);
    // ⌫ on it removes it at once, as Swift's: the mask names them and none go; an Undo line in its place has the keys
    press(cx, "backspace");
    assert_eq!(acts(&f)[2], r#"UpdateNodeSettings jamess-macbook-air keepAwake.windows {"keepAwake":{}} version=v3"#);
    assert!(times_of(&board, air).is_empty());
    assert_eq!(time_ids(&v, cx), [awake::UNDO, "machines.time.add"]);
    assert_eq!(stop_now(&v, cx).as_deref(), Some(awake::UNDO));
    assert_eq!(title_of(&v, cx, awake::UNDO), "Removed Mon–Sat 08:00 to 22:00");
    assert!(v.read_with(cx, |v, cx| v.hints(cx)).contains(&("Return", "undo")));
    // Return on it puts it back where it was, saved whole again
    press(cx, "enter");
    assert_eq!(acts(&f)[3], acts(&f)[1].replace("version=v2", "version=v4"));
    assert_eq!(title_of(&v, cx, "machines.time.0"), "Mon–Sat 08:00 to 22:00");
    assert_eq!(time_ids(&v, cx), ["machines.time.0", "machines.time.add"], "the line goes once it's undone");
    assert_eq!(stop_now(&v, cx).as_deref(), Some("machines.time.0"));
    // removed again, then another change: the line goes, nothing put back
    press(cx, "backspace");
    assert_eq!(time_ids(&v, cx), [awake::UNDO, "machines.time.add"]);
    go_to(&v, cx, "machines.time.add");
    press(cx, "enter");
    assert!(!time_ids(&v, cx).contains(&awake::UNDO.to_string()), "opening an editor ends the Undo");
    press(cx, "escape");
    assert_eq!(acts(&f).len(), 5);
    // Esc with no editor open: back to the list, as before
    press(cx, "escape");
    assert_eq!(stop_now(&v, cx).as_deref(), Some("machines.list"));
}

#[gpui::test]
fn keep_awake_times_by_clicks_and_voiceover_switches_steppers_and_buttons(cx: &mut TestAppContext) {
    let (f, board, v, cx) = air_page(cx, "awake-times-ax", FixtureBoard::new());
    press(cx, "4");
    // a click on Add a time… (a button row) opens the editor, the keys on Monday
    assert!(ax(&v, cx, "machines.time.add", A11yAction::Click, None));
    assert_eq!(stop_now(&v, cx).as_deref(), Some("machines.edit.day.1"));
    // the days are switches named as Swift's day buttons are to VoiceOver
    let monday = ax_node(&v, cx, "machines.edit.day.1");
    assert_eq!((monday.role(), monday.label(), monday.toggled()), (Role::Switch, Some("Monday"), Some(Toggled::True)));
    // From and To are steppers: adjusted a quarter of an hour, or set as typed
    let from = ax_node(&v, cx, "machines.edit.from");
    assert_eq!((from.role(), from.label(), from.value()), (Role::SpinButton, Some("From"), Some("08:00")));
    assert!([A11yAction::Increment, A11yAction::Decrement, A11yAction::SetValue].iter().all(|a| from.supports_action(*a)));
    assert!(ax(&v, cx, "machines.edit.from", A11yAction::Increment, None));
    assert_eq!(ax_node(&v, cx, "machines.edit.from").value(), Some("08:15"));
    assert!(ax(&v, cx, "machines.edit.from", A11yAction::SetValue, Some("9:30")));
    assert!(ax(&v, cx, "machines.edit.from", A11yAction::SetValue, Some("half nine")));
    assert_eq!(ax_node(&v, cx, "machines.edit.from").value(), Some("09:30"), "not a time: kept as it was");
    assert!(ax(&v, cx, "machines.edit.to", A11yAction::SetValue, Some("24:00")));
    assert_eq!(ax_node(&v, cx, "machines.edit.to").value(), Some("24:00"), "To may end at midnight");
    // every day off: Save is dimmed and does nothing (Swift's `.disabled(days.isEmpty)`)
    for d in 1..=5 {
        assert!(ax(&v, cx, &format!("machines.edit.day.{d}"), A11yAction::Click, None));
    }
    let save = button_node(&v, cx, "machines.edit.save");
    assert_eq!((save.role(), save.label(), save.is_disabled()), (Role::Button, Some("Save"), true));
    // the row a group of its buttons, the picked one (Save) with the keys
    let row = ax_node(&v, cx, awake::EDIT_BUTTONS);
    assert_eq!((row.role(), row.label()), (Role::Group, Some("Cancel, Save")));
    assert!(button_node(&v, cx, "machines.edit.save").is_selected() == Some(true));
    press(cx, "enter");
    assert!(!ax_button(&v, cx, "machines.edit.save"), "a dimmed button can't be pressed");
    assert_eq!(acts(&f).len(), 1, "no days: nothing saved");
    // Wednesday back on by a click, then a click on Save
    assert!(ax(&v, cx, "machines.edit.day.3", A11yAction::Click, None));
    assert!(!button_node(&v, cx, "machines.edit.save").is_disabled());
    assert!(ax_button(&v, cx, "machines.edit.save"));
    assert_eq!(
        acts(&f)[1],
        r#"UpdateNodeSettings jamess-macbook-air keepAwake.windows {"keepAwake":{"windows":[{"days":["WEEKDAY_WED"],"from":"09:30","to":"24:00"}]}} version=v2"#
    );
    assert_eq!(times_of(&board, "jamess-macbook-air")[0].words(), "Wed 09:30 to 24:00");
    // a click on the time opens it; Add a time… can't open another meanwhile; Delete Time removes it at once
    assert!(ax(&v, cx, "machines.time.0", A11yAction::Click, None));
    let delete = button_node(&v, cx, "machines.edit.delete");
    assert_eq!((delete.role(), delete.label()), (Role::Button, Some("Delete Time")));
    assert!(ax_node(&v, cx, "machines.time.add").is_disabled());
    ax(&v, cx, "machines.time.add", A11yAction::Click, None);
    assert!(time_ids(&v, cx).contains(&"machines.edit.day.1".to_string()), "its editor still open");
    assert!(ax_button(&v, cx, "machines.edit.delete"));
    assert_eq!(acts(&f)[2], r#"UpdateNodeSettings jamess-macbook-air keepAwake.windows {"keepAwake":{}} version=v3"#);
    assert_eq!(time_ids(&v, cx), [awake::UNDO, "machines.time.add"]);
    // its Undo line, a button VoiceOver presses, puts it back
    let undo = ax_node(&v, cx, awake::UNDO);
    assert_eq!((undo.role(), undo.label()), (Role::Button, Some("Removed Wed 09:30 to 24:00")));
    assert!(ax(&v, cx, awake::UNDO, A11yAction::Click, None));
    assert_eq!(acts(&f)[3], acts(&f)[1].replace("version=v2", "version=v4"));
    assert_eq!(time_ids(&v, cx), ["machines.time.0", "machines.time.add"]);
    // Cancel folds a new one away unsaved
    assert!(ax(&v, cx, "machines.time.add", A11yAction::Click, None));
    assert!(ax_button(&v, cx, "machines.edit.cancel"));
    assert_eq!((time_ids(&v, cx), acts(&f).len()), (vec!["machines.time.0".to_string(), "machines.time.add".to_string()], 4));
}

#[gpui::test]
fn keep_awake_times_of_a_machine_you_didnt_approve_read_and_change_nothing(cx: &mut TestAppContext) {
    let mut fixture = FixtureBoard::new();
    fixture.workspace.role = next_board::pb::member::Role::ROLE_MEMBER;
    // nixos, online, on a schedule: nobody approved its key
    let mut nodes = fixture.nodes();
    let mut nixos = serde_json::to_value(&nodes[2]).unwrap();
    nixos["online"] = serde_json::json!(true);
    nixos["settings"] = serde_json::json!({"keepAwake": {"mode": "MODE_SCHEDULE", "windows": [
        {"days": ["WEEKDAY_MON", "WEEKDAY_TUE", "WEEKDAY_WED"], "from": "08:00", "to": "23:00"}
    ]}});
    nixos["settingsVersion"] = serde_json::json!("v1");
    nodes[2] = serde_json::from_value(nixos).unwrap();
    fixture.awake.nodes = Some(nodes);
    let (f, board) = shared(fixture);
    let (v, cx) = windowed(cx, "awake-times-member", board);
    v.update(cx, |v, cx| {
        v.show(Page::Machines, cx);
        v.enter_page(cx);
        let ix = stop_of(v, "machines.machine.nixos");
        v.select(ix, cx);
    });
    press(cx, "enter");
    assert_eq!(time_ids(&v, cx), ["machines.time.0", "machines.time.add"]);
    assert_eq!(title_of(&v, cx, "machines.time.0"), "Mon–Wed 08:00 to 23:00");
    assert!(v.read_with(cx, |v, _| matches!(&v.rows()[stop_of(v, "machines.time.add")].kind, Kind::Button { enabled: false, .. })), "dimmed, as Swift's section");
    go_to(&v, cx, "machines.time.0");
    press(cx, "enter");
    press(cx, "backspace");
    assert!(ax(&v, cx, "machines.time.add", A11yAction::Click, None));
    assert_eq!(time_ids(&v, cx), ["machines.time.0", "machines.time.add"], "no editor opens");
    assert!(acts(&f).is_empty(), "Return, ⌫ and a click send nothing: {:?}", acts(&f));
}

#[gpui::test]
fn check_for_updates_automatically_is_this_macs_own(cx: &mut TestAppContext) {
    cx.update(|cx| cx.set_global(rows::Updates { automatic: true, this_build: "0.0.0 (202611061200)".into(), status: "Not checked yet".into(), footer: "".into() }));
    let (fixture, board) = shared(FixtureBoard::new());
    let (v, cx) = windowed(cx, "updates-toggle", board.clone());
    let (role, label) = row_node(&v, cx, Page::General, "general.updates");
    assert_eq!((role, label.as_str()), (Role::Switch, "Check for updates automatically"));
    press(cx, "space");
    assert!(!board.borrow().mac_updates(), "off at once");
    assert!(matches!(v.read_with(cx, |v, _| v.rows()[stop_of(v, "general.updates")].kind.clone()), Kind::Toggle { on: false, .. }));
    assert_eq!(fixture.borrow().acts(), ["UpdateConfig on=mac-m4 app.mac.updates=false"], "on this Mac's own layer");
    press(cx, "enter");
    assert!(board.borrow().mac_updates());
    // core hasn't said this Mac's name: nothing sent, and it says why
    fixture.borrow_mut().config_device = None;
    press(cx, "space");
    assert!(board.borrow().mac_updates(), "nothing changed");
    assert_eq!(fixture.borrow().acts().len(), 2);
    assert_eq!(status(&v, cx).as_deref(), Some("Couldn't save that for this Mac: core hasn't said this Mac's name yet"));
}

#[gpui::test]
fn asked_from_outside_it_lands_on_the_page_with_the_search_cleared_unless_a_sheet_is_up(cx: &mut TestAppContext) {
    let (v, _) = open(cx, "open-page", "");
    v.update(cx, |v, cx| {
        v.show(Page::General, cx);
        v.enter_page(cx);
        v.set_query("zoom", cx);
        v.open_page(Page::Account, cx);
        assert_eq!(v.page(), Page::Account);
        assert_eq!(v.side(), Side::Pages, "the keys in the sidebar");
        assert!(v.query(cx).is_empty(), "the search cleared, so the sidebar lists the pages");
        // Today's sections' editor is a sheet: it stays up, and so does the page under it
        v.show(Page::General, cx);
        v.open_today(cx);
        v.open_page(Page::Account, cx);
        assert_eq!(v.page(), Page::General);
        assert!(v.editing().is_some());
    });
}

#[gpui::test]
fn it_opens_on_a_page_the_app_asks_for_once_then_the_account_again(cx: &mut TestAppContext) {
    cx.update(|cx| crate::open_on(Page::General, cx));
    let (v, _) = open(cx, "opens-on", "");
    v.read_with(cx, |v, _| assert_eq!(v.page(), Page::General));
    let (v, _) = open(cx, "opens-on-again", "");
    v.read_with(cx, |v, _| assert_eq!(v.page(), Page::Account, "used once"));
}

/// The window's title is its page's, as Swift's (`.navigationTitle(nav.page.title)`, SettingsView.swift:69): "General",
/// not "Settings", and it follows the page.
#[gpui::test]
fn its_window_is_titled_with_the_page_it_shows(cx: &mut TestAppContext) {
    let (v, cx) = windowed(cx, "window-title", next_board::fixture());
    let first = v.read_with(cx, |v, _| v.page());
    assert_eq!(cx.window_title().as_deref(), Some(first.title()));
    v.update(cx, |v, cx| {
        v.show(Page::General, cx);
        cx.notify();
    });
    cx.run_until_parked();
    assert_eq!(cx.window_title().as_deref(), Some("General"));
}

// dd-panes
/// Agents & Extensions has the Mac's "Let agents arrange my panes": a switch, on unless you've turned it off, saved for
/// every device (app.panes.agents), as Swift's AgentPanesSection.
#[gpui::test]
fn let_agents_arrange_my_panes_is_a_switch_saved_for_every_device(cx: &mut TestAppContext) {
    let (fixture, board) = shared(FixtureBoard::new());
    let (v, cx) = windowed(cx, "agents-panes", board.clone());
    let (role, label) = row_node(&v, cx, Page::Agents, "agents.panes");
    assert_eq!((role, label.as_str()), (Role::Switch, "Let agents arrange my panes"));
    assert!(matches!(v.read_with(cx, |v, _| v.rows()[stop_of(v, "agents.panes")].kind.clone()), Kind::Toggle { on: true, .. }), "unset is on");
    press(cx, "space");
    assert!(!board.borrow().panes_agents(), "off at once");
    assert!(matches!(v.read_with(cx, |v, _| v.rows()[stop_of(v, "agents.panes")].kind.clone()), Kind::Toggle { on: false, .. }));
    assert_eq!(fixture.borrow().acts(), ["UpdateConfig app.panes.agents=false"], "every device's: no layer of its own");
    press(cx, "space");
    assert!(board.borrow().panes_agents());
}

#[gpui::test]
fn appearance_has_the_vignette_and_the_panes_bar_and_opacity_as_the_macs(cx: &mut TestAppContext) {
    use next_board::PaneBar;
    let mut f = FixtureBoard::new();
    f.look_config.bar = PaneBar::Hidden;
    let (fixture, board) = shared(f);
    let (v, cx) = windowed(cx, "appearance-look", board.clone());
    v.update(cx, |v, cx| v.show(Page::Appearance, cx));
    let ids: Vec<String> = v.read_with(cx, |v, _| v.rows().iter().filter_map(|r| r.id.clone()).collect());
    assert_eq!(ids, ["appearance.theme", "appearance.vignette", "appearance.pane-bar", "appearance.pane-opacity", "appearance.pane-blur"], "Theme, Scene, Panes");
    let words: Vec<String> = v.read_with(cx, |v, _| {
        v.rows()
            .iter()
            .filter_map(|r| match &r.kind {
                Kind::Section(t) => Some(format!("# {t}")),
                Kind::Note(t) => Some(t.clone()),
                _ => None,
            })
            .collect()
    });
    assert_eq!(&words[2..], [
        "# Scene".to_string(),
        "# Panes".into(),
        "Below 100%, the theme's backdrop shows through panes. These follow you to each of your devices and to ~/.config/pointman/app.toml, unless a group's or a device's file there sets one.".into(),
    ]);
    // the bar: James's Hidden picked, in the Mac's words; → goes round to Always
    assert_eq!(row_node(&v, cx, Page::Appearance, "appearance.pane-bar"), (Role::RadioGroup, "Pane bar".into()));
    assert_eq!(options(&v, cx), [("Always".to_string(), false), ("On hover".into(), false), ("Hidden".into(), true)]);
    press(cx, "right");
    assert_eq!(board.borrow().look_config().bar, PaneBar::Always, "shown at once");
    press(cx, "right");
    assert_eq!(fixture.borrow().acts(), ["UpdateConfig app.panes.bar=\"always\"", "UpdateConfig app.panes.bar=\"hover\""]);
    // the vignette: off, as it's always been; → twice is 10%, saved once it rests; down to 0%, not the opacities' 10%
    let slider = |v: &Entity<SettingsView>, cx: &mut VisualTestContext, id: &str| {
        let (role, label) = row_node(v, cx, Page::Appearance, id);
        let ix = v.read_with(cx, |v, _| stop_of(v, id));
        let f = cx.update(|_, cx| v.read(cx).fragment(cx));
        let n = f.nodes.iter().find(|(n, _)| n.0 == A_ROW0 + ix as u64).unwrap().1.clone();
        (role, label, n.value().map(str::to_string), n.description().map(str::to_string), n.min_numeric_value())
    };
    assert_eq!(
        slider(&v, cx, "appearance.vignette"),
        (Role::Slider, "Vignette".into(), Some("0%".into()), Some("Darker toward the window's edges, for glasses".into()), Some(0.))
    );
    press(cx, "right");
    press(cx, "right");
    assert_eq!(slider(&v, cx, "appearance.vignette").2.as_deref(), Some("10%"));
    assert_eq!(fixture.borrow().acts().len(), 2, "held keys are one change");
    cx.executor().advance_clock(OPACITY_REST);
    cx.run_until_parked();
    assert_eq!(fixture.borrow().acts()[2], "UpdateConfig app.vignette=0.1");
    assert_eq!(board.borrow().look_config().vignette, 0.1);
    for _ in 0..4 {
        press(cx, "left");
    }
    cx.executor().advance_clock(OPACITY_REST);
    cx.run_until_parked();
    assert_eq!((fixture.borrow().acts()[3].as_str(), board.borrow().look_config().vignette), ("UpdateConfig app.vignette=0.0", 0.));
    // the panes' opacity: solid, app.toml's default; ← once is 95%
    assert_eq!(slider(&v, cx, "appearance.pane-opacity"), (Role::Slider, "Pane opacity".into(), Some("100%".into()), None, Some(10.)));
    press(cx, "left");
    cx.executor().advance_clock(OPACITY_REST);
    cx.run_until_parked();
    assert_eq!(fixture.borrow().acts()[4], "UpdateConfig app.panes.opacity=0.95");
    assert_eq!(board.borrow().look_config().opacity, 0.95);
    assert_eq!(board.borrow().terminal_config().opacity, 1., "the terminals' own stays");
    // found by their keys, as the Mac's search finds them
    v.update(cx, |v, cx| {
        for (words, id) in [("app.vignette", "appearance.vignette"), ("app.panes.bar", "appearance.pane-bar"), ("see-through glass", "appearance.pane-opacity")] {
            v.set_query(words, cx);
            assert_eq!(v.hits(), vec![id], "{words}");
        }
    });
}

/// VEL-105 (velocity's stills): `settings-awake` opens on the machine kept awake on a schedule with its time's editor
/// VEL-154: POINTMAN_NEXT_OPEN=settings-mcp-header, for the still: Agents, Add MCP Server's form signing in with an
/// Authorization header, the question ⌫ on it asks up, nothing removed.
#[gpui::test]
fn the_mcp_header_launch_shows_the_headers_question(cx: &mut TestAppContext) {
    let f = std::rc::Rc::new(std::cell::RefCell::new(FixtureBoard::new()));
    let board: SharedBoard = f.clone();
    cx.update(|cx| {
        crate::open_on(Page::Agents, cx);
        crate::open_then(crate::Then::McpHeaderAsk, cx);
    });
    let (v, cx) = windowed_at(cx, "mcp-header-launch", board, gpui::size(gpui::px(720.), gpui::px(600.)));
    cx.update(|window, cx| window.draw(cx).clear());
    assert_eq!(v.read_with(cx, |v, _| v.removing_secret()), Some(0), "the header's question up");
    assert_eq!(stop_now(&v, cx).as_deref(), Some("mcp.edit.secret.0.value"), "over its from row");
    assert_eq!(v.read_with(cx, |v, _| v.mcp_form().map(|f| f.draft.secrets.len())), Some(1), "nothing removed");
    let tree = cx.update(|_, cx| v.read(cx).fragment(cx));
    let asked: Vec<String> = tree.nodes.iter().filter(|(_, n)| n.role() == Role::Dialog).filter_map(|(_, n)| n.label().map(str::to_string)).collect();
    assert_eq!(asked, ["Remove the header Authorization?"]);
}

/// in sight, Times at the list's top (a reveal right after a rebuild can't scroll there: those rows have no height
/// until they're drawn). The page keeps its place as it's drawn again: Storage measured as it opens, a day turned on.
#[gpui::test]
fn the_keep_awake_launch_shows_the_times_editor_and_a_change_keeps_the_place(cx: &mut TestAppContext) {
    let f = std::rc::Rc::new(std::cell::RefCell::new(FixtureBoard::new()));
    let board: SharedBoard = f.clone();
    // the Air on a schedule with no times yet, as POINTMAN_NEXT_SCHEDULE=1 gives the stills one with a time
    let schedule = next_board::awake::Edit::Mode(next_board::awake::Mode::MODE_SCHEDULE);
    board.borrow_mut().keep_awake("jamess-macbook-air", schedule).unwrap();
    cx.update(|cx| {
        crate::open_on(Page::Machines, cx);
        crate::open_then(crate::Then::AwakeTime, cx);
    });
    // 720 × 600 from the first frame, as the app's window opens (`windowed_at`)
    let (v, cx) = windowed_at(cx, "awake-launch", board, gpui::size(gpui::px(720.), gpui::px(600.)));
    let monday_in_sight = |v: &Entity<SettingsView>, cx: &mut VisualTestContext, when: &str| {
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear());
        cx.update(|window, cx| window.draw(cx).clear());
        v.read_with(cx, |v, _| {
            let ix = stop_of(v, "machines.edit.day.1");
            let b = v.rects.borrow().get(&(A_ROW0 + ix as u64)).copied();
            assert!(b.is_some_and(|b| b.origin.y < gpui::px(540.)), "{when}: Monday's row is {b:?}, not in sight");
        });
    };
    assert_eq!(stop_now(&v, cx).as_deref(), Some("machines.edit.day.1"), "a new time's editor, the keys on Monday");
    monday_in_sight(&v, cx, "as it opens");
    // Times at the list's very top, its header's space above it scrolled past: no empty band under the title (loupe)
    v.read_with(cx, |v, _| {
        let ix = v.rows().iter().position(|r| matches!(&r.kind, Kind::Section(t) if t == "Times")).unwrap();
        let rects = v.rects.borrow();
        let (times, body) = (rects.get(&(A_ROW0 + ix as u64)).copied().unwrap(), rects.get(&A_BODY).copied().unwrap());
        let above = body.origin.y - times.origin.y;
        assert!((above - gpui::px(Space::XL + Space::XS)).abs() < gpui::px(1.), "Times' header row starts {above:?} above the list");
    });
    // scrolled from its top, so a line under the title: what has scrolled up goes under it, not cut off at it
    let title_edge = |v: &Entity<SettingsView>, cx: &mut VisualTestContext| {
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear());
        v.read_with(cx, |v, _| {
            let rects = v.rects.borrow();
            (rects.get(&A_TITLE_EDGE).copied(), rects.get(&A_BODY).copied().unwrap())
        })
    };
    let (edge, body) = title_edge(&v, cx);
    assert!(
        edge.is_some_and(|e| e.origin == body.origin && e.size.width == body.size.width && e.size.height == gpui::px(1.)),
        "as it opens, scrolled to Times: the line under the title is {edge:?}, the list {body:?}"
    );
    go_to(&v, cx, "machines.edit.day.6");
    press(cx, "enter");
    v.read_with(cx, |v, _| {
        assert!(matches!(&v.rows()[stop_of(v, "machines.edit.day.6")].kind, Kind::Toggle { on: true, .. }), "Saturday on");
    });
    monday_in_sight(&v, cx, "after Saturday's turned on");
    // the wheel up to the page's top takes the line away, and a little way down brings it back. Rows above what's been
    // drawn have no height yet (the page opened at Times), so one turn goes up only as far as the drawn rows reach,
    // short of the top: turns of 400 px, each drawn, until it's there, the line staying till then
    let wheel = |cx: &mut VisualTestContext, at: gpui::Point<gpui::Pixels>, dy: f32| {
        cx.simulate_event(gpui::ScrollWheelEvent {
            position: at,
            delta: gpui::ScrollDelta::Pixels(gpui::point(gpui::px(0.), gpui::px(dy))),
            ..Default::default()
        });
    };
    let at_top = |v: &Entity<SettingsView>, cx: &mut VisualTestContext| {
        v.read_with(cx, |v, _| {
            let top = v.list.logical_scroll_top();
            (top.item_ix == 0 && top.offset_in_item == gpui::px(0.), top)
        })
    };
    let middle = body.center();
    for turn in 1.. {
        wheel(cx, middle, 400.);
        let (edge, _) = title_edge(&v, cx);
        let (there, top) = at_top(&v, cx);
        if there {
            assert_eq!(edge, None, "at the page's top: no line under the title");
            break;
        }
        assert!(edge.is_some(), "turn {turn}, at {top:?}, not yet the top: the line stays");
        assert!(turn < 20, "20 turns of the wheel up and the page isn't at its top: {top:?}");
    }
    wheel(cx, middle, -40.);
    let (edge, _) = title_edge(&v, cx);
    assert!(edge.is_some(), "40 px down from the top: the line is back");
    // the keys up the page: ↑ onto a section's first row brings its header along, under the title
    // with its own space above it scrolled past, not the row alone under the line; ↑ onto the page's first row, the
    // page's top (the machine's name and status), and the line goes. From the editor's foot, so the list is well down.
    let drawn = |cx: &mut VisualTestContext| {
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear());
    };
    go_to(&v, cx, "machines.edit.day.7");
    drawn(cx);
    go_to(&v, cx, "machines.mode.working");
    drawn(cx);
    v.read_with(cx, |v, _| {
        let keep = v.rows().iter().position(|r| matches!(&r.kind, Kind::Section(t) if t == "Keep awake")).unwrap();
        assert!(v.list.logical_scroll_top().item_ix > keep, "Keep awake's header scrolled out of sight above the list first");
    });
    press(cx, "up");
    assert_eq!(stop_now(&v, cx).as_deref(), Some("machines.mode.off"), "↑ from While agents work");
    let (edge, body) = title_edge(&v, cx);
    v.read_with(cx, |v, _| {
        let keep = v.rows().iter().position(|r| matches!(&r.kind, Kind::Section(t) if t == "Keep awake")).unwrap();
        let header = v.rects.borrow().get(&(A_ROW0 + keep as u64)).copied();
        let above = header.map(|h| body.origin.y - h.origin.y);
        assert!(
            above.is_some_and(|a| (a - gpui::px(Space::XL + Space::XS)).abs() < gpui::px(1.)),
            "↑ onto Off: Keep awake's header is {header:?}, {above:?} above the list {body:?}, not just under the title"
        );
    });
    assert!(edge.is_some(), "Off's header at the top, the page's head above it: still scrolled, the line stays");
    let (first, second) = v.read_with(cx, |v, _| {
        let stops = v.stops();
        let id = |i: usize| v.rows()[stops[i]].id.clone().unwrap();
        (id(0), id(1))
    });
    go_to(&v, cx, &second);
    drawn(cx);
    press(cx, "up");
    assert_eq!(stop_now(&v, cx), Some(first.clone()), "↑ onto the page's first row, {first}");
    let (edge, _) = title_edge(&v, cx);
    let (there, top) = at_top(&v, cx);
    assert!(there, "↑ onto the page's first row: the page's top, not {top:?}");
    assert_eq!(edge, None, "↑ onto the page's first row: no line under the title");
}

// ---- EXT-190: an installed extension's own page

/// The fixture with ambient installed, its page showing Appearance's two panes' settings and its own movie, scene and
/// sound.
fn with_ambient() -> (std::rc::Rc<std::cell::RefCell<FixtureBoard>>, SharedBoard) {
    let mut f = FixtureBoard::new();
    let page = serde_json::json!({"title": "Ambient", "keys": ["app.panes.opacity", "app.panes.blur", "movie", "scene", "sound"]});
    f.extensions.push(ext_pages::ambient(page));
    shared(f)
}

/// The view on `board`, not in a window.
fn open_on(cx: &mut TestAppContext, name: &str, board: SharedBoard) -> Entity<SettingsView> {
    let file = scratch_file(name);
    ensure(&file);
    std::fs::write(&file, "").unwrap();
    cx.update(|cx| next_theme::install(cx, "night"));
    cx.update(|cx| view_with(board, file, cx))
}

#[gpui::test]
fn no_extension_page_unless_one_declares_it(cx: &mut TestAppContext) {
    let (v, _) = open(cx, "ext-none", "");
    v.read_with(cx, |v, _| assert_eq!(v.all_pages(), Page::ALL.to_vec(), "the fixture's extensions declare none"));
}

#[gpui::test]
fn ambients_page_comes_after_advanced_with_its_rows(cx: &mut TestAppContext) {
    let (_, board) = with_ambient();
    let v = open_on(cx, "ext-page", board);
    v.update(cx, |v, cx| {
        assert_eq!(v.all_pages().last(), Some(&Page::Extension(0)));
        assert_eq!(v.page_title(Page::Extension(0)), "Ambient");
        v.show(Page::Advanced, cx);
        v.step_page(1, cx);
        assert_eq!(v.page(), Page::Extension(0), "⌃Tab from Advanced");
        v.step_page(1, cx);
        assert_eq!(v.page(), Page::Account, "and round");
        v.step_page(-1, cx);
        let ids: Vec<_> = v.rows().iter().filter_map(|r| r.id.clone()).collect();
        assert_eq!(ids, ["ext.ambient.app.panes.opacity", "ext.ambient.app.panes.blur", "ext.ambient.movie", "ext.ambient.scene", "ext.ambient.sound"]);
        // a search lands on its row
        v.set_query("scene", cx);
        assert_eq!(v.hits(), vec!["ext.ambient.scene"]);
        v.go_found(cx);
        assert_eq!((v.page(), v.stop_id()), (Page::Extension(0), Some("ext.ambient.scene")));
    });
}

#[gpui::test]
fn its_app_rows_are_appearances_own_values(cx: &mut TestAppContext) {
    let (fixture, board) = with_ambient();
    let v = open_on(cx, "ext-shared", board.clone());
    let value = |v: &SettingsView, id: &str| match &v.rows()[stop_of(v, id)].kind {
        Kind::Slider { value, .. } => *value,
        k => panic!("{k:?}"),
    };
    // moved on ambient's page: saved to app.panes.blur, and Appearance's Pane blur shows it
    v.update(cx, |v, cx| {
        v.show(Page::Extension(0), cx);
        v.enter_page(cx);
        v.select(stop_of(v, "ext.ambient.app.panes.blur"), cx);
        assert!(v.change(1, cx));
        assert!(v.change(1, cx));
        assert_eq!(value(v, "ext.ambient.app.panes.blur"), 0.1, "shown as it moves");
    });
    cx.executor().advance_clock(OPACITY_REST);
    cx.run_until_parked();
    assert_eq!(fixture.borrow().acts(), ["UpdateConfig app.panes.blur=0.1"], "once it rests, to the built-in key");
    assert_eq!(board.borrow().look_config().blur, 0.1);
    v.update(cx, |v, cx| {
        v.show(Page::Appearance, cx);
        assert_eq!(value(v, "appearance.pane-blur"), 0.1, "Appearance's slider has it");
        // and the other way: Appearance's Pane opacity moved shows on ambient's page
        v.enter_page(cx);
        v.select(stop_of(v, "appearance.pane-opacity"), cx);
        assert!(v.change(-1, cx));
        v.show(Page::Extension(0), cx);
        assert_eq!(value(v, "ext.ambient.app.panes.opacity"), 0.95, "while it moves too");
    });
    cx.executor().advance_clock(OPACITY_REST);
    cx.run_until_parked();
    assert_eq!(fixture.borrow().acts().last().map(String::as_str), Some("UpdateConfig app.panes.opacity=0.95"));
    v.read_with(cx, |v, _| assert_eq!(value(v, "ext.ambient.app.panes.opacity"), 0.95));
}

#[gpui::test]
fn its_own_rows_write_app_ext_ambient_keys(cx: &mut TestAppContext) {
    let (fixture, board) = with_ambient();
    let v = open_on(cx, "ext-writes", board.clone());
    v.update(cx, |v, cx| {
        let notifications = v.settings().notifications.clone();
        v.show(Page::Extension(0), cx);
        v.enter_page(cx);
        // the switch
        v.select(stop_of(v, "ext.ambient.sound"), cx);
        v.activate(None, cx);
        assert!(matches!(v.rows()[stop_of(v, "ext.ambient.sound")].kind, Kind::Toggle { on: true, .. }));
        assert_eq!(v.settings().notifications, notifications, "not the notifications' switch");
        // the choice: its word, not its title
        v.select(stop_of(v, "ext.ambient.scene"), cx);
        assert!(v.change(1, cx));
        assert!(matches!(&v.rows()[stop_of(v, "ext.ambient.scene")].kind, Kind::Choice { current: 1, .. }));
        // the field: typed, then Return; Esc leaves it as it was
        v.select(stop_of(v, "ext.ambient.movie"), cx);
        v.activate(None, cx);
        assert_eq!(v.ext_typing(), Some("ext.ambient.movie"));
        v.ext_field.update(cx, |f, cx| f.set_text("/m/rain.mp4", cx));
        v.ext_leave_field(true, 0, cx);
        assert!(matches!(&v.rows()[stop_of(v, "ext.ambient.movie")].kind, Kind::Field { value, .. } if value == "/m/rain.mp4"));
        v.activate(None, cx);
        v.ext_field.update(cx, |f, cx| f.set_text("/m/sea.mp4", cx));
        v.ext_leave_field(false, 0, cx);
        assert_eq!(v.ext_typing(), None);
    });
    assert_eq!(fixture.borrow().acts(), [
        "UpdateConfig app.ext.ambient.sound=true",
        r#"UpdateConfig app.ext.ambient.scene="sea""#,
        r#"UpdateConfig app.ext.ambient.movie="/m/rain.mp4""#,
    ]);
    assert_eq!(board.borrow().config_value("app.ext.ambient.movie"), Some(serde_json::json!("/m/rain.mp4")), "what the backdrop reads");
}

// ---- EXT-182: an extension's page as a pane of its own

#[gpui::test]
fn its_pane_and_settings_show_one_value_each_following_the_other(cx: &mut TestAppContext) {
    let (fixture, board) = with_ambient();
    let settings = open_on(cx, "ext-pane-settings", board.clone());
    let file = scratch_file("ext-pane");
    ensure(&file);
    std::fs::write(&file, "").unwrap();
    let pane = cx.update(|cx| pane_with(board.clone(), file, "ambient", cx));
    let ids = |v: &SettingsView| v.rows().iter().filter_map(|r| r.id.clone()).collect::<Vec<_>>();
    let slider = |v: &SettingsView, id: &str| match &v.rows()[stop_of(v, id)].kind {
        Kind::Slider { value, .. } => *value,
        k => panic!("{k:?}"),
    };
    let picked = |v: &SettingsView, id: &str| match &v.rows()[stop_of(v, id)].kind {
        Kind::Choice { current, .. } => *current,
        k => panic!("{k:?}"),
    };
    settings.update(cx, |v, cx| v.show(Page::Extension(0), cx));
    let shown = settings.read_with(cx, |v, _| ids(v));
    pane.read_with(cx, |v, _| {
        assert_eq!((v.pane_extension(), v.page(), v.pane_title().as_str()), (Some("ambient"), Page::Extension(0), "Ambient"));
        assert_eq!(v.side(), Side::Page, "a pane has no sidebar to be in");
        assert_eq!(ids(v), shown, "the same rows as its page in Settings");
    });
    // a live board says it changed once it's written (config_writes.rs: shared.changed()); the fixture is told so
    let told = |cx: &mut TestAppContext| {
        fixture.borrow_mut().set_status("ch_1", vec![]);
        cx.executor().advance_clock(FOLLOW);
        cx.run_until_parked();
    };
    // Pane blur moved in the pane: one value, app.panes.blur, and Settings follows (its page and Appearance's)
    pane.update(cx, |v, cx| {
        v.select(stop_of(v, "ext.ambient.app.panes.blur"), cx);
        assert!(v.change(1, cx));
    });
    cx.executor().advance_clock(OPACITY_REST);
    cx.run_until_parked();
    assert_eq!(fixture.borrow().acts(), ["UpdateConfig app.panes.blur=0.05"]);
    told(cx);
    settings.update(cx, |v, cx| {
        assert_eq!(slider(v, "ext.ambient.app.panes.blur"), 0.05, "Settings' ambient page follows the pane");
        v.show(Page::Appearance, cx);
        assert_eq!(slider(v, "appearance.pane-blur"), 0.05, "and Appearance's Pane blur");
        // and the other way: a scene picked in Settings shows in the pane
        v.show(Page::Extension(0), cx);
        v.enter_page(cx);
        v.select(stop_of(v, "ext.ambient.scene"), cx);
        assert!(v.change(1, cx));
    });
    assert_eq!(fixture.borrow().acts().last().map(String::as_str), Some(r#"UpdateConfig app.ext.ambient.scene="sea""#));
    told(cx);
    pane.read_with(cx, |v, _| assert_eq!(picked(v, "ext.ambient.scene"), 1, "the pane follows Settings"));
}

/// VEL-227: a pane's row with the keys is tinted only while the pane has them: a click in another pane (the focus
/// going) draws it untinted, still on its row for when the keys come back.
#[gpui::test]
fn a_panes_row_is_tinted_only_while_the_pane_has_the_keys(cx: &mut TestAppContext) {
    let (_, board) = with_ambient();
    let file = scratch_file("ext-pane-keyed");
    ensure(&file);
    std::fs::write(&file, "").unwrap();
    cx.update(|cx| next_theme::install(cx, "night"));
    let (host, cx) = cx.add_window_view(|_, cx| Host(pane_with(board, file.clone(), "ambient", cx)));
    let v = host.read_with(cx, |h, _| h.0.clone());
    let drawn = |cx: &mut VisualTestContext| cx.update(|window, cx| window.draw(cx).clear());
    cx.update(|window, cx| v.update(cx, |v, cx| v.take_keys(window, cx)));
    drawn(cx);
    v.read_with(cx, |v, _| assert!(v.stop.is_some() && v.keyed, "with the keys: tinted"));
    cx.update(|window, _| window.blur());
    drawn(cx);
    v.read_with(cx, |v, _| assert!(v.stop.is_some() && !v.keyed, "without: untinted, its row kept"));
}

#[gpui::test]
fn a_pane_never_takes_the_page_a_new_settings_window_opens_on(cx: &mut TestAppContext) {
    let (_, board) = with_ambient();
    cx.update(|cx| crate::open_on(Page::Keys, cx));
    let file = scratch_file("ext-pane-opens");
    ensure(&file);
    std::fs::write(&file, "").unwrap();
    cx.update(|cx| next_theme::install(cx, "night"));
    let pane = cx.update(|cx| pane_with(board.clone(), file, "ambient", cx));
    pane.read_with(cx, |v, _| assert_eq!(v.page(), Page::Extension(0)));
    let settings = open_on(cx, "ext-pane-then-settings", board);
    settings.read_with(cx, |v, _| assert_eq!(v.page(), Page::Keys, "still Settings' own"));
}
