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
    // Return: its editor over the list, as Swift's; Esc closes it; ⌥⌘G gives its graph beside the list the keys
    cx.simulate_keystrokes("k enter");
    v.read_with(cx, |v, _| {
        assert_eq!(v.open.as_ref().unwrap().name, "cve-scan-fix");
        assert_eq!(v.editor.as_ref().map(|e| e.name.as_str()), Some("cve-scan-fix"), "Return opens its editor");
    });
    cx.simulate_keystrokes("escape");
    v.read_with(cx, |v, _| assert!(v.editor.is_none() && v.area == Area::List, "Esc closes it"));
    cx.simulate_keystrokes("alt-cmd-g");
    v.read_with(cx, |v, _| assert_eq!(v.area, Area::Detail, "⌥⌘G: the graph has the keys"));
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
    // Space: switching it asks first (ask.rs), and Esc cancels
    cx.simulate_keystrokes("space");
    v.read_with(cx, |v, _| assert!(matches!(v.ask, Some(ask::Ask::Off { .. } | ask::Ask::On { .. })), "{:?}", v.ask));
    cx.simulate_keystrokes("escape");
    v.read_with(cx, |v, _| assert!(v.ask.is_none()));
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

// ---- switching, testing and deleting (ask.rs)

fn open_with(cx: &mut TestAppContext) -> (Entity<WorkflowsView>, std::rc::Rc<std::cell::RefCell<next_board::FixtureBoard>>, &mut VisualTestContext) {
    cx.update(|cx| {
        next_theme::install(cx, "night");
        next_ui::text_input::bind_keys(cx);
    });
    let f = std::rc::Rc::new(std::cell::RefCell::new(next_board::FixtureBoard::new()));
    let board: next_board::SharedBoard = f.clone();
    let (v, cx) = cx.add_window_view(|_, cx| WorkflowsHost(view(board, cx)));
    let inner = v.read_with(cx, |h, _| h.0.clone());
    cx.update(|window, cx| window.focus(&inner.focus_handle(cx)));
    cx.run_until_parked();
    (inner, f, cx)
}

fn press(cx: &mut VisualTestContext, keys: &str) {
    cx.simulate_keystrokes(keys);
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear());
}

fn shown(v: &Entity<WorkflowsView>, cx: &mut VisualTestContext) -> Option<ask::Shown> {
    v.read_with(cx, |v, _| v.ask.as_ref().map(|a| a.shown(&*v.board.borrow())))
}

fn on(f: &std::rc::Rc<std::cell::RefCell<next_board::FixtureBoard>>, name: &str) -> Option<bool> {
    use next_board::Board;
    f.borrow().workflows().iter().find(|w| w.name == name).map(|w| w.on)
}

#[gpui::test]
fn space_on_one_thats_on_asks_first_and_return_switches_it_off(cx: &mut TestAppContext) {
    let (v, f, cx) = open_with(cx);
    assert_eq!(v.read_with(cx, |v, _| v.selected().unwrap().name.clone()), "canary");
    press(cx, "space");
    let s = shown(&v, cx).expect("the question");
    assert_eq!((s.title.as_str(), s.yes), ("Switch off Canary fired?", Some("Switch off")));
    assert_eq!(s.words, ["It stops running, and its runs waiting on an answer end."]);
    let frag = cx.update(|_, cx| v.read(cx).fragment(cx));
    assert_eq!(frag.focus, Some(NodeId(A_ASK_YES)), "its yes has the focus, as an alert's default");
    let d = frag.nodes.iter().find(|(id, _)| id.0 == A_ASK).map(|(_, n)| n.clone()).unwrap();
    assert_eq!((d.role(), d.label()), (Role::Dialog, Some("Switch off Canary fired?")));
    // modal: j does nothing under it
    press(cx, "j");
    assert_eq!(v.read_with(cx, |v, _| v.selected().unwrap().name.clone()), "canary");
    assert_eq!(on(&f, "canary"), Some(true), "nothing yet");
    press(cx, "enter");
    assert!(v.read_with(cx, |v, _| v.ask.is_none()));
    assert_eq!(on(&f, "canary"), Some(false), "off at once");
    assert!(f.borrow().wf.acts[0].starts_with("SaveWorkflow canary on=false revision="), "{:?}", f.borrow().wf.acts);
    v.read_with(cx, |v, _| assert!(!v.selected().unwrap().on, "the row says off"));
}

#[gpui::test]
fn space_on_one_thats_off_shows_what_each_step_would_do_then_switches_it_on(cx: &mut TestAppContext) {
    let (v, f, cx) = open_with(cx);
    {
        use next_board::Board;
        f.borrow_mut().switch_workflow("canary", false).unwrap();
    }
    v.update(cx, |v, cx| v.reload(cx));
    press(cx, "space");
    let s = shown(&v, cx).expect("the summary");
    assert_eq!((s.title.as_str(), s.yes), ("Switch on Canary fired?", Some("Switch on · runs as you")));
    assert!(!s.steps.is_empty() && s.steps[0].starts_with("1. "), "{:?}", s.steps);
    assert_eq!(f.borrow().wf.acts[1], "TestWorkflow canary text(on=true)", "the file as it would be saved");
    press(cx, "escape");
    assert_eq!((v.read_with(cx, |v, _| v.ask.is_none()), on(&f, "canary")), (true, Some(false)), "Esc: nothing switched");
    press(cx, "space");
    press(cx, "enter");
    assert_eq!(on(&f, "canary"), Some(true));
    assert!(f.borrow().wf.acts.last().unwrap().starts_with("SaveWorkflow canary on=true"));
}

#[gpui::test]
fn t_tries_the_saved_file_and_says_nothing_was_done(cx: &mut TestAppContext) {
    let (v, f, cx) = open_with(cx);
    press(cx, "t");
    let s = shown(&v, cx).expect("the dry run");
    assert_eq!((s.title.as_str(), s.yes, s.no), ("Test Canary fired", None, "Close"));
    assert!(s.words[0].starts_with("A dry run with this event: ") && s.words[0].ends_with(". Nothing was done."), "{:?}", s.words);
    assert!(!s.steps.is_empty());
    assert_eq!(cx.update(|_, cx| v.read(cx).fragment(cx)).focus, Some(NodeId(A_ASK_NO)), "Close has the focus");
    press(cx, "enter");
    assert!(v.read_with(cx, |v, _| v.ask.is_none()), "Return closes it");
    assert_eq!(f.borrow().wf.acts, ["TestWorkflow canary"]);
    assert_eq!(on(&f, "canary"), Some(true));
}

#[gpui::test]
fn d_d_asks_esc_cancels_and_return_deletes_it_the_keys_staying_put(cx: &mut TestAppContext) {
    let (v, f, cx) = open_with(cx);
    press(cx, "j");
    let second = v.read_with(cx, |v, _| v.selected().unwrap().name.clone());
    press(cx, "d d");
    let s = shown(&v, cx).expect("the question");
    assert!(s.title.starts_with("Delete ") && s.title.ends_with('?'), "{}", s.title);
    assert_eq!(s.words, ["Its revisions, what its trigger saw and its runs go with it. Its webhook's address stops working."]);
    press(cx, "escape");
    assert!(on(&f, &second).is_some(), "Esc: still there");
    press(cx, "d d");
    press(cx, "enter");
    assert_eq!(on(&f, &second), None, "gone at once");
    v.read_with(cx, |v, _| {
        assert_eq!(v.rows.len(), 13);
        assert_eq!(v.cursor, 1, "the keys stay at its place: on the one after it");
    });
    assert_eq!(f.borrow().wf.acts, [format!("DeleteWorkflow {second}")]);
}

#[gpui::test]
fn a_delete_core_turns_down_comes_back_and_says_why_at_the_foot(cx: &mut TestAppContext) {
    let (v, f, cx) = open_with(cx);
    f.borrow_mut().wf.refuse = Some("canary isn't archived: archive it first".into());
    press(cx, "d d");
    press(cx, "enter");
    assert_eq!(on(&f, "canary"), None);
    let lines = {
        use next_board::Board;
        f.borrow_mut().take_refused()
    };
    assert_eq!(lines, ["Couldn't delete Canary fired: canary isn't archived: archive it first"]);
    v.update(cx, |v, cx| v.refused(lines[0].clone(), cx));
    v.read_with(cx, |v, _| {
        assert_eq!(v.rows.len(), 14, "back");
        assert_eq!(v.status, "Couldn't delete Canary fired: canary isn't archived: archive it first");
    });
}

/// Puts the list's keys on a workflow by its name.
fn select_named(v: &Entity<WorkflowsView>, cx: &mut VisualTestContext, name: &str) {
    v.update(cx, |v, cx| {
        let ix = v.shown.iter().position(|i| v.rows[*i].name == name).expect("listed");
        v.select(ix, cx);
    });
}

fn node_label(v: &Entity<WorkflowsView>, cx: &mut VisualTestContext, id: u64) -> Option<String> {
    let frag = cx.update(|_, cx| v.read(cx).fragment(cx));
    frag.nodes.iter().find(|(n, _)| n.0 == id).and_then(|(_, n)| n.label().map(str::to_string))
}

/// The editor by keys, on the fixture (Swift's WorkflowKeys.swift, its editor half): Return on a row opens it, the Name
/// with the keys; what's typed goes into the file; ⌃⌘↩ is a dry run of the file as typed, on Test, nothing saved; ⌃⇥
/// goes round the pages; ⌃⌘O sets its on line, and ⌘↩ saves as you from the revision read (straight away when it
/// leaves it off, else every step shows first and Return saves)
#[gpui::test]
fn the_editor_types_tries_and_saves_by_keys(cx: &mut TestAppContext) {
    let (v, f, cx) = open_with(cx);
    assert_eq!(v.read_with(cx, |v, _| v.selected().unwrap().name.clone()), "canary");
    press(cx, "enter");
    assert_eq!(node_label(&v, cx, editor::A_SHEET).as_deref(), Some("Canary fired"), "Return opens its editor");
    assert_eq!(cx.update(|window, cx| Screen::focus(v.read(cx), window, cx)), Some(NodeId(editor::A_NAME)), "the Name has the keys");
    cx.simulate_input(" now");
    cx.run_until_parked();
    let text = v.read_with(cx, |v, _| v.editor.as_ref().unwrap().text.clone());
    assert!(text.starts_with("name = \"Canary fired now\"\non = true"), "what's typed goes into the file: {text}");
    let file = v.read_with(cx, |v, cx| v.fields.as_ref().unwrap().file.read(cx).value().to_string());
    assert_eq!(file, text, "the file's field too");
    // ⌃⌘↩: a dry run of the file as typed, on Test; nothing saved
    press(cx, "ctrl-cmd-enter");
    assert_eq!(v.read_with(cx, |v, _| v.editor.as_ref().unwrap().page), editor::Page::Test);
    assert_eq!(f.borrow().wf.tried.last().map(|t| t.1.clone()), Some(text.clone()));
    assert!(f.borrow().wf.saves.is_empty(), "nothing saved");
    assert_eq!(node_label(&v, cx, editor::A_LINE).as_deref(), Some("A dry run with a sample event. Nothing was done."));
    assert_eq!(node_label(&v, cx, editor::A_LINE + 1).as_deref(), Some("1. would run say"));
    // ⌃⇥ ⌃⇥: the Log, then Make
    press(cx, "ctrl-tab");
    assert_eq!(v.read_with(cx, |v, _| v.editor.as_ref().unwrap().page), editor::Page::Log);
    press(cx, "ctrl-tab");
    assert_eq!(v.read_with(cx, |v, _| v.editor.as_ref().unwrap().page), editor::Page::Make);
    // ⌃⌘O: off when saved; ⌘↩ saves it straight away, from revision 2
    press(cx, "ctrl-cmd-o");
    assert_eq!(node_label(&v, cx, editor::A_SAVE).as_deref(), Some("Save and switch off"));
    press(cx, "cmd-enter");
    let (name, rev, saved) = f.borrow().wf.saves.last().cloned().expect("saved");
    assert_eq!((name.as_str(), rev), ("canary", 2));
    assert!(saved.contains("name = \"Canary fired now\"") && saved.contains("on = false"), "{saved}");
    v.read_with(cx, |v, _| {
        assert!(v.editor.is_none(), "the sheet goes");
        assert_eq!(v.status, "Saved: off.");
        let row = v.rows.iter().find(|w| w.name == "canary").unwrap();
        assert_eq!((row.on, row.revision), (false, 3));
    });

    // one that's off: ⌃⌘O, then ⌘↩ shows every step first; Esc saves nothing, Return saves it on, as you
    select_named(&v, cx, "spark-invoice-monthly");
    press(cx, "enter ctrl-cmd-o");
    assert_eq!(node_label(&v, cx, editor::A_SAVE).as_deref(), Some("Save and switch on · runs as you"));
    press(cx, "cmd-enter");
    assert_eq!(node_label(&v, cx, editor::A_SUMMARY).as_deref(), Some("Switch on spark-invoice-monthly?"), "every step first");
    assert_eq!(cx.update(|_, cx| v.read(cx).fragment(cx)).focus, Some(NodeId(editor::A_SUMMARY_YES)));
    let saves = f.borrow().wf.saves.len();
    press(cx, "escape");
    assert!(node_label(&v, cx, editor::A_SUMMARY).is_none() && f.borrow().wf.saves.len() == saves, "Esc: nothing saved");
    assert!(v.read_with(cx, |v, _| v.editor.is_some()), "the sheet stays");
    press(cx, "cmd-enter enter");
    let (name, rev, saved) = f.borrow().wf.saves.last().cloned().unwrap();
    assert_eq!((name.as_str(), rev, next_board::workflow_writes::says_on(&saved)), ("spark-invoice-monthly", 2, true));
    assert_eq!(v.read_with(cx, |v, _| v.status.clone()), "Saved: on, running as you.");
}

/// An agent's draft (gtm-traffic-refresh's revision 14, beside 13 that runs): the editor shows the two as a diff, its
/// save is Accept beside Reject, and ⌃⌘⌫ turns it down: the sheet stays, saying so
#[gpui::test]
fn a_draft_shows_as_a_diff_and_is_turned_down(cx: &mut TestAppContext) {
    let (v, f, cx) = open_with(cx);
    select_named(&v, cx, "gtm-traffic-refresh");
    press(cx, "enter");
    let frag = cx.update(|_, cx| v.read(cx).fragment(cx));
    let labels: Vec<String> = frag.nodes.iter().filter(|(n, _)| (editor::A_LINE..editor::A_LINE + 100).contains(&n.0)).filter_map(|(_, n)| n.label().map(str::to_string)).collect();
    assert!(labels.iter().any(|l| l.starts_with("gone: wake = { agent = \"gtm\", instructions = \"Refresh last week's traffic numbers.\"")), "{labels:?}");
    assert!(labels.iter().any(|l| l.starts_with("added: id = \"tell\"")), "{labels:?}");
    assert_eq!(node_label(&v, cx, editor::A_SAVE).as_deref(), Some("Accept · runs as you"));
    assert_eq!(node_label(&v, cx, editor::A_REJECT).as_deref(), Some("Reject"));
    // ⌃⌘⌫: turned down; the sheet stays, saying so
    press(cx, "ctrl-cmd-backspace");
    assert_eq!(f.borrow().wf.acts.last().map(String::as_str), Some("RejectWorkflow gtm-traffic-refresh revision=14"));
    v.read_with(cx, |v, _| {
        let e = v.editor.as_ref().unwrap();
        assert!(!e.draft_waiting(), "no longer waiting");
        assert_eq!(e.message.as_deref(), Some("Rejected: revision 14 stays a revision, and doesn't run. Its agent is told."));
    });
    press(cx, "escape");
    assert!(v.read_with(cx, |v, _| v.editor.is_none()));
}

/// Accept is the draft's own text, from its revision, after its steps show. N makes a new one, its id following its
/// title, saved at revision 0
#[gpui::test]
fn a_draft_is_accepted_as_it_is_and_n_makes_one(cx: &mut TestAppContext) {
    let (v, f, cx) = open_with(cx);
    select_named(&v, cx, "gtm-traffic-refresh");
    press(cx, "enter cmd-enter");
    assert!(node_label(&v, cx, editor::A_SUMMARY).is_some(), "the draft says on: its steps first");
    press(cx, "enter");
    let (name, rev, saved) = f.borrow().wf.saves.last().cloned().expect("accepted");
    assert_eq!((name.as_str(), rev, saved.as_str()), ("gtm-traffic-refresh", 14, next_board::workflow_writes::GTM_DRAFT));
    assert_eq!(v.read_with(cx, |v, _| v.status.clone()), "Saved: on, running as you.");

    // N: a new one; its id follows the title typed; ⌘↩ saves it off, at revision 0
    press(cx, "n");
    assert_eq!(node_label(&v, cx, editor::A_SHEET).as_deref(), Some("A new workflow"));
    cx.simulate_input("PR opened review");
    cx.run_until_parked();
    assert_eq!(v.read_with(cx, |v, _| v.editor.as_ref().unwrap().name.clone()), "pr-opened-review");
    press(cx, "cmd-enter");
    let (name, rev, _) = f.borrow().wf.saves.last().cloned().unwrap();
    assert_eq!((name.as_str(), rev), ("pr-opened-review", 0));
    assert!(v.read_with(cx, |v, _| v.rows.iter().any(|w| w.name == "pr-opened-review" && !w.on)), "in the list, off");
}
