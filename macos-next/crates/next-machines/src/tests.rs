use std::cell::RefCell;
use std::rc::Rc;

use gpui::{Entity, TestAppContext, VisualTestContext, px};
use next_board::machines::{MachinesFixture, NOW};
use next_board::{Channel, Counts, FixtureBoard, Group, Machine, Pane, Post, Project, Task, Thread};
use serde_json::{Value, json};

use super::*;

fn from<T: serde::de::DeserializeOwned>(v: Value) -> T {
    serde_json::from_value(v).expect("the API's types read it")
}

fn now() -> i64 {
    NOW.parse::<jiff::Timestamp>().unwrap().as_second()
}

fn fixture() -> FixtureBoard {
    FixtureBoard::new()
}

fn node(v: Value) -> pb::Node {
    from(v)
}

// ---- the problems, and the machines' order (plain functions)

#[test]
fn the_fixtures_problems_most_serious_first() {
    let b = fixture();
    let got = problems(&b.nodes(), &b.recent_runs(), &b.machine_keys(), now());
    let seen: Vec<(Kind, &str, &str)> = got.iter().map(|p| (p.kind, p.title.as_str(), p.detail.as_str())).collect();
    assert_eq!(
        seen,
        [
            (Kind::Offline, "nixos is offline", "Last seen 10 h ago. Its agents won't wake until it's back."),
            // vel29-trace's at 07:12 and airlane's at 02:11; vel29-term's yesterday at 06:30 is past the day
            (Kind::FailedRuns, "2 agent runs failed today", "vel29-trace: the session ended: out of context · 1 h ago"),
            (Kind::Keys, "2 machines are waiting for approval", "Approve in Settings › Privacy & Security once the fingerprint matches what the machine shows."),
        ]
    );
    assert_eq!(got[0].route, Some(Route::Machine("nixos".into())));
    assert_eq!(got[1].route, Some(Route::Thread("thr_28818".into())), "the last one's thread");
    assert_eq!(got[1].id, "runs-run_9309");
    assert_eq!(got[2].route, Some(Route::Settings("security.machines".into())));
    // mac-m4's node has 19.4 GB free, but only a Python node's heartbeat says a disk is low (as Swift)
    assert!(got.iter().all(|p| p.kind != Kind::LowDisk));
}

#[test]
fn a_python_nodes_heartbeat_says_offline_files_that_didnt_publish_and_a_low_disk() {
    let studio = node(json!({"id": "node_7", "name": "studio-py", "machine": {"id": "machine_7", "name": "studio"}, "via": "VIA_HTTP",
        "online": false, "lastSeenAt": "2026-11-07T06:12:00Z", "diskFreeGb": 12.7,
        "publishing": {"root": "~/Renders", "failed": 2, "failures": [{"path": "/Users/j/Renders/clip.mov", "error": "upload refused"}]}}));
    let render = node(json!({"id": "node_8", "name": "render", "via": "VIA_HTTP", "online": true, "lastSeenAt": "2026-11-07T08:11:00Z",
        "diskFreeGb": 300.0, "publishing": {"failures": [{"path": "a.png"}]}}));
    let got = problems(&[studio, render], &[], &[], now());
    let seen: Vec<(Kind, &str, &str)> = got.iter().map(|p| (p.kind, p.title.as_str(), p.detail.as_str())).collect();
    assert_eq!(
        seen,
        [
            (Kind::Offline, "studio is offline", "Last seen 2 h ago. Its agents won't wake, and its files won't publish, until it's back."),
            // the most recently seen first: render's (a count of 0, but one failure listed), then studio's
            (Kind::FailedFiles, "1 file didn't publish on render", "a.png"),
            (Kind::FailedFiles, "2 files didn't publish on studio", "clip.mov: upload refused"),
            (Kind::LowDisk, "studio has 12 GB free", "Publishing stops when the disk fills up."),
        ]
    );
    assert!(got.iter().all(|p| matches!(&p.route, Some(Route::Machine(_)))), "each opens its machine");
}

#[test]
fn one_failed_run_is_named_and_one_without_a_thread_opens_nothing() {
    let run: pb::Run = from(json!({"id": "run_1", "agent": {"name": "scene"}, "state": "STATE_FAILED", "channel": {"id": "ch_1"},
        "startedAt": "2026-11-07T08:00:00Z"}));
    let got = problems(&[], &[run], &[], now());
    assert_eq!((got[0].title.as_str(), got[0].detail.as_str()), ("scene's run failed", "it stopped · 12 min ago"));
    assert_eq!(got[0].route, None);
    assert_eq!(got[0].at, Some(now() - 720), "when it started, with no finish");
}

#[test]
fn one_machine_waiting_is_named_and_a_rejected_key_waits_too() {
    let k = |name: &str, state: &str| -> Machine { from(json!({"name": name, "state": state, "fingerprint": "AB12-CD34-EF56-7890"})) };
    let one = problems(&[], &[], &[k("mac-m4", "STATE_APPROVED"), k("studio", "STATE_PENDING")], now());
    assert_eq!(one[0].title, "studio is waiting for approval");
    let two = problems(&[], &[], &[k("a", "STATE_REJECTED"), k("b", "STATE_CHANGED")], now());
    assert_eq!(two[0].title, "2 machines are waiting for approval");
    assert!(problems(&[], &[], &[k("a", "STATE_APPROVED")], now()).is_empty());
}

#[test]
fn the_badge_counts_failed_runs_only_since_you_last_looked() {
    let b = fixture();
    let got = problems(&b.nodes(), &b.recent_runs(), &b.machine_keys(), now());
    let run_at = got.iter().find(|p| p.kind == Kind::FailedRuns).unwrap().at.unwrap();
    assert_eq!(badge(&got, run_at - 1), 3);
    assert_eq!(badge(&got, run_at), 2, "seen since");
}

#[test]
fn machines_with_a_python_node_first_most_recently_seen_first_then_the_rest_in_the_lists_order() {
    let n = |id: &str, name: &str, machine: &str, via: &str, online: bool, seen: &str, python: bool| {
        let mut v = json!({"id": id, "name": name, "machine": {"name": machine}, "via": via, "online": online, "lastSeenAt": seen});
        if python {
            v["publishing"] = json!({});
        }
        node(v)
    };
    let nodes = [
        n("node_1", "rust-a", "alpha", "VIA_STREAM", true, "2026-11-07T08:00:00Z", false),
        n("node_2", "py-b", "beta", "VIA_HTTP", true, "2026-11-07T07:00:00Z", true),
        n("node_3", "rust-c", "gamma", "VIA_STREAM", false, "2026-11-07T06:00:00Z", false),
        n("node_4", "py-d", "delta", "VIA_HTTP", false, "2026-11-07T08:05:00Z", true),
        n("node_5", "b-stream", "beta", "VIA_STREAM", false, "2026-11-07T08:00:00Z", false),
        n("node_6", "a-stream", "beta", "VIA_STREAM", true, "2026-11-07T08:00:00Z", false),
    ];
    let ms = machines(&nodes);
    let names: Vec<&str> = ms.iter().map(|m| m.machine.as_str()).collect();
    assert_eq!(names, ["delta", "beta", "alpha", "gamma"]);
    let beta = &ms[1];
    assert_eq!(beta.nodes.iter().map(|n| n.name.as_str()).collect::<Vec<_>>(), ["py-b", "a-stream", "b-stream"], "the Python node, then by name");
    assert_eq!(beta.python.as_ref().map(|p| p.name.as_str()), Some("py-b"));
    assert!(ms[0].python.is_some() && !ms[0].online(), "a Python node's own say");
    assert!(beta.online());
    assert!(!ms[3].online() && ms[3].python.is_none());
    // the fixture's: as the list has them
    let fixture_names: Vec<String> = machines(&fixture().nodes()).into_iter().map(|m| m.machine).collect();
    assert_eq!(fixture_names, ["mac-m4", "jamess-macbook-air", "nixos"]);
}

#[test]
fn a_machine_that_never_checked_in_says_so() {
    let quiet = node(json!({"id": "node_9", "name": "new-box", "via": "VIA_STREAM", "online": false}));
    let got = problems(&[quiet], &[], &[], now());
    assert_eq!(got[0].title, "new-box is offline", "named by its node with no machine");
    assert_eq!(got[0].detail, "It hasn't checked in yet. Its agents won't wake until it's back.");
    assert_eq!(all_good(0), "No machines yet, so nothing to check.");
    assert_eq!(all_good(1), "The machine is online, and nothing failed today.");
    assert_eq!(all_good(2), "Both machines are online, and nothing failed today.");
    assert_eq!(all_good(3), "All 3 machines are online, and nothing failed today.");
}

#[test]
fn what_each_node_does_and_what_its_agents_use() {
    let ms = machines(&fixture().nodes());
    let m4 = &ms[0];
    assert!(m4.shows_nodes() && m4.takes_terminals());
    assert_eq!(node_title(&m4.nodes[0]), "Stream node · v0.4.12");
    assert_eq!(node_line(&m4.nodes[0], m4, now()), "pings, starting agents, waking agents, terminal.open, Resolve renders, node.settings.update");
    assert_eq!(node_line(&ms[2].nodes[0], &ms[2], now()), "offline · last seen 10 h ago");
    assert!(!ms[2].takes_terminals(), "its node is offline");
    let py = node(json!({"id": "node_1", "name": "py", "via": "VIA_HTTP", "online": true, "publishing": {}}));
    let st = |kinds: Value| node(json!({"id": "node_2", "name": "st", "via": "VIA_STREAM", "online": true, "kinds": kinds}));
    let alone = MachineNodes { machine: "m".into(), python: Some(py.clone()), nodes: vec![py.clone(), st(json!([]))] };
    assert_eq!(node_role(&py, &alone), "every job");
    assert_eq!(node_role(&alone.nodes[1], &alone), "no jobs yet");
    let shared = MachineNodes { machine: "m".into(), python: Some(py.clone()), nodes: vec![py.clone(), st(json!(["publish"]))] };
    assert_eq!(node_role(&py, &shared), "everything else");
    assert_eq!(node_role(&shared.nodes[1], &shared), "publishing files");
    // usage: the most memory first
    let usage = m4.usage();
    assert_eq!(usage.len(), 6);
    assert_eq!(usage_header(&usage), "Agents' memory · 6.6 GB in 6 sessions");
    assert_eq!(session_name(&usage[0]), "@vel29-term2");
    assert_eq!(session_detail(&usage[0]), "14 processes · rustc 1.2 GB, claude 520 MB · scratch 4.2 GB");
    assert_eq!(session_detail(&usage[3]), "3 processes · claude 480 MB · scratch 11.7 GB+");
    assert_eq!(session_name(&usage[5]), "james-zsh", "not one of the node's agents");
    assert_eq!(size(96.0), "96 MB");
}

#[test]
fn updates_and_sign_ins_sign_ins_first_then_by_machine() {
    let health = MachinesFixture::default().health.unwrap();
    let needs = upkeep(&health);
    let seen: Vec<(String, String, Option<String>)> = needs.iter().map(|n| (n.title(), n.line(), n.mark())).collect();
    assert_eq!(
        seen,
        [
            // VEL-105 step 7: the fixture's credential its node still needs: a sign-in, by part id before Linear's
            ("rota: Claude account".into(), "mac-m4 · No Claude account yet: /rota add in any thread".into(), None),
            ("Linear".into(), "mac-m4 · Needs @james to sign in".into(), Some("@james's".into())),
            ("Claude Code".into(), "mac-m4 · 2.4.1 → 2.4.3".into(), None),
            ("resolve".into(), "mac-m4 · DaVinci Resolve isn't running".into(), Some("Failing".into())),
            ("Node".into(), "nixos · 0.4.11 → 0.4.12, then a restart".into(), None),
        ]
    );
    assert_eq!(needs[4].action(), "update", "the update names it; its restart comes with it");
    assert!(upkeep(&MachinesFixture::quiet().health.unwrap()).is_empty());
}

#[test]
fn what_a_machine_runs_by_kind_with_each_parts_status() {
    let health = MachinesFixture::default().health.unwrap();
    let groups = parts_by_kind(&health[0].parts);
    let titles: Vec<&str> = groups.iter().map(|g| g.0).collect();
    assert_eq!(titles, ["Node", "Clients", "Extensions", "Behaviours", "Agent profiles", "MCP servers"]);
    let ext: Vec<(String, bool, String)> =
        groups[2].1.iter().map(|(p, under)| (p.id.clone(), *under, part_status(p).0)).collect();
    assert_eq!(
        ext,
        [
            ("extension/desktop".into(), false, "OK".into()),
            ("extension/resolve".into(), false, "Failing".into()),
            ("extension/rota".into(), false, "OK".into()),
            ("extension/rota/work".into(), true, "OK".into()),
            ("extension/rota/account".into(), true, "Sign in".into()),
        ],
        "a credential under its extension"
    );
    let profile = &groups[4].1[0].0;
    assert_eq!(part_status(profile), ("1.3.0 waits for OK".into(), Tone::Warm));
    assert_eq!(part_detail(profile).as_deref(), Some("1.2.0"));
    assert_eq!(part_detail(&groups[2].1[1].0).as_deref(), Some("0.12.0 · DaVinci Resolve isn't running"));
    assert_eq!(part_status(&groups[1].1[0].0), ("Update".into(), Tone::Warm));
    assert_eq!(part_status(&groups[5].1[0].0), ("Sign in".into(), Tone::Warm));
    let browser = &parts_by_kind(&health[2].parts)[2].1[0].0;
    assert_eq!(part_status(browser), ("Stopped".into(), Tone::Dim));
}

#[test]
fn permission_lists_in_order_and_why_there_are_none() {
    let b = fixture();
    let Some(Rules::Lists(l)) = b.permission_rules("mac-m4") else { panic!("mac-m4's lists") };
    let lists = rule_lists(&l);
    assert_eq!(lists.iter().map(|l| l.0).collect::<Vec<_>>(), ["Allow", "Ask first", "Deny", "Auto mode: allow", "Auto mode: trusted"]);
    assert_eq!(lists[0].1.len(), 3);
    assert!(lists[4].1.is_empty(), "an empty list stays");
    assert_eq!(rule_shown(&lists[0].1[0]), "Claude Code's built-in rules");
    assert_eq!(
        rules_words("mac-m4", b.permission_rules("mac-m4").as_ref()).unwrap(),
        "From ~/.claude/settings.json on mac-m4. Agents ask for more with a card in their thread."
    );
    assert_eq!(rules_words("x", Some(&Rules::NotShared)).unwrap(), "x's node doesn't share its permission rules yet.");
    assert_eq!(rules_words("x", Some(&Rules::TimedOut)).unwrap(), "x didn't answer in time: try again in a moment.");
    assert_eq!(rules_words("x", Some(&Rules::Failed("no".into()))).unwrap(), "Couldn't read x's rules: no");
    assert_eq!(rules_words("studio", b.permission_rules("studio").as_ref()), None, "not read yet");
}

#[test]
fn new_agents_are_arrivals_newest_first() {
    let events = fixture().telemetry_events("agents", NEW_AGENT_DAYS).unwrap();
    let got = arrivals(&events);
    let seen: Vec<(String, String)> = got.iter().map(|e| (agent_headline(e), agent_detail(e))).collect();
    assert_eq!(
        seen,
        [
            ("@vel29-term2-machines was spawned".into(), "by @vel29-term2 · /spawn · mac-m4 · ~/vel29".into()),
            ("@airlane joined on its own".into(), "jamess-macbook-air · ~/lane".into()),
            ("@shipwright joined".into(), "by @james · /member add".into()),
        ]
    );
    let many: Vec<pb::TelemetryEvent> =
        (0..12).map(|i| from(json!({"at": format!("2026-11-07T0{}:00:00Z", i % 10), "what": "WHAT_JOINED", "agent": format!("a{i}")}))).collect();
    assert_eq!(arrivals(&many).len(), 8);
}

#[test]
fn ago_reads_as_swifts() {
    let n = now();
    assert_eq!(ago(None, n), "never");
    assert_eq!(ago(Some(n - 30), n), "just now");
    assert_eq!(ago(Some(n - 50), n), "1 min ago");
    assert_eq!(ago(Some(n - 3 * 3600 - 100), n), "3 h ago");
    assert_eq!(ago(Some(n - 2 * 86_400), n), "2 d ago");
}

// ---- the screen

struct Host(Entity<MachinesView>);

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child(self.0.clone())
    }
}

/// Machines in a window 900×800, drawn, with what it emitted.
fn shown(cx: &mut TestAppContext, board: SharedBoard) -> (Entity<MachinesView>, Rc<RefCell<Vec<MachinesEvent>>>, &mut VisualTestContext) {
    cx.update(|cx| next_theme::install(cx, "night"));
    let (host, cx) = cx.add_window_view(|_, cx| Host(view(board, cx)));
    cx.simulate_resize(gpui::size(px(900.), px(800.)));
    cx.run_until_parked();
    let v = host.read_with(cx, |h, _| h.0.clone());
    let events = Rc::new(RefCell::new(vec![]));
    let seen = events.clone();
    cx.update(|_, cx| cx.subscribe(&v, move |_, e: &MachinesEvent, _| seen.borrow_mut().push(e.clone())).detach());
    (v, events, cx)
}

fn fixture_board() -> SharedBoard {
    Rc::new(RefCell::new(FixtureBoard::new()))
}

fn a11y(v: &Entity<MachinesView>, cx: &mut VisualTestContext, id: u64) -> Option<Node> {
    v.read_with(cx, |v, cx| v.fragment(cx).nodes.into_iter().find(|(n, _)| n.0 == id).map(|(_, n)| n))
}

fn label(v: &Entity<MachinesView>, cx: &mut VisualTestContext, id: u64) -> Option<String> {
    a11y(v, cx, id).and_then(|n| n.label().map(str::to_string))
}

fn at(v: &Entity<MachinesView>, cx: &mut VisualTestContext) -> Option<Stop> {
    v.read_with(cx, |v, _| v.at.clone())
}

#[gpui::test]
fn the_fixtures_machines_drawn_with_their_nodes(cx: &mut TestAppContext) {
    let (v, _, cx) = shown(cx, fixture_board());
    assert_eq!(label(&v, cx, A_STATUS).as_deref(), Some("Needs attention"));
    assert_eq!(label(&v, cx, A_PROBLEM0).as_deref(), Some("nixos is offline"));
    assert_eq!(label(&v, cx, A_PROBLEM0 + 2).as_deref(), Some("2 machines are waiting for approval"));
    assert_eq!(label(&v, cx, A_UPKEEP).as_deref(), Some("Updates and sign-ins"));
    assert_eq!(label(&v, cx, A_NEED0).as_deref(), Some("rota: Claude account: mac-m4 · No Claude account yet: /rota add in any thread"));
    assert_eq!(label(&v, cx, A_NEED0 + 1).as_deref(), Some("Linear: mac-m4 · Needs @james to sign in"));
    assert_eq!(label(&v, cx, machine_node(0, M_ROW)).as_deref(), Some("mac-m4, online"));
    assert_eq!(a11y(&v, cx, machine_node(0, M_ROW)).unwrap().description(), Some("kept awake: 2 agent runs"));
    assert_eq!(label(&v, cx, machine_node(2, M_ROW)).as_deref(), Some("nixos, offline"));
    assert_eq!(label(&v, cx, machine_node(0, M_NODE0)).as_deref(), Some("Stream node · v0.4.12: pings, starting agents, waking agents, terminal.open, Resolve renders, node.settings.update"), "it takes settings changes (Keep awake): no word of its own, as in Swift");
    let usage = a11y(&v, cx, machine_node(0, M_USAGE)).unwrap();
    assert_eq!((usage.label(), usage.author_id()), (Some("Agents' memory · 6.6 GB in 6 sessions"), Some("usage-mac-m4")));
    // five sessions, then Show all
    assert!(a11y(&v, cx, machine_node(0, M_SESSION0 + 4)).is_some() && a11y(&v, cx, machine_node(0, M_SESSION0 + 5)).is_none());
    assert_eq!(label(&v, cx, machine_node(0, M_SHOW_ALL)).as_deref(), Some("Show all 6"));
    let term = a11y(&v, cx, machine_node(2, M_TERMINAL)).unwrap();
    assert!(term.is_disabled(), "nixos's node is offline: it takes no terminals");
    assert!(!a11y(&v, cx, machine_node(0, M_TERMINAL)).unwrap().is_disabled());
    assert_eq!(a11y(&v, cx, machine_node(0, M_RUNS)).unwrap().is_expanded(), Some(false));
    assert_eq!(label(&v, cx, A_NEW_AGENTS).as_deref(), Some("New agents"));
    assert_eq!(label(&v, cx, A_AGENT0).as_deref(), Some("@vel29-term2-machines was spawned"));
    assert!(needs_attention(&fixture_board()));
}

/// Every key on the fixture: ↓ through the problems, ↩ on each goes where it says (its thread, Settings, its machine),
/// ↩ on a machine's row is its keep-awake settings, ← back to the sidebar.
#[gpui::test]
fn keys_go_through_the_rows_and_each_does_what_it_says(cx: &mut TestAppContext) {
    let (v, events, cx) = shown(cx, fixture_board());
    cx.update(|window, cx| v.update(cx, |v, cx| v.take_keys(window, cx)));
    cx.run_until_parked();
    assert_eq!(at(&v, cx), Some(Stop::Problem("offline-nixos".into())), "the first row");
    cx.update(|window, cx| assert!(v.read(cx).has_keys(window, cx)));
    cx.simulate_keystrokes("down");
    assert_eq!(at(&v, cx), Some(Stop::Problem("runs-run_9309".into())));
    cx.simulate_keystrokes("enter");
    cx.simulate_keystrokes("j");
    cx.simulate_keystrokes("space");
    assert_eq!(
        *events.borrow(),
        [MachinesEvent::OpenThread { thread: "thr_28818".into() }, MachinesEvent::OpenSettings { item: "security.machines".into() }]
    );
    cx.simulate_keystrokes("k k");
    cx.simulate_keystrokes("up");
    assert_eq!(at(&v, cx), Some(Stop::Problem("offline-nixos".into())), "stays at the top");
    cx.simulate_keystrokes("enter");
    assert_eq!(at(&v, cx), Some(Stop::Machine("nixos".into())), "offline: the keys go to its machine");
    cx.update(|window, cx| assert_eq!(v.read(cx).focus(window, cx), Some(NodeId(machine_node(2, M_ROW)))));
    cx.simulate_keystrokes("enter");
    assert_eq!(events.borrow().last(), Some(&MachinesEvent::OpenSettings { item: "machines.list".into() }));
    cx.simulate_keystrokes("left");
    assert_eq!(events.borrow().last(), Some(&MachinesEvent::Left));
    // a key with ⌘ isn't Machines'
    cx.update(|window, cx| {
        let v = v.read(cx);
        assert!(owns(&gpui::Keystroke::parse("down").unwrap(), v, window, cx));
        assert!(!owns(&gpui::Keystroke::parse("cmd-down").unwrap(), v, window, cx));
    });
}

#[gpui::test]
fn open_terminal_only_where_a_node_takes_terminals(cx: &mut TestAppContext) {
    let (v, events, cx) = shown(cx, fixture_board());
    cx.update(|window, cx| v.update(cx, |v, cx| v.take_keys(window, cx)));
    let stops = v.read_with(cx, |v, _| v.stops());
    let to = |s: Stop| stops.iter().position(|x| *x == s).unwrap();
    // the problems (3), Fix all and the four fixes (VEL-105 step 7); then mac-m4: Machine, Show all, Open terminal,
    // What it runs, Permissions; then the air's, then nixos's
    assert_eq!(to(Stop::Terminal("mac-m4".into())), 10);
    for _ in 0..10 {
        cx.simulate_keystrokes("down");
    }
    assert_eq!(at(&v, cx), Some(Stop::Terminal("mac-m4".into())));
    cx.simulate_keystrokes("enter");
    assert_eq!(*events.borrow(), [MachinesEvent::OpenTerminal { machine: "mac-m4".into() }]);
    let nixos = to(Stop::Terminal("nixos".into()));
    for _ in 10..nixos {
        cx.simulate_keystrokes("down");
    }
    assert_eq!(at(&v, cx), Some(Stop::Terminal("nixos".into())));
    cx.simulate_keystrokes("enter");
    assert_eq!(events.borrow().len(), 1, "nixos's node is offline: nothing to open");
}

#[gpui::test]
fn what_it_runs_and_permissions_open_and_close(cx: &mut TestAppContext) {
    let (v, events, cx) = shown(cx, fixture_board());
    cx.update(|window, cx| v.update(cx, |v, cx| {
        v.take_keys(window, cx);
        v.at = Some(Stop::Fold("mac-m4".into(), Fold::Runs));
    }));
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert_eq!(a11y(&v, cx, machine_node(0, M_RUNS)).unwrap().is_expanded(), Some(true));
    assert_eq!(label(&v, cx, machine_node(0, M_PART0)).as_deref(), Some("Pointman node: OK"));
    assert_eq!(label(&v, cx, machine_node(0, M_PART0 + 1)).as_deref(), Some("Claude Code: Update"));
    cx.simulate_keystrokes("left");
    cx.run_until_parked();
    assert!(a11y(&v, cx, machine_node(0, M_PART0)).is_none(), "← closes it");
    assert!(events.borrow().is_empty(), "and stays in Machines");
    cx.simulate_keystrokes("l");
    cx.run_until_parked();
    assert!(a11y(&v, cx, machine_node(0, M_PART0)).is_some(), "→ opens it");
    // Permissions: mac-m4's five lists; the air's node doesn't share them
    cx.simulate_keystrokes("down enter");
    cx.run_until_parked();
    let allow = a11y(&v, cx, machine_node(0, M_LIST0)).unwrap();
    assert_eq!((allow.label(), allow.author_id()), (Some("Allow"), Some("permissions-permissions.allow")));
    assert_eq!(label(&v, cx, machine_node(0, M_RULE0)).as_deref(), Some("Claude Code's built-in rules"));
    assert_eq!(a11y(&v, cx, machine_node(0, M_LIST0 + 4)).unwrap().description(), Some("None"));
    cx.update(|_, cx| v.update(cx, |v, cx| {
        v.at = Some(Stop::Fold("jamess-macbook-air".into(), Fold::Rules));
        cx.notify();
    }));
    cx.simulate_keystrokes("space");
    cx.run_until_parked();
    assert_eq!(label(&v, cx, machine_node(1, M_RULES_WORDS)).as_deref(), Some("jamess-macbook-air's node doesn't share its permission rules yet."));
}

#[gpui::test]
fn show_all_shows_every_session_and_a_click_does_what_its_key_does(cx: &mut TestAppContext) {
    let (v, events, cx) = shown(cx, fixture_board());
    cx.update(|window, cx| v.update(cx, |v, cx| {
        v.take_keys(window, cx);
        v.at = Some(Stop::ShowAll("mac-m4".into()));
    }));
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert!(a11y(&v, cx, machine_node(0, M_SESSION0 + 5)).is_some());
    assert_eq!(label(&v, cx, machine_node(0, M_SHOW_ALL)).as_deref(), Some("Show fewer"));
    // the accessibility tree's click on a new agent: picks it and opens its thread
    let req = accesskit::ActionRequest { action: A11yAction::Click, target_tree: accesskit::TreeId::ROOT, target_node: NodeId(A_AGENT0), data: None };
    assert!(cx.update(|_, cx| v.update(cx, |v, cx| Screen::act(v, &req, cx))));
    assert_eq!(at(&v, cx), Some(Stop::Agent(0)));
    assert_eq!(*events.borrow(), [MachinesEvent::OpenThread { thread: "thr_28818".into() }]);
    // airlane joined on its own, in no thread: nothing to open
    let req = accesskit::ActionRequest { target_node: NodeId(A_AGENT0 + 1), ..req };
    assert!(cx.update(|_, cx| v.update(cx, |v, cx| Screen::act(v, &req, cx))));
    assert_eq!(events.borrow().len(), 1);
}

/// A board with machines that are all fine: nothing in Needs attention, the calm line, no red in the sidebar.
struct AllFine(FixtureBoard);

impl Board for AllFine {
    fn me(&self) -> String {
        self.0.me()
    }
    fn counts(&self) -> Counts {
        self.0.counts()
    }
    fn projects(&self) -> Vec<Project> {
        vec![]
    }
    fn channels(&self) -> Vec<Channel> {
        vec![]
    }
    fn groups(&self) -> Vec<Group> {
        vec![]
    }
    fn threads(&self, _: &str) -> Vec<Thread> {
        vec![]
    }
    fn inbox(&self) -> Vec<Thread> {
        vec![]
    }
    fn needs_you(&self) -> Vec<Thread> {
        vec![]
    }
    fn tasks(&self, _: &str) -> Vec<Task> {
        vec![]
    }
    fn panes(&self) -> Vec<Pane> {
        vec![]
    }
    fn posts(&self, _: &str) -> Vec<Post> {
        vec![]
    }
    fn reply(&mut self, _: &str, _: &str) -> Option<Post> {
        None
    }
    fn read(&mut self, _: &str) {}
    fn nodes(&self) -> Vec<pb::Node> {
        let mut n = self.0.nodes();
        n.iter_mut().for_each(|n| n.online = true);
        n
    }
    fn machine_keys(&self) -> Vec<Machine> {
        self.0.machine_keys().into_iter().filter(|k| k.state == pb::machine::State::STATE_APPROVED).collect()
    }
    fn workspace_status(&self) -> Option<pb::WorkspaceStatus> {
        self.0.workspace_status()
    }
    fn recent_runs(&self) -> Vec<pb::Run> {
        MachinesFixture::quiet().runs
    }
    fn health(&self) -> Option<Vec<pb::Health>> {
        MachinesFixture::quiet().health
    }
}

#[gpui::test]
fn all_fine_says_so_calmly_and_without_red(cx: &mut TestAppContext) {
    let board: SharedBoard = Rc::new(RefCell::new(AllFine(FixtureBoard::new())));
    assert!(!needs_attention(&board));
    assert_eq!(badge_of(&board, 0), 0);
    let (v, _, cx) = shown(cx, board);
    assert_eq!(label(&v, cx, A_STATUS).as_deref(), Some("Status"));
    assert_eq!(label(&v, cx, A_ALL_GOOD).as_deref(), Some("All 3 machines are online, and nothing failed today."));
    assert_eq!(label(&v, cx, A_UPKEEP_STATE).as_deref(), Some("Everything's up to date"));
    assert!(a11y(&v, cx, machine_node(0, M_TERMINAL)).is_none(), "no profile: not an owner, so no Open terminal");
    assert!(a11y(&v, cx, A_NEW_AGENTS).is_none(), "no events: no New agents");
    // nothing read yet: no calm line, Loading…
    let fresh: SharedBoard = Rc::new(RefCell::new(Fresh(AllFine(FixtureBoard::new()))));
    let s = read(&*fresh.borrow());
    assert!(!s.loaded && s.health.is_none());
}

/// A board that hasn't read core's status or the parts yet.
struct Fresh(AllFine);

impl Board for Fresh {
    fn me(&self) -> String {
        self.0.me()
    }
    fn counts(&self) -> Counts {
        self.0.counts()
    }
    fn projects(&self) -> Vec<Project> {
        vec![]
    }
    fn channels(&self) -> Vec<Channel> {
        vec![]
    }
    fn groups(&self) -> Vec<Group> {
        vec![]
    }
    fn threads(&self, _: &str) -> Vec<Thread> {
        vec![]
    }
    fn inbox(&self) -> Vec<Thread> {
        vec![]
    }
    fn needs_you(&self) -> Vec<Thread> {
        vec![]
    }
    fn tasks(&self, _: &str) -> Vec<Task> {
        vec![]
    }
    fn panes(&self) -> Vec<Pane> {
        vec![]
    }
    fn posts(&self, _: &str) -> Vec<Post> {
        vec![]
    }
    fn reply(&mut self, _: &str, _: &str) -> Option<Post> {
        None
    }
    fn read(&mut self, _: &str) {}
}

#[gpui::test]
fn reload_reads_the_board_again_and_keeps_the_keys_where_they_can_be(cx: &mut TestAppContext) {
    let fb = Rc::new(RefCell::new(FixtureBoard::new()));
    let board: SharedBoard = fb.clone();
    let (v, _, cx) = shown(cx, board);
    cx.update(|window, cx| v.update(cx, |v, cx| {
        v.take_keys(window, cx);
        v.at = Some(Stop::Problem("runs-run_9309".into()));
    }));
    fb.borrow_mut().machines = MachinesFixture::quiet();
    cx.update(|window, cx| v.update(cx, |v, cx| assert!(v.run("view.refresh", window, cx))));
    cx.run_until_parked();
    assert_eq!(label(&v, cx, A_PROBLEM0 + 1).as_deref(), Some("2 machines are waiting for approval"), "no failed runs now");
    assert_eq!(at(&v, cx), Some(Stop::Problem("offline-nixos".into())), "its row went: the first one");
    cx.update(|window, cx| v.update(cx, |v, cx| assert!(!v.run("today.history", window, cx))));
}

#[gpui::test]
fn the_row_with_the_keys_scrolls_into_view(cx: &mut TestAppContext) {
    let (v, _, cx) = shown(cx, fixture_board());
    cx.simulate_resize(gpui::size(px(900.), px(360.)));
    cx.run_until_parked();
    cx.update(|window, cx| v.update(cx, |v, cx| v.take_keys(window, cx)));
    let last = v.read_with(cx, |v, _| v.stops().len());
    for _ in 1..last {
        cx.simulate_keystrokes("down");
        cx.run_until_parked();
    }
    assert_eq!(at(&v, cx), Some(Stop::Agent(2)), "the last row");
    cx.run_until_parked();
    let (offset, inside) = v.read_with(cx, |v, _| {
        let r = v.rects.borrow().get(&(A_AGENT0 + 2)).copied().unwrap();
        let b = v.scroll.bounds();
        (v.scroll.offset().y, r.top() >= b.top() && r.bottom() <= b.bottom())
    });
    assert!(offset < px(0.), "scrolled down: {offset:?}");
    assert!(inside, "and the row is in view");
    cx.simulate_keystrokes("up");
    for _ in 0..last {
        cx.simulate_keystrokes("k");
        cx.run_until_parked();
    }
    assert_eq!(v.read_with(cx, |v, _| v.scroll.offset().y), px(0.), "back at the top");
}

// ---- VEL-105 step 7 (dd-machines): fixes, Fix all, Check now (on the fixture board only)

/// The fixture board, its fixes' jobs taking `takes` and its machines reporting again `reports` after.
fn fixing(takes: std::time::Duration, reports: std::time::Duration) -> (Rc<RefCell<FixtureBoard>>, SharedBoard) {
    let fb = Rc::new(RefCell::new(FixtureBoard::new()));
    fb.borrow_mut().fixes.takes = takes;
    fb.borrow_mut().fixes.reports = reports;
    let board: SharedBoard = fb.clone();
    (fb, board)
}

const HOUR: std::time::Duration = std::time::Duration::from_secs(3600);

fn reload(v: &Entity<MachinesView>, cx: &mut VisualTestContext) {
    cx.update(|_, cx| v.update(cx, |v, cx| v.reload(cx)));
    cx.run_until_parked();
}

/// UpkeepRow's buttons on the fixture (you're its owner): Add on the credential, Sign in on your own sign-in, Update
/// on the two updates; none on what's failing with nothing to do. Fix all 3 does every one that isn't a form, and each
/// row says Swift's words: Updating…, then Done, or It didn't work on nixos; the sign-in's page opens once.
#[gpui::test]
fn each_part_you_may_fix_has_its_button_and_fix_all_does_the_rest(cx: &mut TestAppContext) {
    let (fb, board) = fixing(HOUR, HOUR);
    let (v, events, cx) = shown(cx, board);
    let fix_all = a11y(&v, cx, A_FIX_ALL).unwrap();
    assert_eq!((fix_all.label(), fix_all.author_id()), (Some("Fix all 3"), Some("upkeep-fix-all")));
    let verbs: Vec<Option<String>> = (0..5).map(|i| label(&v, cx, A_FIX0 + i)).collect();
    assert_eq!(verbs, [Some("Add".into()), Some("Sign in".into()), Some("Update".into()), None, Some("Update".into())], "resolve is failing with no fix");
    assert_eq!(a11y(&v, cx, A_FIX0 + 2).unwrap().author_id(), Some("upkeep-update-client/claude"));
    assert_eq!(a11y(&v, cx, A_NEED0 + 3).unwrap().description(), Some("Failing"));
    // Fix all, from the keys
    cx.update(|window, cx| v.update(cx, |v, cx| {
        v.take_keys(window, cx);
        v.at = Some(Stop::FixAll);
    }));
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    let asked = fb.borrow().fixes.asked.clone();
    let want = |m: &str, p: &str, a: &str| (m.to_string(), p.to_string(), a.to_string());
    assert_eq!(
        asked,
        [
            want("mac-m4", "mcp/linear", "auth"),
            want("mac-m4", "client/claude", "update"),
            want("nixos", "node", "update"),
            want("nixos", "node", "restart"),
        ],
        "every one but the form, an update with its restart"
    );
    assert_eq!(label(&v, cx, A_NEED0 + 1).as_deref(), Some("Linear: Getting the sign-in page…"));
    assert_eq!(label(&v, cx, A_NEED0 + 2).as_deref(), Some("Claude Code: Updating…"));
    assert!(a11y(&v, cx, A_FIX0 + 2).unwrap().is_disabled(), "running: no button to press again");
    assert!(a11y(&v, cx, A_FIX_ALL).is_none(), "nothing left for Fix all");
    assert!(events.borrow().is_empty());
    // the jobs end; the machines haven't reported again yet
    fb.borrow_mut().fixes.takes = std::time::Duration::ZERO;
    reload(&v, cx);
    // the fixture opens no page (a stills run would pop a browser): its row says which it would
    assert_eq!(label(&v, cx, A_NEED0 + 1).as_deref(), Some("Linear: Would open https://example.com/pointman-fixture/sign-in (the fixture opens nothing)"));
    assert_eq!(label(&v, cx, A_NEED0 + 2).as_deref(), Some("Claude Code: Done"));
    assert_eq!(label(&v, cx, A_NEED0 + 4).as_deref(), Some("Node: It didn't work"));
    assert_eq!(fb.borrow_mut().take_fix_link(), None, "nothing to open");
    // they've reported: what was fixed has gone; nixos's still needs its update, and can be tried again
    fb.borrow_mut().fixes.reports = std::time::Duration::ZERO;
    reload(&v, cx);
    let rows: Vec<String> = v.read_with(cx, |v, _| v.shown.upkeep.iter().map(|n| n.title()).collect());
    assert_eq!(rows, ["rota: Claude account", "resolve", "Node"]);
    assert_eq!(label(&v, cx, A_FIX0 + 2).as_deref(), Some("Update"), "failed: its button is back");
}

/// A credential's Add opens its extension's form (dd-panes' store sheet), never a job.
#[gpui::test]
fn a_credentials_add_opens_its_form(cx: &mut TestAppContext) {
    let (fb, board) = fixing(HOUR, HOUR);
    let (v, events, cx) = shown(cx, board);
    let req = accesskit::ActionRequest { action: A11yAction::Click, target_tree: accesskit::TreeId::ROOT, target_node: NodeId(A_FIX0), data: None };
    assert!(cx.update(|_, cx| v.update(cx, |v, cx| Screen::act(v, &req, cx))));
    let form = next_board::ext_forms::fixture().remove(0);
    assert_eq!((form.ext.as_str(), form.form.id.as_str(), form.machine.as_str()), ("rota", "account", "mac-m4"));
    assert_eq!(*events.borrow(), [MachinesEvent::AddCredential { form }]);
    assert!(fb.borrow().fixes.asked.is_empty());
    // a machine that hasn't said what its form is yet
    fb.borrow_mut().extension_forms.clear();
    assert!(cx.update(|_, cx| v.update(cx, |v, cx| Screen::act(v, &req, cx))));
    assert_eq!(
        events.borrow().last(),
        Some(&MachinesEvent::Notice { words: "mac-m4 hasn't said what rota: Claude account needs yet: try again in a minute".into() })
    );
}

/// A member: their own sign-in is theirs to do, the updates aren't (no buttons, no Fix all), and the credential isn't.
#[gpui::test]
fn a_member_signs_in_but_doesnt_update(cx: &mut TestAppContext) {
    let (fb, board) = fixing(HOUR, HOUR);
    fb.borrow_mut().workspace.role = pb::member::Role::ROLE_MEMBER;
    let (v, _, cx) = shown(cx, board);
    let verbs: Vec<Option<String>> = (0..5).map(|i| label(&v, cx, A_FIX0 + i)).collect();
    assert_eq!(verbs, [None, Some("Sign in".into()), None, None, None]);
    assert!(a11y(&v, cx, A_FIX_ALL).is_none(), "one fix is no Fix all");
    let stops = v.read_with(cx, |v, _| v.stops());
    assert!(stops.contains(&Stop::Fix("mac-m4/mcp/linear".into())) && !stops.contains(&Stop::Fix("mac-m4/client/claude".into())));
}

/// With nothing to fix: Check now beside "Everything's up to date", which asks every machine to look again.
#[gpui::test]
fn check_now_when_everythings_up_to_date(cx: &mut TestAppContext) {
    let (fb, board) = fixing(HOUR, HOUR);
    fb.borrow_mut().machines = MachinesFixture::quiet();
    let (v, _, cx) = shown(cx, board);
    let check = a11y(&v, cx, A_CHECK).unwrap();
    assert_eq!((check.label(), check.is_disabled()), (Some("Check now"), false));
    cx.update(|window, cx| v.update(cx, |v, cx| {
        v.take_keys(window, cx);
        v.at = Some(Stop::CheckNow);
    }));
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert_eq!(fb.borrow().fixes.checks, 1);
    assert!(a11y(&v, cx, A_CHECK).unwrap().is_disabled(), "under way");
    cx.simulate_keystrokes("enter");
    assert_eq!(fb.borrow().fixes.checks, 1, "not asked twice while it runs");
}

/// The rows' menus, as Swift's: the failed runs' problem has its run and its agent, a machine Keep Awake Settings…; a
/// problem that names nothing else has none. Show Menu from VoiceOver opens one with its first item focused; Esc closes it.
#[gpui::test]
fn a_failed_runs_menu_opens_its_run_and_agent_and_a_machines_its_keep_awake(cx: &mut TestAppContext) {
    let (v, events, cx) = shown(cx, fixture_board());
    cx.update(|window, cx| v.update(cx, |v, cx| v.take_keys(window, cx)));
    let act = |v: &Entity<MachinesView>, cx: &mut VisualTestContext, action: A11yAction, id: u64| -> bool {
        let req = accesskit::ActionRequest { action, target_tree: accesskit::TreeId::ROOT, target_node: NodeId(id), data: None };
        let done = cx.update(|_, cx| v.update(cx, |v, cx| Screen::act(v, &req, cx)));
        cx.run_until_parked();
        done
    };
    assert_eq!(label(&v, cx, A_PROBLEM0 + 1).as_deref(), Some("2 agent runs failed today"));
    assert!(!act(&v, cx, A11yAction::ShowContextMenu, A_PROBLEM0), "nixos offline names nothing else: no menu");
    assert!(act(&v, cx, A11yAction::ShowContextMenu, A_PROBLEM0 + 1));
    let items: Vec<Option<String>> = (1..4).map(|i| label(&v, cx, menu::A_MENU + i)).collect();
    assert_eq!(items, [Some("Open vel29-trace's run · failed".into()), Some("Open @vel29-trace".into()), None]);
    let focus = v.read_with(cx, |v, cx| v.fragment(cx).focus);
    assert_eq!(focus, Some(NodeId(menu::A_MENU + 1)), "its first item has the focus");
    assert!(act(&v, cx, A11yAction::Click, menu::A_MENU + 1));
    assert_eq!(*events.borrow(), [MachinesEvent::OpenLink { link: "pointman://run/run_9309".into() }]);
    assert!(v.read_with(cx, |v, _| v.menu.is_none()), "an item closes it");
    assert!(act(&v, cx, A11yAction::ShowContextMenu, A_PROBLEM0 + 1));
    assert!(act(&v, cx, A11yAction::Click, menu::A_MENU + 2));
    assert_eq!(events.borrow().last(), Some(&MachinesEvent::OpenLink { link: "pointman://member/vel29-trace".into() }));
    // a machine's: Keep Awake Settings…
    assert!(act(&v, cx, A11yAction::ShowContextMenu, machine_node(0, M_ROW)));
    assert_eq!(label(&v, cx, menu::A_MENU + 1).as_deref(), Some("Keep Awake Settings…"));
    assert_eq!(at(&v, cx), Some(Stop::Machine("mac-m4".into())), "its row is picked");
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert!(a11y(&v, cx, menu::A_MENU).is_none(), "Esc closes it");
    assert!(act(&v, cx, A11yAction::ShowContextMenu, machine_node(0, M_ROW)));
    assert!(act(&v, cx, A11yAction::Click, menu::A_MENU + 1));
    assert_eq!(events.borrow().last(), Some(&MachinesEvent::OpenSettings { item: "machines.list".into() }));
}
