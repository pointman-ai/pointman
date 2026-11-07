use super::*;
use gpui::{TestAppContext, VisualTestContext};

fn open(cx: &mut TestAppContext) -> (Entity<WorkflowsView>, &mut VisualTestContext) {
    cx.update(|cx| {
        next_theme::install(cx, "night");
        next_ui::text_input::bind_keys(cx);
    });
    let (v, cx) = cx.add_window_view(|_, cx| {
        let v = view(next_board::fixture(), cx);
        // a test's own window: the view is its root
        v.update(cx, |v, _| v.now = 1_794_040_000); // 2026-11-07T09:06:40Z
        WorkflowsHost(v)
    });
    let inner = v.read_with(cx, |h, _| h.0.clone());
    cx.update(|window, cx| window.focus(&inner.focus_handle(cx)));
    cx.run_until_parked();
    (inner, cx)
}

/// the test window's root: the view, drawn
struct WorkflowsHost(Entity<WorkflowsView>);
impl Render for WorkflowsHost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child(self.0.clone())
    }
}

#[gpui::test]
fn it_lists_the_workflows_and_opens_the_first_with_a_graph(cx: &mut TestAppContext) {
    let (v, cx) = open(cx);
    v.read_with(cx, |v, _| {
        assert_eq!(v.rows.len(), 14);
        assert_eq!(v.shown.len(), 14);
        let o = v.open.as_ref().unwrap();
        assert_eq!(o.name, "canary");
        assert_eq!(o.page, Page::Steps);
        assert_eq!(o.subtitle(), "Canary · On · revision 2 · runs as @\u{2060}james");
        assert_eq!(o.layout.as_ref().unwrap().columns.len(), 6);
        assert!(o.runs.is_empty());
    });
}

#[gpui::test]
fn keys_move_open_and_page(cx: &mut TestAppContext) {
    let (v, cx) = open(cx);
    cx.simulate_keystrokes("j j");
    v.read_with(cx, |v, _| assert_eq!(v.selected().unwrap().name, "daily-dead-code-cleanup"));
    cx.simulate_keystrokes("k enter");
    v.read_with(cx, |v, _| {
        assert_eq!(v.open.as_ref().unwrap().name, "cve-scan-fix");
        assert_eq!(v.area, Area::Detail);
    });
    // on the graph: l moves along the columns from the trigger
    cx.simulate_keystrokes("l l");
    v.read_with(cx, |v, _| {
        let o = v.open.as_ref().unwrap();
        assert_eq!(o.state.selected.as_deref(), Some("scan"));
        assert!(o.state.zoomed);
    });
    cx.simulate_keystrokes("enter d");
    v.read_with(cx, |v, _| {
        let s = &v.open.as_ref().unwrap().state;
        assert!(s.details && !s.show_data);
    });
    // ctrl-tab: Runs; j picks the next run; space unfolds its event
    cx.simulate_keystrokes("ctrl-tab j space");
    v.read_with(cx, |v, _| {
        let o = v.open.as_ref().unwrap();
        assert_eq!(o.page, Page::Runs);
        assert_eq!(o.run, 1);
        assert!(o.run_events.contains(&1));
        assert_eq!(o.trace().unwrap().outcome("scan", None), Some("failed"));
    });
    // g g on Runs: the newest run, not the graph's trigger
    cx.simulate_keystrokes("g g");
    v.read_with(cx, |v, _| assert_eq!(v.open.as_ref().unwrap().run, 0));
    // Esc: back to the list, where g g is the top
    cx.simulate_keystrokes("escape g g");
    v.read_with(cx, |v, _| {
        assert_eq!(v.area, Area::List);
        assert_eq!(v.cursor, 0);
    });
    // r: a workflow's runs
    cx.simulate_keystrokes("shift-g");
    v.read_with(cx, |v, _| assert_eq!(v.selected().unwrap().name, "spark-pr-cleanup"));
    cx.simulate_keystrokes("space");
    v.read_with(cx, |v, _| assert!(v.status.contains("isn't built yet"), "{}", v.status));
}

#[gpui::test]
fn typing_in_the_list_searches(cx: &mut TestAppContext) {
    let (v, cx) = open(cx);
    // a letter that isn't one of the list's keys starts a search
    cx.simulate_keystrokes("c a n");
    v.read_with(cx, |v, cx| {
        assert_eq!(v.search.read(cx).value(), "can");
        assert_eq!(v.area, Area::Search);
        assert_eq!(v.shown.len(), 2, "canary, and cve-scan-fix");
    });
    // Esc clears the search and keeps the keys there; Esc on the empty search gives them back
    cx.simulate_keystrokes("escape");
    v.read_with(cx, |v, _| {
        assert_eq!(v.area, Area::Search);
        assert_eq!(v.shown.len(), 14);
    });
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    v.read_with(cx, |v, _| assert_eq!(v.area, Area::List));
    // `/` and then any letter, keys too
    cx.simulate_keystrokes("/ r e l");
    v.read_with(cx, |v, cx| {
        assert_eq!(v.search.read(cx).value(), "rel");
        assert_eq!(v.shown.len(), 6);
    });
}

#[gpui::test]
fn runs_and_events(cx: &mut TestAppContext) {
    let (v, cx) = open(cx);
    v.update(cx, |v, cx| {
        let ix = v.shown.iter().position(|i| v.rows[*i].name == "release-push-checks").unwrap();
        v.open_row(ix, cx);
        v.set_page(Page::Events, cx);
    });
    v.read_with(cx, |v, _| {
        let o = v.open.as_ref().unwrap();
        assert_eq!(o.events.len(), 5);
        assert_eq!(o.unmatched(), 2);
        assert_eq!(o.runs_summary(), "Board event · 3 runs · 2 didn't match");
        assert_eq!(gist(&words::json(o.events[2].event.as_option().unwrap())), "github.push · pointman-ai/pointman · release/nov07-a · refs/heads/release/nov07-a");
    });
    // an event's run: on Runs, picked, its wait on the graph
    v.update(cx, |v, cx| v.show_run_of_event(3, cx));
    v.read_with(cx, |v, _| {
        let o = v.open.as_ref().unwrap();
        assert_eq!((o.page, o.run), (Page::Runs, 1));
        assert_eq!(o.runs[1].id, "flowrun_418");
    });
    v.update(cx, |v, cx| v.pick_run(0, cx));
    v.read_with(cx, |v, _| assert_eq!(v.open.as_ref().unwrap().trace().unwrap().outcome("checks", None), Some("waiting")));
    // a workflow the board has no graph for still opens, with its words
    v.update(cx, |v, cx| {
        let ix = v.shown.iter().position(|i| v.rows[*i].name == "release-apps").unwrap();
        v.open_row(ix, cx);
    });
    v.read_with(cx, |v, _| {
        let o = v.open.as_ref().unwrap();
        assert!(o.graph.is_none() && o.runs.is_empty());
        assert_eq!(o.subtitle(), "Started by hand · On · revision 1 · runs as @\u{2060}shipwright");
    });
}

#[gpui::test]
fn its_tree_names_what_is_on_screen(cx: &mut TestAppContext) {
    let (v, cx) = open(cx);
    cx.run_until_parked();
    let f = cx.update(|_, cx| v.read(cx).fragment(cx));
    let label = |id: u64| f.nodes.iter().find(|(n, _)| n.0 == id).and_then(|(_, n)| n.label().map(str::to_string));
    assert_eq!(f.root, NodeId(A_ROOT));
    assert!(label(A_LIST).unwrap().starts_with("Workflows: 14 workflows"));
    assert_eq!(label(A_ROW).unwrap(), "Canary fired: Canary, on, Never run");
    assert_eq!(label(A_TAB).unwrap(), "Steps");
    assert!(label(A_CANVAS).unwrap().starts_with("Graph: 6 nodes"));
    assert_eq!(label(A_NODE).unwrap(), "t: Canary");
    // a click from outside: Runs
    let req = accesskit::ActionRequest { action: A11yAction::Click, target_tree: accesskit::TreeId::ROOT, target_node: NodeId(A_TAB + 1), data: None };
    v.update(cx, |v, cx| assert!(v.act(&req, cx)));
    v.read_with(cx, |v, _| assert_eq!(v.open.as_ref().unwrap().page, Page::Runs));
}

#[test]
fn its_actions_are_named() {
    assert_eq!(actions()[0].id, "workflows.reload");
}

#[gpui::test]
fn the_trees_focus_is_the_search_while_it_has_the_keys(cx: &mut TestAppContext) {
    let (v, cx) = open(cx);
    cx.update(|window, cx| {
        next_ui::a11y::attach_untethered(window, cx, "test");
        next_ui::a11y::add_screen(cx, &v);
        window.focus(&v.read(cx).search.focus_handle(cx));
        window.draw(cx).clear();
        assert_eq!(next_ui::a11y::focused(cx, window), accesskit::NodeId(A_SEARCH));
        window.focus(&v.read(cx).focus);
        window.draw(cx).clear();
        assert_ne!(next_ui::a11y::focused(cx, window), accesskit::NodeId(0), "the list has it");
    });
}
