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
    // and its own name, which doesn't tick with the clock as the words do
    let author = |id: u64| f.nodes.iter().find(|(n, _)| n.0 == id).and_then(|(_, n)| n.author_id().map(str::to_string));
    assert_eq!(author(A_ROW).as_deref(), Some("workflow-item-flow_1"));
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
    let lines = |v: &Entity<WorkflowsView>, cx: &mut VisualTestContext| -> Vec<String> {
        let frag = cx.update(|_, cx| v.read(cx).fragment(cx));
        frag.nodes.iter().filter(|(n, _)| (editor::A_LINE..editor::A_LINE + 100).contains(&n.0)).filter_map(|(_, n)| n.label().map(str::to_string)).collect()
    };
    // core's diff, as nodes and wires (Swift's WorkflowGraphDiffList), what a changed one changed against 13
    assert_eq!(
        lines(&v, cx),
        [
            "added: node tell (Post)",
            "changed: node refresh (Wake an agent): its literals changed: instructions",
            "removed: node log (Post)",
            "added: wire refresh.done → tell.in, run order",
            "removed: wire refresh.done → log.in, run order",
        ]
    );
    // an older core sends no diff: the file's lines, the one that runs against the draft
    v.update(cx, |v, cx| {
        v.open.as_mut().unwrap().draft = None;
        cx.notify();
    });
    let labels = lines(&v, cx);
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

// ---- Make's fields: the step cards and the pickers (Swift's WorkflowSheet: WorkflowStepsSection, KeyPicker)

fn focused(v: &Entity<WorkflowsView>, cx: &mut VisualTestContext) -> Option<u64> {
    cx.update(|window, cx| Screen::focus(v.read(cx), window, cx)).map(|n| n.0)
}

fn text_of(v: &Entity<WorkflowsView>, cx: &mut VisualTestContext) -> String {
    v.read_with(cx, |v, _| v.editor.as_ref().unwrap().text.clone())
}

/// A click from the accessibility tree, then a frame (Make's fields follow it there).
fn act(v: &Entity<WorkflowsView>, cx: &mut VisualTestContext, id: u64) {
    assert!(v.update(cx, |v, cx| v.editor_act(id, None, cx)), "node {id} acts");
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear());
}

/// The canary's file shows as its parts: a card for each step with its fields, Tab going through them. ⌥⌘A's picker
/// adds a step (typed to narrow it, Return picks, its id has the keys); ⌥⌘K's picks the trigger by its number, and
/// its first field has the keys; what's typed in a card's field is in the file, which ⌘↩ saves
#[gpui::test]
fn the_step_cards_and_pickers_edit_the_file_by_keys(cx: &mut TestAppContext) {
    use editor::{A_CARD, A_PICKER, A_PICKER_ROW, A_TRIGGER_FIELD, A_TRIGGER_KIND, C_FIELD, C_ID, CARD};
    let (v, f, cx) = open_with(cx);
    press(cx, "enter");
    // Make opens on its graph (Swift's makeShows); ⌥⌘G gives it the keys, and again shows the step cards
    assert!(node_label(&v, cx, A_CARD).is_none(), "the graph in their place");
    press(cx, "alt-cmd-g alt-cmd-g");
    assert_eq!(node_label(&v, cx, A_CARD).as_deref(), Some("Step 1: Post, say"));
    assert_eq!(node_label(&v, cx, A_CARD + CARD).as_deref(), Some("Step 2: Wake an agent, check"));
    assert!(node_label(&v, cx, editor::A_FILE).is_none(), "the fields show it, not its text");
    assert_eq!(node_label(&v, cx, A_TRIGGER_KIND + 1).as_deref(), Some("When: Canary"));
    // Tab: the first step's id (a canary has no fields of its own), then its channel
    press(cx, "tab");
    assert_eq!(focused(&v, cx), Some(A_CARD + C_ID));
    press(cx, "tab");
    assert_eq!(focused(&v, cx), Some(A_CARD + C_FIELD), "post's first field: channel");
    assert_eq!(node_label(&v, cx, A_CARD + C_FIELD).as_deref(), Some("channel"));
    press(cx, "shift-tab shift-tab");
    assert_eq!(focused(&v, cx), Some(editor::A_NAME), "⇧Tab goes back");

    // ⌥⌘A: Add a step; "wa" narrows it to Wake an agent and Wait; Return adds the first, its id with the keys
    press(cx, "alt-cmd-a");
    assert_eq!(node_label(&v, cx, A_PICKER).as_deref(), Some("Add a step"));
    assert_eq!(cx.update(|_, cx| v.read(cx).fragment(cx)).focus, Some(NodeId(A_PICKER_ROW)));
    press(cx, "w a");
    assert_eq!(node_label(&v, cx, A_PICKER_ROW).as_deref(), Some("Wake an agent"));
    assert_eq!(node_label(&v, cx, A_PICKER_ROW + 1).as_deref(), Some("Wait"));
    assert!(node_label(&v, cx, A_PICKER_ROW + 2).is_none(), "only those two");
    press(cx, "enter");
    assert!(node_label(&v, cx, A_PICKER).is_none(), "picked: it goes");
    assert_eq!(node_label(&v, cx, A_CARD + 2 * CARD).as_deref(), Some("Step 3: Wake an agent, wake"));
    assert_eq!(focused(&v, cx), Some(A_CARD + 2 * CARD + C_ID), "its id has the keys");
    // its agent, typed
    press(cx, "tab");
    cx.simulate_input("gtm");
    cx.run_until_parked();
    assert!(text_of(&v, cx).ends_with("[[step]]\nid = \"wake\"\nwake = { agent = \"gtm\" }\n"), "{}", text_of(&v, cx));

    // ⌥⌘K: When this happens; 3 is Schedule; its When has the keys
    press(cx, "alt-cmd-k");
    assert_eq!(node_label(&v, cx, A_PICKER).as_deref(), Some("When this happens"));
    assert_eq!(node_label(&v, cx, A_PICKER_ROW + 1).as_deref(), Some("Canary, what starts it now"));
    press(cx, "3");
    assert_eq!(node_label(&v, cx, A_TRIGGER_KIND + 2).as_deref(), Some("When: Schedule"));
    assert_eq!(focused(&v, cx), Some(A_TRIGGER_FIELD));
    cx.simulate_input("0 9 * * 1-5");
    cx.run_until_parked();
    let text = text_of(&v, cx);
    assert!(text.contains("[trigger]\nkind = \"schedule\"\ncron = \"0 9 * * 1-5\"\n"), "{text}");
    // the steps' fields are as typed: the canary's own, the new one's
    assert!(text.contains("id = \"say\"\npost = { channel = \"#security\""), "{text}");

    // ⌘↩: saved as typed, from revision 2 (on: every step first, Return saves)
    press(cx, "cmd-enter");
    assert!(node_label(&v, cx, editor::A_SUMMARY).is_some());
    press(cx, "enter");
    let (name, rev, saved) = f.borrow().wf.saves.last().cloned().expect("saved");
    assert_eq!((name.as_str(), rev, saved), ("canary", 2, text));
}

/// A picker: Esc clears what's typed, then backs out with nothing changed; ↓ and ⌃P move; ⌫ takes a letter back.
/// A card's `{{ }}` fills its field from the event or an earlier step; its ↑ moves it, ✕ takes it out; an Add button
/// adds one. ⌥⌘E shows the file as text and back; text the fields can't show stays text, saying why
#[gpui::test]
fn pickers_back_out_cards_move_and_the_file_shows_as_text(cx: &mut TestAppContext) {
    use editor::{A_ADD, A_CARD, A_PICKER, A_PICKER_ROW, A_PICKER_TYPED, A_UNREADABLE, C_FILL, C_REMOVE, C_UP, CARD};
    let (v, _f, cx) = open_with(cx);
    press(cx, "enter alt-cmd-g alt-cmd-g");
    let was = text_of(&v, cx);
    press(cx, "alt-cmd-a x");
    assert_eq!(node_label(&v, cx, A_PICKER_TYPED).as_deref(), Some("Typed: x"));
    assert!(node_label(&v, cx, A_PICKER_ROW).is_none(), "nothing matches x");
    press(cx, "backspace down down ctrl-p");
    assert_eq!(cx.update(|_, cx| v.read(cx).fragment(cx)).focus, Some(NodeId(A_PICKER_ROW + 1)), "↓ ↓ ⌃P: the second row");
    press(cx, "s escape");
    assert_eq!(node_label(&v, cx, A_PICKER_TYPED).as_deref(), Some("Type to find one"), "Esc clears what's typed");
    assert!(node_label(&v, cx, A_PICKER).is_some(), "and stays");
    press(cx, "escape");
    assert!(node_label(&v, cx, A_PICKER).is_none(), "Esc again backs out");
    assert!(v.read_with(cx, |v, _| v.editor.is_some()), "the sheet stays");
    assert_eq!(text_of(&v, cx), was, "nothing changed");

    // the wake's instructions (its 3rd field): {{ }} lists what it can read, the event's first; Return fills it in
    let fill = A_CARD + CARD + C_FILL + 2;
    assert_eq!(node_label(&v, cx, fill).as_deref(), Some("Fill in instructions from the event or an earlier step"));
    act(&v, cx, fill);
    assert_eq!(node_label(&v, cx, A_PICKER).as_deref(), Some("Fill in instructions from the event or an earlier step"));
    assert_eq!(node_label(&v, cx, A_PICKER_ROW).as_deref(), Some("event.memo, The event"));
    press(cx, "s t e p s");
    assert_eq!(node_label(&v, cx, A_PICKER_ROW).as_deref(), Some("steps.say.post, Step say"));
    press(cx, "enter");
    assert!(text_of(&v, cx).contains("machine its memo names, and report.{{ steps.say.post }}\""), "{}", text_of(&v, cx));
    assert_eq!(focused(&v, cx), Some(A_CARD + CARD + editor::C_FIELD + 2), "the field has the keys again");

    // the wake moved up, then the post (now second) taken out; Add: Stop
    act(&v, cx, A_CARD + CARD + C_UP);
    assert_eq!(node_label(&v, cx, A_CARD).as_deref(), Some("Step 1: Wake an agent, check"));
    act(&v, cx, A_CARD + CARD + C_REMOVE);
    assert!(node_label(&v, cx, A_CARD + CARD).is_none());
    act(&v, cx, A_ADD + 6);
    assert_eq!(node_label(&v, cx, A_CARD + CARD).as_deref(), Some("Step 2: Stop, stop"));
    let edited = text_of(&v, cx);
    assert!(!edited.contains("id = \"say\"") && edited.ends_with("[[step]]\nid = \"stop\"\nstop = {}\n"), "{edited}");

    // ⌥⌘E: the file as text, its keys there; again, back to the cards, nothing lost
    press(cx, "alt-cmd-e");
    assert_eq!(focused(&v, cx), Some(editor::A_FILE));
    assert!(node_label(&v, cx, A_CARD).is_none());
    let file = v.read_with(cx, |v, cx| v.fields.as_ref().unwrap().file.read(cx).value().to_string());
    assert_eq!(file, edited);
    press(cx, "alt-cmd-e");
    assert_eq!(node_label(&v, cx, A_CARD).as_deref(), Some("Step 1: Wake an agent, check"));
    // text the fields can't show: it stays text, saying why
    press(cx, "alt-cmd-e");
    v.update(cx, |v, cx| {
        let f = v.fields.as_ref().unwrap().file.clone();
        f.update(cx, |f, cx| f.set_text("name = \"g\"\n\n[[node]]\nid = \"t\"\n", cx));
    });
    press(cx, "alt-cmd-e");
    assert!(node_label(&v, cx, A_CARD).is_none(), "still text");
    assert_eq!(
        node_label(&v, cx, A_UNREADABLE).as_deref(),
        Some("The fields can't show this file (node: not a workflow's field). Edit it as text; core checks it whole when it's saved or tested.")
    );
    // ⌥⌘A there: the fields aren't up, so it says so
    press(cx, "alt-cmd-a");
    assert!(node_label(&v, cx, A_PICKER).is_none());
    assert!(v.read_with(cx, |v, _| v.editor.as_ref().unwrap().message.clone()).is_some_and(|m| m.starts_with("The file's text is up")));
}

/// Conditions, as Swift's rows: a card's "Only if…" picks a field it can read and its value has the keys; its test goes
/// round on a click; ✕ takes it out. The trigger's "Only when…" adds to its `where` the same way
#[gpui::test]
fn only_if_and_only_when_add_conditions_their_tests_go_round_and_they_come_out(cx: &mut TestAppContext) {
    use editor::{A_CARD, A_PICKER, A_PICKER_ROW, A_WHERE, A_WHERE_ADD, C_IF_ADD, C_IF_REMOVE, C_IF_TEST, C_IF_VALUE};
    let (v, _f, cx) = open_with(cx);
    press(cx, "enter");
    act(&v, cx, A_CARD + C_IF_ADD);
    assert_eq!(node_label(&v, cx, A_PICKER).as_deref(), Some("Only if this holds"));
    assert_eq!(node_label(&v, cx, A_PICKER_ROW).as_deref(), Some("event.memo, The event"), "the first step reads the event");
    press(cx, "enter");
    assert_eq!(focused(&v, cx), Some(A_CARD + C_IF_VALUE), "its value has the keys");
    assert_eq!(node_label(&v, cx, A_CARD + C_IF_VALUE).as_deref(), Some("memo is"));
    cx.simulate_input("prod");
    cx.run_until_parked();
    assert!(text_of(&v, cx).contains("id = \"say\"\nif = [{ field = \"event.memo\", is = \"prod\" }]\npost = {"), "{}", text_of(&v, cx));
    act(&v, cx, A_CARD + C_IF_TEST);
    assert_eq!(node_label(&v, cx, A_CARD + C_IF_TEST).as_deref(), Some("Test: is not"));
    assert!(text_of(&v, cx).contains("if = [{ field = \"event.memo\", is_not = \"prod\" }]"));
    act(&v, cx, A_CARD + C_IF_REMOVE);
    assert!(!text_of(&v, cx).contains("if = ["), "taken out");
    // the trigger's: Only when…, its 2nd row (src_ip), a value typed
    act(&v, cx, A_WHERE_ADD);
    assert_eq!(node_label(&v, cx, A_PICKER).as_deref(), Some("Only when this holds of the event"));
    press(cx, "2");
    assert_eq!(focused(&v, cx), Some(A_WHERE));
    cx.simulate_input("10.0.0.1");
    cx.run_until_parked();
    assert!(text_of(&v, cx).contains("[trigger]\nkind = \"canary\"\nwhere = [\n  { field = \"event.src_ip\", is = \"10.0.0.1\" },\n]\n"), "{}", text_of(&v, cx));
}

/// Core's refusals as Swift shows them: a file core can't read gives its problems as a list, each with where it is, on
/// Test after ⌃⌘↩ and on Make after ⌘↩ (nothing saved); a save from a revision someone has saved over since says
/// core's revision now
#[gpui::test]
fn a_refused_file_lists_its_problems_and_a_stale_save_says_core_s_revision(cx: &mut TestAppContext) {
    use editor::A_PROBLEM;
    let (v, f, cx) = open_with(cx);
    press(cx, "enter");
    // a step core has no kind for, written in the file's text
    press(cx, "alt-cmd-e");
    v.update(cx, |v, cx| {
        let input = v.fields.as_ref().unwrap().file.clone();
        let text = next_board::workflow_writes::CANARY.replace("post = {", "posst = {");
        input.update(cx, |i, cx| i.set_text(&text, cx));
    });
    press(cx, "ctrl-cmd-enter");
    assert_eq!(node_label(&v, cx, editor::A_LINE).as_deref(), Some("say: Unknown kind posst."));
    assert_eq!(node_label(&v, cx, A_PROBLEM).as_deref(), Some("Problem: say: Unknown kind posst."), "each problem, where it is");
    assert!(node_label(&v, cx, A_PROBLEM + 1).is_none());
    // ⌃⇥ ⌃⇥: Make lists them too; ⌘↩ (on: its steps first) can't go, and nothing's saved
    press(cx, "ctrl-tab ctrl-tab");
    assert_eq!(node_label(&v, cx, A_PROBLEM).as_deref(), Some("Problem: say: Unknown kind posst."));
    press(cx, "cmd-enter");
    assert!(f.borrow().wf.saves.is_empty());
    // the file as it was: a dry run that goes clears them
    v.update(cx, |v, cx| {
        let input = v.fields.as_ref().unwrap().file.clone();
        input.update(cx, |i, cx| i.set_text(next_board::workflow_writes::CANARY, cx));
    });
    press(cx, "escape");
    press(cx, "ctrl-cmd-enter");
    assert!(node_label(&v, cx, A_PROBLEM).is_none(), "gone once it goes");

    // someone saves revision 3 over the 2 this editor read: ⌘↩ is core's 409, with its revision now
    press(cx, "escape enter");
    next_board::Board::save_workflow(&mut *f.borrow_mut(), "canary", next_board::workflow_writes::CANARY, 2).unwrap();
    press(cx, "ctrl-cmd-o cmd-enter");
    assert_eq!(node_label(&v, cx, editor::A_MESSAGE).as_deref(), Some("It's changed since you opened it (revision 3). Open it again to see what changed."));
    assert!(v.read_with(cx, |v, _| v.editor.is_some()), "the sheet stays");
}

// ---- Make's graph, the Filter's event and the trigger's menus (Swift's WorkflowGraphSection, WorkflowFilterSection,
// WorkflowTriggerSection's Pickers)

fn kids_of(v: &Entity<WorkflowsView>, cx: &mut VisualTestContext, id: u64) -> Vec<u64> {
    let frag = cx.update(|_, cx| v.read(cx).fragment(cx));
    frag.nodes.iter().find(|(n, _)| n.0 == id).map(|(_, n)| n.children().iter().map(|c| c.0).collect()).unwrap_or_default()
}

fn node_value(v: &Entity<WorkflowsView>, cx: &mut VisualTestContext, id: u64) -> Option<String> {
    let frag = cx.update(|_, cx| v.read(cx).fragment(cx));
    frag.nodes.iter().find(|(n, _)| n.0 == id).and_then(|(_, n)| n.value().map(str::to_string))
}

/// Make shows the graph core parsed, read-only, in the sheet (the list's Steps page leaves it to Make: one canvas);
/// ⌥⌘G gives it the keys (l steps through its nodes), again shows the step cards with the Name's keys, and again the
/// graph with its keys; Graph | Steps does the same by a click
#[gpui::test]
fn make_shows_the_graph_and_alt_cmd_g_gives_it_the_keys_then_the_cards(cx: &mut TestAppContext) {
    use editor::{A_CARD, A_MAKE_SHOWS};
    let (v, _f, cx) = open_with(cx);
    press(cx, "enter");
    assert!(node_label(&v, cx, A_CANVAS).is_some_and(|l| l.starts_with("Graph: ")), "{:?}", node_label(&v, cx, A_CANVAS));
    assert!(kids_of(&v, cx, editor::A_SHEET).contains(&A_CANVAS), "the canvas is the sheet's");
    assert!(!kids_of(&v, cx, A_DETAIL).contains(&A_CANVAS) && !kids_of(&v, cx, A_ROOT).contains(&A_CANVAS));
    assert_eq!(node_label(&v, cx, A_MAKE_SHOWS).as_deref(), Some("Show the graph"));
    assert!(node_label(&v, cx, A_CARD).is_none() && node_label(&v, cx, editor::A_ADD).is_none(), "no cards beside it");
    // ⌥⌘G: the graph has the keys; l moves to a node
    press(cx, "alt-cmd-g");
    assert_eq!(focused(&v, cx), Some(A_CANVAS));
    press(cx, "l");
    assert!(v.read_with(cx, |v, _| v.open.as_ref().unwrap().state.selected.is_some()), "l: a node picked");
    assert!(v.read_with(cx, |v, _| v.editor.as_ref().unwrap().text == v.editor.as_ref().unwrap().loaded_text), "nothing typed into the file");
    // again: the cards, the Name with the keys; again: the graph, with its keys
    press(cx, "alt-cmd-g");
    assert_eq!(node_label(&v, cx, A_CARD).as_deref(), Some("Step 1: Post, say"));
    assert_eq!(focused(&v, cx), Some(editor::A_NAME));
    press(cx, "alt-cmd-g");
    assert!(node_label(&v, cx, A_CARD).is_none());
    assert_eq!(focused(&v, cx), Some(A_CANVAS));
    // Graph | Steps by a click; the sheet gone, the list's Steps page has the canvas again
    act(&v, cx, A_MAKE_SHOWS + 1);
    assert_eq!(node_label(&v, cx, A_CARD).as_deref(), Some("Step 1: Post, say"));
    press(cx, "escape");
    assert!(v.read_with(cx, |v, _| v.editor.is_none()));
    assert!(kids_of(&v, cx, A_DETAIL).contains(&A_CANVAS) || node_label(&v, cx, A_CANVAS).is_some(), "the list's page draws it");
}

/// The Filter shows the last event the trigger saw, its fields A to Z; Tab reaches it, j/k move, Space adds the field
/// as a condition (✓ on the field, and whether it holds of the event shown); Older shows the next one, where it may
/// not hold; Space again takes it out. A click on a field does the same
#[gpui::test]
fn the_filter_picks_its_conditions_from_an_event_the_trigger_saw(cx: &mut TestAppContext) {
    use editor::{A_SAMPLE, A_SAMPLE_FIELD, A_SAMPLE_OLDER, A_WHERE};
    let (v, f, cx) = open_with(cx);
    select_named(&v, cx, "release-push-checks");
    press(cx, "enter");
    let events = { use next_board::Board; f.borrow().workflow_events("release-push-checks") };
    assert_eq!(events.len(), 5);
    assert!(node_label(&v, cx, A_SAMPLE).is_some_and(|l| l.starts_with("Filter: The last real one, ")), "{:?}", node_label(&v, cx, A_SAMPLE));
    let fields: Vec<String> = kids_of(&v, cx, A_SAMPLE).into_iter().filter(|k| *k >= A_SAMPLE_FIELD).filter_map(|k| node_label(&v, cx, k)).collect();
    assert_eq!(fields.first().map(String::as_str), Some("before: “0000000000000000000000000000000000000000”"), "{fields:?}");
    assert!(fields.iter().any(|f| f == "branch: “vel29/shell”"), "{fields:?}");
    // Tab to it (past the Name and the trigger's own), j j: branch; Space: it's in the filter, and holds
    for _ in 0..8 {
        if focused(&v, cx) == Some(A_SAMPLE) {
            break;
        }
        press(cx, "tab");
    }
    assert_eq!(focused(&v, cx), Some(A_SAMPLE), "Tab reaches the event");
    press(cx, "j j space");
    let text = text_of(&v, cx);
    assert!(text.contains("where = [\n  { field = \"event.branch\", is = \"vel29/shell\" },\n]"), "{text}");
    let branch = A_SAMPLE_FIELD + fields.iter().position(|f| f.starts_with("branch:")).unwrap() as u64;
    assert_eq!(node_label(&v, cx, branch).as_deref(), Some("branch: “vel29/shell”, in the filter"));
    assert_eq!(node_label(&v, cx, A_WHERE).as_deref(), Some("branch is, matches the event"));
    assert_eq!(focused(&v, cx), Some(A_SAMPLE), "the keys stay on the event");
    // Older: the next event back, where branch isn't vel29/shell
    act(&v, cx, A_SAMPLE_OLDER);
    assert!(node_label(&v, cx, A_SAMPLE).is_some_and(|l| l.starts_with("Filter: Event 2 of 5, ")));
    assert_eq!(node_label(&v, cx, A_WHERE).as_deref(), Some("branch is, doesn't match the event"));
    // a click on branch: out again; on forced: in, as false
    act(&v, cx, branch);
    assert!(!text_of(&v, cx).contains("where"), "{}", text_of(&v, cx));
    let forced = A_SAMPLE_FIELD + fields.iter().position(|f| f.starts_with("forced:")).unwrap() as u64;
    act(&v, cx, forced);
    assert!(text_of(&v, cx).contains("{ field = \"event.forced\", is = false }"), "{}", text_of(&v, cx));
}

/// A webhook's signature and a board event's event are menus (Swift's Pickers): Tab reaches them; Space (or a click)
/// opens one, Return or a number picks, the keys back on the menu; the default signature leaves the file
#[gpui::test]
fn the_signature_and_the_event_are_menus(cx: &mut TestAppContext) {
    use editor::{A_CHOICE, A_PICKER, A_PICKER_ROW, A_TRIGGER_FIELD};
    let (v, _f, cx) = open_with(cx);
    press(cx, "enter alt-cmd-k 1");
    assert_eq!(focused(&v, cx), Some(A_CHOICE), "a webhook: its signature has the keys");
    assert_eq!(node_label(&v, cx, A_CHOICE).as_deref(), Some("Signature"));
    assert_eq!(node_value(&v, cx, A_CHOICE).as_deref(), Some("The address is the secret"));
    press(cx, "space");
    assert_eq!(node_label(&v, cx, A_PICKER).as_deref(), Some("Signature"));
    assert_eq!(node_label(&v, cx, A_PICKER_ROW).as_deref(), Some("The address is the secret, what it is now"));
    press(cx, "2");
    assert!(node_label(&v, cx, A_PICKER).is_none());
    assert!(text_of(&v, cx).contains("[trigger]\nkind = \"webhook\"\nverify = \"hmac-sha256\"\n"), "{}", text_of(&v, cx));
    assert_eq!(focused(&v, cx), Some(A_CHOICE), "the keys back on the menu");
    assert_eq!(node_value(&v, cx, A_CHOICE).as_deref(), Some("HMAC-SHA256, in a header"));
    // HMAC's header: the next stop
    press(cx, "tab");
    assert_eq!(focused(&v, cx), Some(A_TRIGGER_FIELD + 1));
    // back to the address being the secret, by a click: out of the file
    act(&v, cx, A_CHOICE);
    assert_eq!(node_label(&v, cx, A_PICKER).as_deref(), Some("Signature"));
    act(&v, cx, A_PICKER_ROW);
    assert!(!text_of(&v, cx).contains("verify"), "{}", text_of(&v, cx));
    // a board event: its event, typed to narrow it
    press(cx, "alt-cmd-k 4");
    assert_eq!(focused(&v, cx), Some(A_CHOICE));
    assert_eq!(node_label(&v, cx, A_CHOICE).as_deref(), Some("Event"));
    press(cx, "enter");
    assert_eq!(node_label(&v, cx, A_PICKER).as_deref(), Some("Event"));
    press(cx, "m o v e d enter");
    assert!(text_of(&v, cx).contains("kind = \"event\"\nevent = \"item.moved\"\n"), "{}", text_of(&v, cx));
    assert_eq!(node_value(&v, cx, A_CHOICE).as_deref(), Some("A task moved"));
}

// ---- round 27: a Filter field's menu, and Make's graph marking a draft and core's problems

fn node_of(v: &Entity<WorkflowsView>, cx: &mut VisualTestContext, id: u64) -> Option<Node> {
    let frag = cx.update(|_, cx| v.read(cx).fragment(cx));
    frag.nodes.into_iter().find(|(n, _)| n.0 == id).map(|(_, n)| n)
}

fn frame(cx: &mut VisualTestContext) {
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear());
}

/// VoiceOver's menu on a node (AXShowMenu): true if the screen took it.
fn show_menu(v: &Entity<WorkflowsView>, cx: &mut VisualTestContext, id: u64) -> bool {
    let req = accesskit::ActionRequest { action: A11yAction::ShowContextMenu, target_tree: accesskit::TreeId::ROOT, target_node: NodeId(id), data: None };
    let took = v.update(cx, |v, cx| Screen::act(v, &req, cx));
    frame(cx);
    took
}

/// A Filter field that names something (an id, an author's handle, a machine) has a menu, as Swift's field's context
/// menu: VoiceOver's menu, a right click, or ⌥⌘L while the event has the keys opens it; its row opens what the field
/// names through the window (`on_open`, a post's link's way). Esc backs out to the event; a field naming nothing has
/// no menu
#[gpui::test]
fn a_filter_fields_menu_opens_what_it_names(cx: &mut TestAppContext) {
    use editor::{A_PICKER, A_PICKER_ROW, A_SAMPLE, A_SAMPLE_FIELD};
    let (v, _f, cx) = open_with(cx);
    let opened = std::rc::Rc::new(std::cell::RefCell::new(Vec::<String>::new()));
    let o = opened.clone();
    v.update(cx, |v, _| v.on_open(move |link, _| o.borrow_mut().push(link.to_string())));
    select_named(&v, cx, "release-push-checks");
    press(cx, "enter");
    // an event naming an author, a channel and a machine, its keys A to Z (the fixture's pushes name nothing the app opens)
    v.update(cx, |v, cx| {
        let e = v.editor.as_mut().unwrap();
        e.events.clear();
        e.tried_event = Some(serde_json::json!({"author": "velocity", "count": 3, "machine": "mac-m4", "channel": "ch_28818"}));
        cx.notify();
    });
    frame(cx);
    let (author, channel, count, machine) = (A_SAMPLE_FIELD, A_SAMPLE_FIELD + 1, A_SAMPLE_FIELD + 2, A_SAMPLE_FIELD + 3);
    assert_eq!(node_label(&v, cx, channel).as_deref(), Some("channel: “ch_28818”"));
    let a = node_of(&v, cx, author).unwrap();
    assert!(a.supports_action(A11yAction::ShowContextMenu));
    assert_eq!(a.description(), Some("Its menu opens a person or an agent"));
    let c = node_of(&v, cx, count).unwrap();
    assert!(!c.supports_action(A11yAction::ShowContextMenu) && c.description().is_none(), "a number under count names nothing");

    // VoiceOver's menu: none on count; on machine, its one row; Esc backs out to the event, nothing opened
    assert!(!show_menu(&v, cx, count));
    assert!(node_label(&v, cx, A_PICKER).is_none());
    assert!(show_menu(&v, cx, machine));
    assert_eq!(node_label(&v, cx, A_PICKER).as_deref(), Some("event.machine"));
    assert_eq!(node_label(&v, cx, A_PICKER_ROW).as_deref(), Some("Open mac-m4, a machine"));
    assert!(node_label(&v, cx, A_PICKER_ROW + 1).is_none());
    press(cx, "escape");
    assert!(node_label(&v, cx, A_PICKER).is_none());
    assert_eq!(focused(&v, cx), Some(A_SAMPLE), "Esc: back on the event");
    assert!(opened.borrow().is_empty());

    // ⌥⌘L with the keys on the event: the field the cursor's on (g g then j: the second, channel); Return opens it
    press(cx, "g g j");
    assert!(v.update_in(cx, |v, window, cx| v.open_references(window, cx)));
    frame(cx);
    assert_eq!(node_label(&v, cx, A_PICKER_ROW).as_deref(), Some("Open ch_28818, a channel"));
    press(cx, "enter");
    assert_eq!(*opened.borrow(), ["pm:channel:ch_28818"]);
    assert!(node_label(&v, cx, A_PICKER).is_none());
    assert_eq!(focused(&v, cx), Some(A_SAMPLE));
    assert!(!v.read_with(cx, |v, _| v.editor.as_ref().unwrap().text.contains("where")), "opening it adds no condition");
    // on count, ⌥⌘L has nothing to open: the window's own picker says why
    press(cx, "g g j j");
    assert!(!v.update_in(cx, |v, window, cx| v.open_references(window, cx)));

    // a right click on author: its menu; 1 picks the row
    let at = cx.update(|_, cx| v.read(cx).rects.borrow().get(&author).copied()).expect("author drawn");
    let mid = at.center();
    cx.simulate_mouse_down(mid, gpui::MouseButton::Right, gpui::Modifiers::none());
    cx.simulate_mouse_up(mid, gpui::MouseButton::Right, gpui::Modifiers::none());
    frame(cx);
    assert_eq!(node_label(&v, cx, A_PICKER_ROW).as_deref(), Some("Open velocity, a person or an agent"));
    press(cx, "1");
    assert_eq!(*opened.borrow(), ["pm:channel:ch_28818", "pm:member:velocity"]);
    assert!(!v.read_with(cx, |v, _| v.editor.as_ref().unwrap().text.contains("where")), "a right click adds no condition");
}

/// An agent's draft on Make's graph (Swift's WorkflowGraphDiff on the canvas): the draft's nodes with the one it
/// removed put back, each marked added, changed or removed; a line over it says what the draft changes, and what a
/// changed node changed comes from the revision that runs. Once something's typed the marks go: it's the revision as
/// saved. Core's problems mark the nodes they name
#[gpui::test]
fn a_draft_and_cores_problems_are_marked_on_makes_graph(cx: &mut TestAppContext) {
    use editor::A_GRAPH_DIFF;
    let (v, _f, cx) = open_with(cx);
    select_named(&v, cx, "gtm-traffic-refresh");
    press(cx, "enter");
    let marks = |v: &Entity<WorkflowsView>, cx: &mut VisualTestContext| -> Vec<String> {
        kids_of(v, cx, A_CANVAS).into_iter().filter(|k| (A_NODE..A_NODE + 1000).contains(k)).filter_map(|k| node_label(v, cx, k)).collect()
    };
    assert_eq!(node_label(&v, cx, A_CANVAS).as_deref(), Some("Graph: 4 nodes, 3 wires"), "the draft's 3, and the step it removed");
    assert_eq!(node_label(&v, cx, A_GRAPH_DIFF).as_deref(), Some("The draft against revision 13: 1 node added, 1 changed, 1 removed · 1 wire added, 1 removed"));
    assert!(kids_of(&v, cx, A_CANVAS).first() == Some(&A_GRAPH_DIFF));
    let m = marks(&v, cx);
    for want in ["refresh: Wake an agent, changed in the draft", "tell: Post, added in the draft", "log: Post, removed in the draft"] {
        assert!(m.iter().any(|l| l == want), "{want}: {m:?}");
    }
    assert!(m.iter().any(|l| l.starts_with("t: ") && !l.contains("draft")), "{m:?}");
    // what moved in refresh, against 13's own graph
    let moved = v.read_with(cx, |v, _| {
        let d = v.open.as_ref().unwrap().draft.as_ref().unwrap();
        graph::Diff::change(d.graph.node("refresh").unwrap(), d.was.as_ref().and_then(|g| g.node("refresh")))
    });
    assert_eq!(moved, "its literals changed: instructions");
    // the graph's keys go through the removed node too
    press(cx, "alt-cmd-g");
    let mut seen = vec![];
    for _ in 0..4 {
        press(cx, "l");
        seen.extend(v.read_with(cx, |v, _| v.open.as_ref().unwrap().state.selected.clone()));
    }
    assert!(seen.iter().any(|s| s == "log"), "{seen:?}");

    // typed in: no longer the draft as it is, so no marks; the graph is the draft's own
    v.update(cx, |v, cx| {
        let name = v.fields.as_ref().unwrap().name.clone();
        name.update(cx, |i, cx| i.set_text("GTM traffic refresh, weekly", cx));
    });
    frame(cx);
    assert!(v.read_with(cx, |v, _| v.editor.as_ref().unwrap().changed()));
    assert_eq!(node_label(&v, cx, A_CANVAS).as_deref(), Some("Graph: 3 nodes, 2 wires"));
    assert!(node_label(&v, cx, A_GRAPH_DIFF).is_none());
    assert!(marks(&v, cx).iter().all(|l| !l.contains("draft")), "{:?}", marks(&v, cx));

    // core's problems: the canary's file with a step of no kind core has; the dry run's problem marks that node
    v.update_in(cx, |v, window, cx| v.close_editor(window, cx));
    frame(cx);
    assert!(v.read_with(cx, |v, _| v.editor.is_none()));
    select_named(&v, cx, "canary");
    press(cx, "enter alt-cmd-e");
    v.update(cx, |v, cx| {
        let input = v.fields.as_ref().unwrap().file.clone();
        let text = next_board::workflow_writes::CANARY.replace("post = {", "posst = {");
        input.update(cx, |i, cx| i.set_text(&text, cx));
    });
    press(cx, "ctrl-cmd-enter ctrl-tab ctrl-tab");
    let m = marks(&v, cx);
    assert!(m.iter().any(|l| l.starts_with("say: ") && l.ends_with(", has a problem")), "{m:?}");
    assert!(m.iter().filter(|l| l.contains("problem")).count() == 1, "only the node it names: {m:?}");
}

/// VEL-191: a board like a live one: its workflows come after they're first asked for (`ready`; till then `load`), each
/// file after that (`files`); `version` goes up as they do. `again`: how often it was asked for them again. `rows`: the
/// list when it isn't the fixture's.
pub struct Later {
    fixture: next_board::FixtureBoard,
    rows: Option<Vec<Workflow>>,
    ready: bool,
    files: bool,
    load: ListLoad,
    again: usize,
    version: u64,
}

impl next_board::Board for Later {
    fn me(&self) -> String { self.fixture.me() }
    fn counts(&self) -> next_board::Counts { self.fixture.counts() }
    fn projects(&self) -> Vec<next_board::Project> { self.fixture.projects() }
    fn channels(&self) -> Vec<next_board::Channel> { self.fixture.channels() }
    fn groups(&self) -> Vec<next_board::Group> { self.fixture.groups() }
    fn inbox(&self) -> Vec<next_board::Channel> { self.fixture.inbox() }
    fn needs_you(&self) -> Vec<next_board::Channel> { self.fixture.needs_you() }
    fn tasks(&self, p: &str) -> Vec<next_board::Task> { self.fixture.tasks(p) }
    fn panes(&self) -> Vec<next_board::Pane> { self.fixture.panes() }
    fn posts(&self, t: &str) -> Vec<next_board::Post> { self.fixture.posts(t) }
    fn reply(&mut self, t: &str, text: &str) -> Option<next_board::Post> { self.fixture.reply(t, text) }
    fn read(&mut self, t: &str) { self.fixture.read(t) }
    fn version(&self) -> u64 { self.version }
    fn workflows(&self) -> Vec<Workflow> { if self.ready { self.rows.clone().unwrap_or_else(|| self.fixture.workflows()) } else { vec![] } }
    fn workflows_load(&self) -> ListLoad { self.load.clone() }
    fn reload_workflows(&mut self) { self.again += 1 }
    fn workflow(&self, n: &str) -> Option<next_board::pb::GetWorkflowResponse> { if self.files { self.fixture.workflow(n) } else { None } }
    fn workflow_schema(&self) -> next_board::WorkflowSchema { if self.files { self.fixture.workflow_schema() } else { Default::default() } }
    fn workflow_layout(&self, n: &str) -> Option<next_board::WorkflowLayout> { if self.files { self.fixture.workflow_layout(n) } else { None } }
}

fn on_later(cx: &mut TestAppContext) -> (Entity<WorkflowsView>, Rc<std::cell::RefCell<Later>>, &mut VisualTestContext) {
    cx.update(|cx| {
        next_theme::install(cx, "night");
        next_ui::text_input::bind_keys(cx);
    });
    let later = Rc::new(std::cell::RefCell::new(Later { fixture: next_board::FixtureBoard::new(), rows: None, ready: false, files: false, load: ListLoad::Loading, again: 0, version: 1 }));
    let board: SharedBoard = later.clone();
    let (host, cx) = cx.add_window_view(|_, cx| WorkflowsHost(view(board, cx)));
    let v = host.read_with(cx, |h, _| h.0.clone());
    (v, later, cx)
}

/// The window drawn again as the app draws it when its board moved: from its root.
fn moved(later: &Rc<std::cell::RefCell<Later>>, cx: &mut VisualTestContext, change: impl FnOnce(&mut Later)) {
    {
        let mut b = later.borrow_mut();
        change(&mut b);
        b.version += 1;
    }
    cx.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear();
    });
    cx.run_until_parked();
}

/// VEL-191: the workflows that come after the list opened are listed, the first opened beside them, and its graph drawn
/// once its file comes, the page it was on kept. Before, the list read the board as it was made and never again, so on a
/// live board it said "No workflows yet".
#[gpui::test]
fn workflows_that_come_after_it_opened_are_listed(cx: &mut TestAppContext) {
    let (v, later, cx) = on_later(cx);
    v.read_with(cx, |v, _| assert_eq!((v.rows.len(), v.open.is_some()), (0, false), "none yet"));
    moved(&later, cx, |b| (b.ready, b.load) = (true, ListLoad::Loaded));
    v.read_with(cx, |v, _| {
        assert_eq!((v.rows.len(), v.shown.len()), (14, 14), "they came: listed");
        let o = v.open.as_ref().expect("the first opened beside the list");
        assert_eq!((o.name.as_str(), o.graph.is_some()), (v.rows[0].name.as_str(), false), "its file hasn't come");
    });
    let name = v.read_with(cx, |v, _| v.rows.iter().position(|w| w.name == "canary").expect("canary"));
    v.update(cx, |v, cx| {
        v.open_row(name, cx);
        v.set_page(Page::Runs, cx);
    });
    moved(&later, cx, |b| b.files = true);
    v.read_with(cx, |v, _| {
        let o = v.open.as_ref().expect("still open");
        assert_eq!((o.name.as_str(), o.page), ("canary", Page::Runs), "the same one, on the same page");
        assert!(o.graph.is_some() && o.layout.is_some(), "its graph, now that its file's here");
    });
}

/// What the list says in its place, for the tree: A_LOAD's words, and whether there's a Try Again.
fn load_said(v: &Entity<WorkflowsView>, cx: &mut VisualTestContext) -> (Option<String>, bool) {
    v.read_with(cx, |v, cx| {
        let nodes = Screen::fragment(v, cx).nodes;
        let label = |id: u64| nodes.iter().find(|(n, _)| n.0 == id).and_then(|(_, n)| n.label().map(str::to_string));
        (label(A_LOAD), label(A_RETRY).is_some())
    })
}

/// VEL-191: while core hasn't said, the list says Loading…; one that didn't come says why, in core's words or that you're
/// offline, with Try Again, which Return presses; only once core has said there's none is it "No workflows yet". What was
/// listed stays while a later read fails.
#[gpui::test]
fn a_list_still_coming_or_that_failed_says_so(cx: &mut TestAppContext) {
    let (v, later, cx) = on_later(cx);
    cx.update(|window, cx| window.focus(&v.focus_handle(cx)));
    moved(&later, cx, |_| {});
    assert_eq!(load_said(&v, cx), (Some("Loading…".into()), false));
    moved(&later, cx, |b| b.load = ListLoad::Failed { why: "You can't see this workspace's workflows".into(), offline: false });
    assert_eq!(load_said(&v, cx), (Some("Can't load. You can't see this workspace's workflows".into()), true));
    cx.simulate_keystrokes("enter");
    assert_eq!(later.borrow().again, 1, "Return: asked again");
    cx.update(|window, cx| window.draw(cx).clear());
    assert_eq!(load_said(&v, cx), (Some("Loading…".into()), false), "till core answers");
    moved(&later, cx, |b| b.load = ListLoad::Failed { why: "connection refused".into(), offline: true });
    let offline = "You're offline. The board isn't answering. It tries again by itself when you're back.";
    assert_eq!(load_said(&v, cx), (Some(offline.into()), true));
    moved(&later, cx, |b| b.load = ListLoad::Loaded);
    assert_eq!(load_said(&v, cx), (None, false), "core says there's none: No workflows yet");
    moved(&later, cx, |b| b.ready = true);
    assert_eq!(v.read_with(cx, |v, _| v.rows.len()), 14);
    moved(&later, cx, |b| b.load = ListLoad::Failed { why: "connection refused".into(), offline: true });
    assert_eq!((v.read_with(cx, |v, _| v.rows.len()), load_said(&v, cx)), (14, (None, false)), "what it had stays");
}

/// VEL-191: the last row deleted, with the keys on it: they go to the one that's last now. Before, its old place was
/// looked up among the rows left, past their end.
#[gpui::test]
fn the_last_row_deleted_the_keys_go_to_the_one_that_is_last_now(cx: &mut TestAppContext) {
    let (v, f, cx) = open_with(cx);
    press(cx, "shift-g");
    let last = v.read_with(cx, |v, _| v.selected().unwrap().name.clone());
    press(cx, "d d");
    press(cx, "enter");
    assert_eq!(on(&f, &last), None, "gone");
    v.read_with(cx, |v, _| assert_eq!((v.rows.len(), v.shown.len(), v.cursor), (13, 13, 12)));
}

/// VEL-191: the same when someone else deleted it, and the list came again without it.
#[gpui::test]
fn the_last_row_gone_from_the_board_the_keys_go_to_the_one_that_is_last_now(cx: &mut TestAppContext) {
    use next_board::Board as _;
    let (v, later, cx) = on_later(cx);
    moved(&later, cx, |b| (b.ready, b.load) = (true, ListLoad::Loaded));
    v.update(cx, |v, cx| v.select(13, cx));
    moved(&later, cx, |b| {
        let mut rows = b.workflows();
        rows.pop();
        b.rows = Some(rows);
    });
    v.read_with(cx, |v, _| assert_eq!((v.rows.len(), v.shown.len(), v.cursor), (13, 13, 12)));
}

/// VEL-191: a workflow made above the one with the keys: they stay on that one, a row further down.
#[gpui::test]
fn a_row_added_above_leaves_the_keys_on_the_same_workflow(cx: &mut TestAppContext) {
    use next_board::Board as _;
    let (v, later, cx) = on_later(cx);
    moved(&later, cx, |b| (b.ready, b.load) = (true, ListLoad::Loaded));
    v.update(cx, |v, cx| v.select(5, cx));
    let name = v.read_with(cx, |v, _| v.selected().unwrap().name.clone());
    moved(&later, cx, |b| {
        let mut rows = b.workflows();
        let mut made = rows[0].clone();
        made.name = "made-just-now".into();
        rows.insert(0, made);
        b.rows = Some(rows);
    });
    v.read_with(cx, |v, _| assert_eq!((v.rows.len(), v.selected().map(|w| w.name.clone()), v.cursor), (15, Some(name), 6)));
}

/// VEL-191: Reload on a list that's shorter now, the last row open and with the keys: they go to the one that's last now,
/// and what's gone isn't open beside it.
#[gpui::test]
fn reload_on_a_shorter_list_keeps_the_keys_in_it(cx: &mut TestAppContext) {
    use next_board::Board as _;
    let (v, later, cx) = on_later(cx);
    moved(&later, cx, |b| (b.ready, b.load) = (true, ListLoad::Loaded));
    v.update(cx, |v, cx| v.open_row(13, cx));
    {
        let mut b = later.borrow_mut();
        let mut rows = b.workflows();
        rows.pop();
        b.rows = Some(rows);
    }
    v.update(cx, |v, cx| v.reload(cx));
    cx.run_until_parked();
    v.read_with(cx, |v, _| assert_eq!((v.rows.len(), v.shown.len(), v.cursor, v.open.is_some()), (13, 13, 12, false)));
}

/// The panel `width` points wide, drawn.
fn wide(cx: &mut VisualTestContext, width: f32) {
    cx.simulate_resize(gpui::size(px(width), px(800.)));
    frame(cx);
}

/// Where a node was drawn in the last frame, if it was.
fn at(v: &Entity<WorkflowsView>, cx: &mut VisualTestContext, id: u64) -> Option<Bounds<Pixels>> {
    v.read_with(cx, |v, _| v.rects.borrow().get(&id).copied())
}

/// Whether the list and the workflow were drawn in the last frame.
fn columns(v: &Entity<WorkflowsView>, cx: &mut VisualTestContext) -> (bool, bool) {
    (at(v, cx, A_LIST).is_some(), at(v, cx, A_DETAIL).is_some())
}

/// What was drawn past the panel's sides, by its node (a graph's own nodes are scrolled to, so not those).
fn cut(v: &Entity<WorkflowsView>, cx: &mut VisualTestContext) -> Vec<u64> {
    v.read_with(cx, |v, _| {
        let rects = v.rects.borrow();
        let all = rects[&A_ROOT];
        let past = |b: &Bounds<Pixels>| b.left() < all.left() - px(0.5) || b.right() > all.right() + px(0.5);
        let mut out: Vec<u64> = rects.iter().filter(|(id, b)| !(A_NODE..A_NODE + 1000).contains(*id) && past(b)).map(|(id, _)| *id).collect();
        out.sort();
        out
    })
}

fn open_name(v: &Entity<WorkflowsView>, cx: &mut VisualTestContext) -> Option<String> {
    v.read_with(cx, |v, _| v.open.as_ref().map(|o| o.name.clone()))
}

fn picked_row(v: &Entity<WorkflowsView>, cx: &mut VisualTestContext) -> Option<String> {
    v.read_with(cx, |v, _| v.selected().map(|w| w.name.clone()))
}

/// VEL-191: with less than 360 points left for the workflow beside the list, the list alone, as wide as the panel.
#[gpui::test]
fn the_list_is_alone_when_theres_no_room_beside_it(cx: &mut TestAppContext) {
    let (v, cx) = open(cx);
    for (width, both) in [(150., false), (460., false), (695., false), (696., true), (900., true)] {
        wide(cx, width);
        assert_eq!(columns(&v, cx), (true, both), "at {width}");
        let list = at(&v, cx, A_LIST).unwrap().size.width;
        // beside the workflow it's 336 wide, the last point its border: what's drawn inside it has the other 335
        assert!((list - px(if both { 335. } else { width })).abs() < px(0.5), "at {width}: the list is {list:?}");
        if both {
            let beside = at(&v, cx, A_DETAIL).unwrap().size.width;
            assert!((beside - px(width - 336.)).abs() < px(0.5), "at {width}: the workflow beside it is {beside:?}");
        }
        assert_eq!(open_name(&v, cx).as_deref(), Some("canary"), "what's open is kept at {width}");
    }
}

/// VEL-191: in one column, l, Return, a click and a link show the workflow in the list's place; Esc, h and its chevron go
/// back, the keys on its row. h on the graph is the node before while there's one; Return with none picked its editor.
#[gpui::test]
fn in_one_column_the_workflow_takes_the_lists_place_and_goes_back(cx: &mut TestAppContext) {
    let (v, cx) = open(cx);
    for width in [150., 460.] {
        wide(cx, width);
        press(cx, "g g j l");
        assert_eq!((columns(&v, cx), open_name(&v, cx).as_deref()), ((false, true), Some("cve-scan-fix")), "l at {width}");
        assert!(v.read_with(cx, |v, _| v.editor.is_none()), "not its editor");
        assert_eq!(focused(&v, cx), Some(A_DETAIL), "with the keys");
        assert!(at(&v, cx, A_BACK).is_some(), "its chevron");
        assert!(node_of(&v, cx, A_LIST).is_none() && node_of(&v, cx, A_SEARCH).is_none(), "the list isn't in the tree");
        press(cx, "escape");
        assert_eq!((columns(&v, cx), picked_row(&v, cx).as_deref()), ((true, false), Some("cve-scan-fix")), "Esc at {width}");
        assert!(node_of(&v, cx, A_DETAIL).is_none(), "the workflow isn't in the tree");

        press(cx, "j enter");
        assert_eq!((columns(&v, cx), open_name(&v, cx).as_deref()), ((false, true), Some("daily-dead-code-cleanup")), "Return at {width}");
        press(cx, "h");
        assert_eq!((columns(&v, cx), picked_row(&v, cx).as_deref()), ((true, false), Some("daily-dead-code-cleanup")), "h at {width}");

        // on its graph: l l picks its second step, h the first, and h again goes back
        press(cx, "k l");
        press(cx, "l l h");
        assert_eq!(columns(&v, cx), (false, true), "h: the step before");
        press(cx, "h");
        assert_eq!((columns(&v, cx), picked_row(&v, cx).as_deref()), ((true, false), Some("cve-scan-fix")), "then back");

        // a click on a row, and on the chevron
        let row = at(&v, cx, A_ROW).expect("the first row");
        cx.simulate_click(gpui::point(row.left() + px(20.), row.center().y), gpui::Modifiers::default());
        frame(cx);
        assert_eq!((columns(&v, cx), open_name(&v, cx).as_deref()), ((false, true), Some("canary")), "a click at {width}");
        let back = at(&v, cx, A_BACK).expect("its chevron");
        cx.simulate_click(back.center(), gpui::Modifiers::default());
        frame(cx);
        assert_eq!((columns(&v, cx), picked_row(&v, cx).as_deref()), ((true, false), Some("canary")), "the chevron at {width}");

        // Return on the workflow, no step picked: its editor, and Esc leaves it on the workflow
        press(cx, "enter");
        press(cx, "enter");
        assert_eq!(v.read_with(cx, |v, _| v.editor.as_ref().map(|e| e.name.clone())).as_deref(), Some("canary"), "Return again at {width}");
        press(cx, "escape");
        assert!(v.read_with(cx, |v, _| v.editor.is_none()));
        assert_eq!(columns(&v, cx), (false, true), "back on the workflow");
        // ctrl-tab ctrl-tab: Events, where h goes back too
        press(cx, "ctrl-tab ctrl-tab h");
        assert_eq!(columns(&v, cx), (true, false), "h on Events");

        // a link
        assert!(v.update(cx, |v, cx| v.open_by_name("release-push-checks", cx)));
        frame(cx);
        assert_eq!((columns(&v, cx), open_name(&v, cx).as_deref()), ((false, true), Some("release-push-checks")), "a link at {width}");
        press(cx, "escape");
        assert_eq!(picked_row(&v, cx).as_deref(), Some("release-push-checks"));
        v.update(cx, |v, cx| v.set_page(Page::Steps, cx));
    }
    // beside the list, as before: Return is the editor
    wide(cx, 900.);
    press(cx, "enter");
    assert!(v.read_with(cx, |v, _| v.editor.is_some()) && columns(&v, cx) == (true, true));
}

/// VEL-191: from two columns to one and back keeps what's open and its page, and what has the keys is what's shown.
#[gpui::test]
fn from_two_columns_to_one_and_back_keeps_whats_open(cx: &mut TestAppContext) {
    let (v, cx) = open(cx);
    wide(cx, 900.);
    v.update(cx, |v, cx| v.open_row(1, cx));
    press(cx, "ctrl-tab");
    let is = |v: &Entity<WorkflowsView>, cx: &mut VisualTestContext| (open_name(v, cx), v.read_with(cx, |v, _| v.open.as_ref().map(|o| o.page)));
    let runs = (Some("cve-scan-fix".to_string()), Some(Page::Runs));
    assert_eq!((columns(&v, cx), is(&v, cx)), ((true, true), runs.clone()));
    wide(cx, 460.);
    assert_eq!((columns(&v, cx), is(&v, cx)), ((false, true), runs.clone()), "its page has the keys: it's what's shown");
    wide(cx, 900.);
    assert_eq!((columns(&v, cx), is(&v, cx)), ((true, true), runs.clone()));
    press(cx, "escape");
    wide(cx, 460.);
    assert_eq!((columns(&v, cx), is(&v, cx)), ((true, false), runs.clone()), "the list has the keys: the list");
    wide(cx, 900.);
    assert_eq!((columns(&v, cx), is(&v, cx)), ((true, true), runs));
}

/// VEL-191: nothing runs past the panel's sides, as narrow as a panel gets (about 150): the list, its button, search,
/// switches (whole) and foot; a workflow and its pages; a question; and the editor's own buttons.
#[gpui::test]
fn nothing_is_cut_at_the_panels_sides(cx: &mut TestAppContext) {
    let (v, cx) = open(cx);
    // the list's own line of keys is there only without the window's hints bar (MB-1254)
    wide(cx, 460.);
    assert!(at(&v, cx, A_FOOT).is_none(), "not twice");
    v.update(cx, |v, _| v.board.borrow_mut().set_config(vec![(next_board::HINTS_KEY.into(), false.into())]).unwrap());
    for width in [150., 250., 330., 460., 900.] {
        wide(cx, width);
        for id in [A_MAKE, A_SEARCH, A_FOOT, A_ROW, A_SWITCH] {
            assert!(at(&v, cx, id).is_some(), "{id} at {width}");
        }
        assert_eq!(cut(&v, cx), Vec::<u64>::new(), "the list at {width}");
        assert_eq!(at(&v, cx, A_SWITCH).unwrap().size.width, px(54.), "a switch is whole at {width}");
        let (make, search) = (at(&v, cx, A_MAKE).unwrap(), at(&v, cx, A_SEARCH).unwrap());
        assert_eq!(search.top() >= make.bottom(), width < 330., "the search is under the button at {width}: {make:?} {search:?}");
        assert!(search.size.width >= px(90.), "room to type in at {width}: {search:?}");
        assert_eq!(make.size.width < px(60.), width < 240., "the button is its + alone at {width}: {make:?}");
        press(cx, "d d");
        assert!(at(&v, cx, A_ASK).is_some(), "a question at {width}");
        assert_eq!(cut(&v, cx), Vec::<u64>::new(), "a question at {width}");
        press(cx, "escape");
        press(cx, "ctrl-tab");
        for page in Page::ALL {
            v.update(cx, |v, cx| v.set_page(page, cx));
            frame(cx);
            assert!(at(&v, cx, A_TAB).is_some(), "its pages at {width}");
            assert_eq!(cut(&v, cx), Vec::<u64>::new(), "{page:?} at {width}");
        }
        v.update(cx, |v, cx| v.set_page(Page::Steps, cx));
        press(cx, "escape");
        press(cx, "n");
        let past = cut(&v, cx);
        for id in [editor::A_SHEET, editor::A_CANCEL, editor::A_TEST, editor::A_SAVE] {
            assert!(at(&v, cx, id).is_some() && !past.contains(&id), "the editor's {id} at {width}: {past:?}");
        }
        press(cx, "escape");
    }
}

/// VEL-191: while there's nothing to open (still coming, failed, offline, none) the list has the whole panel, and nothing
/// waits above its button for a count that isn't known.
#[gpui::test]
fn with_nothing_to_open_the_list_has_the_whole_panel(cx: &mut TestAppContext) {
    let (v, later, cx) = on_later(cx);
    let failed = |why: &str, offline| ListLoad::Failed { why: why.into(), offline };
    let loads = [ListLoad::Loading, failed("You can't see this workspace's workflows", false), failed("connection refused", true), ListLoad::Loaded];
    for load in loads {
        moved(&later, cx, |b| b.load = load.clone());
        for width in [150., 460., 900.] {
            wide(cx, width);
            assert_eq!(columns(&v, cx), (true, false), "{load:?} at {width}");
            let list = at(&v, cx, A_LIST).unwrap();
            assert!((list.size.width - px(width)).abs() < px(0.5), "{load:?} at {width}: {list:?}");
            assert_eq!(cut(&v, cx), Vec::<u64>::new(), "{load:?} at {width}");
            assert_eq!(at(&v, cx, A_RETRY).is_some(), matches!(load, ListLoad::Failed { .. }), "Try Again: {load:?} at {width}");
            if load != ListLoad::Loaded {
                let gap = at(&v, cx, A_MAKE).unwrap().top() - list.top();
                assert!(gap <= px(20.), "{load:?} at {width}: the button is {gap:?} down");
            }
        }
    }
    moved(&later, cx, |b| (b.ready, b.load) = (true, ListLoad::Loaded));
    assert_eq!(columns(&v, cx), (true, true), "they came: the first beside them");
}
