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
        assert_eq!(v.stop_id(), Some("general.notifications"));
        v.move_stop(1, cx);
        assert_eq!(v.stop_id(), Some("general.zoom"));
        v.move_stop(1, cx);
        assert_eq!(v.stop_id(), Some("general.vim"));
        v.move_stop(1, cx);
        assert_eq!(v.stop_id(), Some("general.vim"), "the last stays");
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
        assert!(!v.settings().notifications);
        v.move_stop(1, cx);
        assert!(v.change(1, cx));
        assert_eq!(v.settings().zoom, 1.125);
        v.show(Page::Appearance, cx);
        v.enter_page(cx);
        v.set_theme("day", cx);
    });
    let s = Settings::load_from(&file);
    assert!(!s.notifications);
    assert_eq!(s.zoom, 1.125);
    assert_eq!(s.theme, "day");
    assert!(std::fs::read_to_string(&file).unwrap().contains("# yours"));
    cx.update(|cx| assert_eq!(palette(cx).id, "day"));
}

#[gpui::test]
fn the_vim_keys_switch_goes_to_the_file_and_keeps_the_rest(cx: &mut TestAppContext) {
    let (v, file) = open(cx, "vim", "# yours\nzoom = 1.5\n[keys]\ngo.inbox = [\"opt+cmd+9\"]\n");
    v.update(cx, |v, cx| {
        v.show(Page::General, cx);
        v.enter_page(cx);
        while v.stop_id() != Some("general.vim") {
            v.move_stop(1, cx);
        }
        assert!(matches!(v.rows()[v.stop.unwrap()].kind, Kind::Toggle { on: false, .. }), "off unless turned on");
        v.activate(None, cx);
        assert!(v.settings().vim);
        assert!(v.settings().notifications, "only its own switch");
    });
    let s = Settings::load_from(&file);
    assert!(s.vim);
    assert_eq!((s.zoom, s.keys["go.inbox"].clone()), (1.5, vec!["opt+cmd+9".to_string()]));
    assert!(std::fs::read_to_string(&file).unwrap().contains("# yours"));
    v.update(cx, |v, cx| v.activate(None, cx));
    assert!(!Settings::load_from(&file).vim, "and off again");
    v.update(cx, |v, cx| {
        v.set_query("vim", cx);
        assert_eq!(v.hits()[0], "general.vim", "a search finds it");
    });
}

#[gpui::test]
fn a_recorded_key_is_saved_and_a_clash_is_not(cx: &mut TestAppContext) {
    let (v, file) = open(cx, "keys", "");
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
    assert_eq!(Settings::load_from(&file).keys["go.inbox"], vec!["ctrl+opt+cmd+i"]);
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
    assert!(!Settings::load_from(&file).keys.contains_key("view.sidebar"));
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
        let ix = stop_of(v, "general.notifications");
        assert!(v.act(&req(A_ROW0 + ix as u64, A11yAction::Click, None), cx));
        assert!(!v.settings().notifications);
        assert!(v.act(&req(A_OPTION0 + 10, A11yAction::Click, None), cx));
        assert_eq!(v.settings().zoom, 2.0);
        v.show(Page::Keys, cx);
        let ix = v.rows().iter().position(|r| matches!(&r.kind, Kind::Key { action, .. } if action == "go.inbox")).unwrap();
        assert!(v.act(&req(A_ROW0 + ix as u64, A11yAction::SetValue, Some("opt+cmd+9")), cx));
        assert!(v.act(&req(A_SEARCH, A11yAction::SetValue, Some("zoom")), cx));
        assert_eq!(v.hits()[0], "general.zoom");
        assert!(!v.act(&req(42, A11yAction::Click, None), cx), "not ours");
    });
    assert_eq!(Settings::load_from(&file).keys["go.inbox"], vec!["opt+cmd+9"]);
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
