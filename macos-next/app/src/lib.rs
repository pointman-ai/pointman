//! Pointman Next's window as a library: the window (root.rs), the sidebar's rows (sidebar.rs), the menu bar (menus.rs),
//! the terminals (terminals.rs) and the thread-and-terminal layout (layout.rs), and the key monitor. main.rs opens it;
//! next-keys-smoke drives it over the fixture board.

#[macro_use(eprintln)]
extern crate next_board;

/// a video behind the window (EXT-182 trial)
pub mod backdrop;
/// the latency bench (`--features bench`): main.rs runs it
#[cfg(feature = "bench")]
pub mod bench;
pub mod columns;
pub mod crashlog;
pub mod frame;
pub mod kept;
/// VEL-103: the panels as core's layout and back (Swift's PanelLayoutBridge)
pub mod layout_bridge;
pub mod layout;
pub mod links;
pub mod menus;
/// a web page in a panel (VEL-85)
pub mod page;
pub mod root;
// dd-files: POINTMAN_NEXT_OPEN=reply-files (VEL-84)
pub mod reply_files;
pub mod sidebar;
/// `POINTMAN_NEXT_STILLS`: each window's still on SIGUSR1 (VEL-76): main.rs listens
pub mod stills;
pub mod terminals;
pub mod wake;
pub mod warm;
pub mod thread;

#[cfg(test)]
mod esc_rule;

use gpui::{App, Entity, Subscription, WindowId};

use crate::root::Root;

/// Names your files' places for this launch, first thing in main.rs, before anything reads one: the settings file, the
/// app's folder (drafts, layouts, offline copies, files kept by name, this Mac's device mark) and its caches. Nothing
/// else calls it, so in a test, in any crate, every one of them is a scratch place in the temp folder (VEL-150).
pub fn name_your_files() {
    let yours = next_theme::settings::yours();
    // the open workspace's own (MB-1226)
    let text = std::fs::read_to_string(&yours.settings).unwrap_or_default();
    let yours = yours.of_board(next_live::workspaces::Workspaces::read(&text).folder());
    if yours.board.is_some() {
        // its panels' and drafts' writers take their folder as there, as the settings file's is
        for dir in [Some(yours.folder.as_path()), yours.kept("drafts.json").parent()].into_iter().flatten() {
            let _ = std::fs::create_dir_all(dir);
        }
    }
    next_live::places::keep_in(yours.folder.clone(), yours.caches.clone(), yours.board.clone());
    next_theme::settings::keep_in(yours);
    next_reply::drafts::keep_in(next_reply::drafts::Drafts::default_path());
}

/// Settings › Advanced's Test board row from how the test board went at launch (next-live's test_board): which, where
/// its token was found, why it isn't open. None: none is set.
pub fn test_board_row(facts: Option<&next_live::test_board::Facts>) -> Option<next_settings::rows::TestBoard> {
    facts.map(|f| next_settings::rows::TestBoard {
        host: f.host.clone(),
        token: f.token.map(|t| t.words().to_string()),
        problem: f.problem.clone(),
    })
}

/// Whether the app comes to the front at launch, from `POINTMAN_NEXT_NO_ACTIVATE`: "1" (or "true", "yes") keeps it
/// behind, taking no focus, for a copy launched to take a still on a Mac someone is working on.
pub fn activates_at_launch(no_activate: Option<&str>) -> bool {
    !matches!(no_activate.map(str::trim), Some("1" | "true" | "yes"))
}

/// Your settings for the fixture board at launch, from `POINTMAN_NEXT_CONFIG`: a JSON object of `app.*` keys
/// (`{"app.panes.bar": "hidden", "app.vignette": 0.6}`), for a still or a smoke run with them set. Unset, empty or not
/// an object: None. main.rs gives them only to the fixture, never to a real or a test board.
pub fn config_at_launch(config: Option<&str>) -> Option<Vec<(String, serde_json::Value)>> {
    match serde_json::from_str::<serde_json::Value>(config?.trim()).ok()? {
        serde_json::Value::Object(m) if !m.is_empty() => Some(m.into_iter().collect()),
        _ => None,
    }
}

/// The keys.toml actions `POINTMAN_NEXT_OPEN` names, read once at launch: a sheet or picker up over the window, or the
/// Settings window beside it, from the start, for a still of it taken without pressing its keys. Unset or unknown:
/// None, nothing opens.
pub fn opens_at_launch(open: Option<&str>) -> Option<&'static str> {
    Some(match open?.trim() {
        "jump" => "go.jump",
        "refs" => "task.references",
        "new-thread" => "new.thread",
        "new-channel" => "new.channel",
        "new-dm" => "new.dm",
        "shortcuts" => "view.shortcuts",
        "update" => "app.check_updates",
        "settings" => "settings.open",
        // the Settings window on General, the page Swift's opens on
        "settings-general" => SETTINGS_GENERAL,
        // the sidebar's Files on the thread open before it; no key goes there (Files' own are inside it)
        "files" => FILES,
        // and its first file zoomed to twice fit, its More menu open
        "files-zoomed-more" => FILES_ZOOMED_MORE,
        // the Inbox's first thread, a chip on its reply in each state of going up (reply_files.rs)
        "reply-files" => REPLY_FILES,
        // the Inbox's first thread, and a file link's panel beside it: render.jpg at its first version (asset_links.rs)
        "asset-panel" => ASSET_PANEL,
        // VEL-105: Settings on Privacy & Security; there with the vault's first item open; Account with Pair a Device's
        // sheet up; Needs you with its first approval's card picked (its edge and its keys' line)
        "settings-security" => SETTINGS_SECURITY,
        "settings-vault-item" => SETTINGS_VAULT_ITEM,
        "settings-pair" => SETTINGS_PAIR,
        "needs-you-card" => NEEDS_YOU_CARD,
        // VEL-105: Settings on Agents; on Machines with a keep-awake time's editor open; on Terminals (its Open terminals
        // in); an agent's profile beside the Inbox's first thread (@velocity, the fixture's agent with settings), that
        // with Edit how it runs over it, and your own profile
        "settings-agents" => SETTINGS_AGENTS,
        "settings-awake" => SETTINGS_AWAKE,
        "settings-terminals" => SETTINGS_TERMINALS,
        "profile-agent" => PROFILE_AGENT,
        "profile-agent-edit" => PROFILE_AGENT_EDIT,
        "profile-me" => PROFILE_ME,
        // VEL-154: Settings on Agents, Add MCP Server's form with an Authorization header and the question ⌫ on it asks
        "settings-mcp-header" => SETTINGS_MCP_HEADER,
        // VEL-179: the sidebar with the keys, J pressed from its first row to its last: the sidebar scrolled to keep it in view
        "sidebar-end" => SIDEBAR_END,
        // MB-1012: Sign in on a board on your Wi-Fi, its pinned link claimed: waiting for the Mac's Allow, and the code run out
        "sign-in-allow" => SIGN_IN_ALLOW,
        "sign-in-refused" => SIGN_IN_REFUSED,
        // and a link with another key for a board paired already, asked before it's trusted
        "sign-in-new-key" => SIGN_IN_NEW_KEY,
        // MB-1226: the switcher open on a hosted workspace and one on your Wi-Fi; and Add a Workspace…'s sheet
        "workspaces" => WORKSPACES,
        "workspace-add" => WORKSPACE_ADD,
        // EXT-213 (with POINTMAN_NEXT_PANE_MACHINES=1): a panel beside asking which machine the Issue queue opens on; that
        // pane opened on the first, its machine in its bar
        "pane-machines" => PANE_MACHINES,
        "pane-machine-bar" => PANE_MACHINE_BAR,
        _ => return None,
    })
}

/// What `POINTMAN_NEXT_OPEN=files` opens: the Files screen, which no keys.toml action names.
const FILES: &str = "place.files";
/// `files-zoomed-more`: Files, its first file zoomed and its More menu open
const FILES_ZOOMED_MORE: &str = "place.files.zoomed_more";
/// `settings-general`: Settings (`settings.open`) on its General page
const SETTINGS_GENERAL: &str = "settings.open.general";
/// VEL-105: `settings-security`, `settings-vault-item`, `settings-pair`: Settings on a page, maybe with what's over it
const SETTINGS_SECURITY: &str = "settings.open.security";
const SETTINGS_VAULT_ITEM: &str = "settings.open.vault_item";
const SETTINGS_PAIR: &str = "settings.open.pair";
/// `needs-you-card`: Needs you with its first approval's card picked
const NEEDS_YOU_CARD: &str = "needs_you.card.staged";
/// VEL-105: `settings-agents`, `settings-awake`, `settings-terminals`
const SETTINGS_AGENTS: &str = "settings.open.agents";
const SETTINGS_AWAKE: &str = "settings.open.awake_time";
const SETTINGS_TERMINALS: &str = "settings.open.terminals";
/// VEL-154: `settings-mcp-header`
const SETTINGS_MCP_HEADER: &str = "settings.open.mcp_header";
/// VEL-179: `sidebar-end`
const SIDEBAR_END: &str = "sidebar.end.staged";
/// MB-1012: `sign-in-allow`, `sign-in-refused`, `sign-in-new-key`
const SIGN_IN_ALLOW: &str = "sign_in.allow.staged";
const SIGN_IN_REFUSED: &str = "sign_in.refused.staged";
const SIGN_IN_NEW_KEY: &str = "sign_in.new_key.staged";
/// MB-1226: `workspaces`, `workspace-add`
const WORKSPACES: &str = "workspaces.staged";
const WORKSPACE_ADD: &str = "workspaces.add.staged";
/// EXT-213: `pane-machines`, `pane-machine-bar`
const PANE_MACHINES: &str = "pane.machines.staged";
const PANE_MACHINE_BAR: &str = "pane.machine_bar.staged";
/// VEL-105: `profile-agent`, `profile-agent-edit`, `profile-me`
const PROFILE_AGENT: &str = "profile.agent.staged";
const PROFILE_AGENT_EDIT: &str = "profile.agent_edit.staged";
const PROFILE_ME: &str = "profile.me.staged";
/// the agent the profile values show: the fixture's with settings
pub const PROFILE_AGENT_HANDLE: &str = "velocity";

/// The Settings page a launch value opens on, and what over it.
fn settings_at(action: &str) -> Option<(next_settings::pages::Page, Option<next_settings::Then>)> {
    use next_settings::{Then, pages::Page};
    Some(match action {
        SETTINGS_GENERAL => (Page::General, None),
        SETTINGS_SECURITY => (Page::Security, None),
        SETTINGS_VAULT_ITEM => (Page::Security, Some(Then::VaultItem)),
        SETTINGS_PAIR => (Page::Account, Some(Then::Pair)),
        SETTINGS_AGENTS => (Page::Agents, None),
        SETTINGS_AWAKE => (Page::Machines, Some(Then::AwakeTime)),
        SETTINGS_TERMINALS => (Page::Terminals, None),
        SETTINGS_MCP_HEADER => (Page::Agents, Some(Then::McpHeaderAsk)),
        _ => return None,
    })
}

/// `reply-files`: the Inbox's first thread with a chip in each upload state on its reply
const REPLY_FILES: &str = "reply.files.staged";
/// `asset-panel`: the Inbox's first thread with a file link's panel beside it
const ASSET_PANEL: &str = "asset.panel.staged";
/// the link it follows: the fixture's render.jpg, at the older of its two versions
pub const ASSET_PANEL_LINK: &str = "pointman://asset/9001?v=9101";

/// Opens what `POINTMAN_NEXT_OPEN` named (`opens_at_launch`), as its keys would. Open a Reference needs something with
/// the keys: the Inbox's first thread and its newest post have them first, as ⇧⌘I, the list's first row and → would.
pub fn open_at_launch(root: &mut Root, action: &str, window: &mut gpui::Window, cx: &mut gpui::Context<Root>) -> bool {
    if action == "task.references" {
        for step in ["go.inbox", "list.first", "thread.select_post"] {
            root.run(step, window, cx);
        }
    }
    if let Some((page, then)) = settings_at(action) {
        next_settings::open_on(page, cx);
        if let Some(t) = then {
            next_settings::open_then(t, cx);
        }
        let done = root.run("settings.open", window, cx);
        cx.notify();
        return done;
    }
    if action == SIDEBAR_END {
        root.area = root::Area::Sidebar;
        root.run("sidebar.first", window, cx);
        loop {
            let was = root.cursor;
            root.run("sidebar.next", window, cx);
            if root.cursor == was {
                break;
            }
        }
        cx.notify();
        return true;
    }
    if matches!(action, WORKSPACES | WORKSPACE_ADD) {
        root.workspaces = next_live::workspaces::Workspaces::read(concat!(
            "[board]\nurl = \"https://acme.pointman.network\"\n",
            "[[workspaces]]\nurl = \"https://acme.pointman.network\"\nname = \"Acme\"\n",
            "[[workspaces]]\nurl = \"https://192.168.1.20:8443\"\nname = \"Studio\"\n",
        ));
        if action == WORKSPACE_ADD {
            root.open_add_workspace(std::sync::Arc::new(next_live::sign_in::ThisMac), window, cx);
        } else {
            // once it's drawn, so the menu is under it
            cx.on_next_frame(window, |r, _, cx| r.open_workspaces(false, cx));
        }
        cx.notify();
        return true;
    }
    if matches!(action, SIGN_IN_ALLOW | SIGN_IN_REFUSED | SIGN_IN_NEW_KEY) {
        root.open_sign_in("https://192.168.1.20:8443".into(), std::sync::Arc::new(next_live::sign_in::ThisMac), window, cx);
        match action {
            SIGN_IN_ALLOW => root.sign_in_allow("4821".into(), cx),
            SIGN_IN_NEW_KEY => {
                // the link stays in the field, as after a real Sign in: Trust the new key takes it
                let link = "pointman://pair?url=https%3A%2F%2F192.168.1.20%3A8443&code=abcd1234efgh&pin=sha256%2FA%2F1i%2FG4sEI8ar4XIx3iXR3qf0DXfS5A%2FGQ93TotPNfI%3D";
                if let Some(f) = root.sheet.as_ref().map(|s| s.fields[0].clone()) {
                    f.update(cx, |f, cx| f.set_text(link, cx));
                }
                root.signed_in(Err(next_live::sign_in::NEW_KEY.into()), window, cx)
            }
            _ => root.signed_in(Err(next_live::sign_in::EXPIRED.into()), window, cx),
        }
        return true;
    }
    if matches!(action, PANE_MACHINES | PANE_MACHINE_BAR) {
        root.run("panels.split_right", window, cx);
        let Some(row) = root.picker_rows("issue queue").into_iter().next() else { return false };
        let mut done = root.pick(row.kind, window, cx);
        if let (PANE_MACHINE_BAR, root::panels::Kind::Pane(i)) = (action, row.kind) {
            done &= root.pick(root::panels::Kind::PaneOn(i, 0), window, cx);
        }
        cx.notify();
        return done;
    }
    if action == NEEDS_YOU_CARD {
        return root.pick_first_card(window, cx);
    }
    if matches!(action, PROFILE_AGENT | PROFILE_AGENT_EDIT | PROFILE_ME) {
        let who = (action != PROFILE_ME).then_some(PROFILE_AGENT_HANDLE);
        return root.profile_at_launch(who, action == PROFILE_AGENT_EDIT, window, cx);
    }
    if action == ASSET_PANEL {
        for step in ["go.inbox", "list.first"] {
            root.run(step, window, cx);
        }
        // the panel opens as the next frame draws
        root.open_link(ASSET_PANEL_LINK, cx);
        cx.notify();
        return true;
    }
    if action == REPLY_FILES {
        for step in ["go.inbox", "list.first"] {
            root.run(step, window, cx);
        }
        let (Some(thread), Ok(paths)) = (root.current_thread(), reply_files::staged()) else { return false };
        // the box on that thread now (it follows the thread on the next frame by itself), so the files are its
        root.reply.update(cx, |r, cx| {
            r.open_quiet(next_reply::Target::thread(&thread), cx);
            r.attach_paths(&paths, cx);
        });
        cx.notify();
        return true;
    }
    if action == FILES_ZOOMED_MORE {
        next_files::show_at_launch(true, true, cx);
    }
    // Files shows the files of the thread open before it, as the sidebar's row does: the Inbox's first
    if action == FILES || action == FILES_ZOOMED_MORE {
        for step in ["go.inbox", "list.first"] {
            root.run(step, window, cx);
        }
        // the sidebar's Files row picked, as a click on it does
        let Some(ix) = root.rows.iter().position(|r| r.place() == Some(&crate::sidebar::Place::Files)) else { return false };
        root.cursor = ix;
        root.open_row_in(ix, window, cx);
        cx.notify();
        return true;
    }
    let done = root.run(action, window, cx);
    cx.notify();
    done
}

/// EXT-197: `POINTMAN_NEXT_OPEN=slash:/browser add spacesheep`: that command sent from the Inbox's first thread's reply
/// box, so its form or picker opens (on the next frame) as Return there would, for a still with no keys pressed.
pub fn slash_at_launch(root: &mut Root, text: &str, window: &mut gpui::Window, cx: &mut gpui::Context<Root>) -> bool {
    for step in ["go.inbox", "list.first"] {
        root.run(step, window, cx);
    }
    let Some(thread) = root.current_thread() else { return false };
    root.reply.update(cx, |r, cx| {
        r.open_quiet(next_reply::Target::thread(&thread), cx);
        r.send_text(text, cx);
    });
    cx.notify();
    true
}

/// Every key pressed in the main window goes to its key monitor (`Root::on_key`) first, before the window's own
/// actions. Only the main window's keys: another window (Settings) has keys of its own, and j there is its, not the
/// sidebar's.
pub fn monitor_keys(root: Entity<Root>, window: WindowId, cx: &mut App) -> Subscription {
    cx.intercept_keystrokes(move |ev, w, cx| {
        if w.window_handle().window_id() != window {
            return;
        }
        let ks = ev.keystroke.clone();
        if root.update(cx, |r, cx| r.on_key(&ks, w, cx)) {
            cx.stop_propagation();
        }
    })
}

#[cfg(test)]
mod launch_tests {
    #[test]
    fn it_comes_to_the_front_unless_told_not_to() {
        assert!(super::activates_at_launch(None), "unset: to the front");
        assert!(super::activates_at_launch(Some("0")));
        assert!(super::activates_at_launch(Some("")));
        for no in ["1", "true", "yes", " 1 "] {
            assert!(!super::activates_at_launch(Some(no)), "{no:?}: stays behind");
        }
    }

    #[test]
    fn your_settings_for_the_fixture_are_a_json_object_of_app_keys() {
        let got = super::config_at_launch(Some(r#"{"app.panes.bar": "hidden", "app.vignette": 0.6}"#)).expect("an object");
        assert_eq!(got.len(), 2);
        assert!(got.contains(&("app.panes.bar".to_string(), serde_json::json!("hidden"))));
        for none in [None, Some(""), Some("{}"), Some("hidden"), Some("[1]"), Some("{")] {
            assert_eq!(super::config_at_launch(none), None, "{none:?}");
        }
    }
}

/// POINTMAN_NEXT_OPEN: each value opens its sheet or picker over a window as launched; unset or unknown opens nothing.
#[cfg(test)]
mod open_tests {
    use gpui::{Entity, TestAppContext, VisualTestContext};

    use crate::root::{Root, refs::Level, sheets::Kind};

    /// A window as main.rs opens it over the fixture, then what `open` names opened in it as main.rs does.
    fn launched<'a>(cx: &'a mut TestAppContext, open: &str) -> (Entity<Root>, &'a mut VisualTestContext) {
        launched_on(cx, open, next_board::fixture())
    }

    /// `launched`, over this board (VEL-105: the fixture with its approvals, as POINTMAN_NEXT_APPROVALS=1 gives the stills).
    fn launched_on<'a>(cx: &'a mut TestAppContext, open: &str, board: next_board::SharedBoard) -> (Entity<Root>, &'a mut VisualTestContext) {
        cx.update(|cx| {
            next_theme::install(cx, "day");
            next_ui::text_input::bind_keys(cx);
        });
        let (root, cx) = cx.add_window_view(|window, cx| Root::new(board, next_theme::settings::Settings::default(), window, cx));
        let action = super::opens_at_launch(Some(open)).unwrap_or_else(|| panic!("{open:?} is a value it knows"));
        root.update_in(cx, |r, window, cx| {
            window.focus(&r.focus);
            assert!(super::open_at_launch(r, action, window, cx), "{open:?} opened");
        });
        (root, cx)
    }

    #[test]
    fn unset_or_unknown_opens_nothing() {
        assert_eq!(super::opens_at_launch(None), None);
        for v in ["", "Jump", "Settings", "new_thread", "1"] {
            assert_eq!(super::opens_at_launch(Some(v)), None, "{v:?}");
        }
        assert_eq!(super::opens_at_launch(Some(" jump ")), Some("go.jump"), "spaces around it are fine");
    }

    /// VEL-179: "sidebar-end" leaves the sidebar with the keys on its last row, J pressed from its first, for a still of
    /// the sidebar scrolled to keep that row in view
    #[gpui::test]
    fn sidebar_end_has_the_keys_on_the_sidebars_last_row(cx: &mut TestAppContext) {
        let (root, cx) = launched(cx, "sidebar-end");
        root.read_with(cx, |r, _| {
            assert_eq!(r.cursor, crate::sidebar::last(&r.rows), "the last row");
            assert_eq!(r.area, crate::root::Area::Sidebar, "the sidebar has the keys");
        });
    }

    /// MB-1012: "sign-in-allow" is Sign in waiting for the Mac's Allow, its 4 digits shown; "sign-in-refused" the code
    /// run out, said under the field
    #[gpui::test]
    fn sign_in_allow_shows_the_number_to_type_on_the_mac(cx: &mut TestAppContext) {
        let (root, cx) = launched(cx, "sign-in-allow");
        root.read_with(cx, |r, _| {
            let s = r.sheet.as_ref().filter(|s| s.kind == Kind::SignIn).expect("Sign in");
            assert_eq!(s.sign_in.as_ref().and_then(|i| i.allow.as_deref()), Some("4821"));
        });
    }

    #[gpui::test]
    fn sign_in_refused_says_why_with_no_number(cx: &mut TestAppContext) {
        let (root, cx) = launched(cx, "sign-in-refused");
        root.read_with(cx, |r, _| {
            let s = r.sheet.as_ref().expect("Sign in");
            assert_eq!(s.error.as_deref(), Some(next_live::sign_in::EXPIRED));
            assert_eq!(s.sign_in.as_ref().and_then(|i| i.allow.as_deref()), None, "no number once refused");
        });
    }

    #[gpui::test]
    fn sign_in_new_key_asks_before_trusting_it(cx: &mut TestAppContext) {
        let (root, cx) = launched(cx, "sign-in-new-key");
        root.read_with(cx, |r, _| {
            let s = r.sheet.as_ref().expect("Sign in");
            assert_eq!(s.error.as_deref(), Some(next_live::sign_in::NEW_KEY));
            assert!(s.sign_in.as_ref().and_then(|i| i.new_key.as_deref()).is_some_and(|l| l.contains("pin=")), "the link asked about");
        });
        root.read_with(cx, |r, cx| assert!(r.sheet_can_go(cx), "Trust the new key can be pressed"));
    }

    /// Jump To is the ⌘K bar's (VEL-75 b): "jump" puts the keys in it, with nothing over the window
    #[gpui::test]
    fn jump_puts_the_keys_in_the_bar(cx: &mut TestAppContext) {
        use gpui::Focusable;
        let (root, cx) = launched(cx, "jump");
        root.update_in(cx, |r, window, cx| assert!(r.search.field.focus_handle(cx).is_focused(window) && r.sheet.is_none() && r.refs.is_none()));
    }

    #[gpui::test]
    fn refs_opens_a_reference_on_the_inboxs_first_threads_newest_post(cx: &mut TestAppContext) {
        let (root, cx) = launched(cx, "refs");
        root.read_with(cx, |r, _| {
            let refs = r.refs.as_ref().expect("the picker is up");
            assert_eq!(refs.level, Level::Post, "a post's references: {}", refs.title);
            assert!(!refs.targets.is_empty());
            assert!(r.status.is_empty(), "nothing said instead: {:?}", r.status);
        });
    }

    #[gpui::test]
    fn new_thread_opens_new_thread(cx: &mut TestAppContext) {
        let (root, cx) = launched(cx, "new-thread");
        root.read_with(cx, |r, _| assert_eq!(r.sheet.as_ref().map(|s| s.kind), Some(Kind::Thread)));
    }

    #[gpui::test]
    fn new_channel_opens_new_channel(cx: &mut TestAppContext) {
        let (root, cx) = launched(cx, "new-channel");
        root.read_with(cx, |r, _| assert_eq!(r.sheet.as_ref().map(|s| s.kind), Some(Kind::Channel)));
    }

    #[gpui::test]
    fn new_dm_opens_new_dm(cx: &mut TestAppContext) {
        let (root, cx) = launched(cx, "new-dm");
        root.read_with(cx, |r, _| assert_eq!(r.sheet.as_ref().map(|s| s.kind), Some(Kind::Dm)));
    }

    #[gpui::test]
    fn shortcuts_opens_keyboard_shortcuts(cx: &mut TestAppContext) {
        let (root, cx) = launched(cx, "shortcuts");
        root.read_with(cx, |r, _| assert!(r.keymap));
    }

    /// Each line's words stay inside their column, on more lines where they're long, in 4, 3 and 2 columns: never on
    /// top of the next column's keys (shortcuts-day.png at bcd6de84: "From the reply box: select the newest post").
    #[gpui::test]
    fn shortcuts_words_wrap_inside_their_column(cx: &mut TestAppContext) {
        let (root, cx) = launched(cx, "shortcuts");
        let lines: Vec<String> = root.read_with(cx, |r, _| crate::root::keymap::groups(&r.keys).into_iter().flat_map(|(_, l)| l).map(|l| l.id).collect());
        let at = |cx: &mut VisualTestContext, what: &str, id: &str| {
            let key: &'static str = Box::leak(format!("keymap-{what}-{id}").into_boxed_str());
            cx.debug_bounds(key).unwrap_or_else(|| panic!("{key} drawn"))
        };
        for width in [1280., 960., 820.] {
            cx.simulate_resize(gpui::size(gpui::px(width), gpui::px(900.)));
            cx.run_until_parked();
            cx.update(|window, cx| window.draw(cx).clear());
            cx.run_until_parked();
            for id in &lines {
                let (line, words) = (at(cx, "line", id), at(cx, "what", id));
                assert!(words.right() <= line.right() + gpui::px(0.5), "{width}: {id}'s words end at {:?}, past their line's {:?}", words.right(), line.right());
            }
            let (long, short) = (at(cx, "what", "post.tab"), at(cx, "what", "go.jump"));
            assert!(long.size.height > short.size.height * 1.5, "{width}: the long words wrap: {:?} beside {:?}", long.size, short.size);
        }
    }

    #[gpui::test]
    fn update_opens_the_update_prompt(cx: &mut TestAppContext) {
        let (root, cx) = launched(cx, "update");
        root.read_with(cx, |r, _| assert!(r.updater.prompting && r.updater.asked, "Check for Updates…'s prompt"));
    }

    #[gpui::test]
    fn files_opens_the_files_screen_on_the_inboxs_first_thread(cx: &mut TestAppContext) {
        let (root, cx) = launched(cx, "files");
        root.read_with(cx, |r, _| {
            assert_eq!(r.place, crate::sidebar::Place::Files);
            assert_eq!(r.rows[r.cursor].place(), Some(&crate::sidebar::Place::Files), "its sidebar row picked");
            assert!(r.sheet.is_none() && r.refs.is_none(), "no sheet over it");
        });
    }

    #[gpui::test]
    fn files_zoomed_more_opens_files_and_asks_its_first_file_zoomed_with_more_open(cx: &mut TestAppContext) {
        let (root, cx) = launched(cx, "files-zoomed-more");
        root.read_with(cx, |r, _| assert_eq!(r.place, crate::sidebar::Place::Files));
        // the Files view made from here takes it: drawn, its first file is zoomed with More open
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear());
        cx.run_until_parked();
        let files = root.read_with(cx, |r, _| r.files_view()).expect("the files screen");
        files.read_with(cx, |f, _| assert!(f.more_open(), "More open"));
    }

    #[gpui::test]
    fn settings_general_opens_the_settings_window_on_general(cx: &mut TestAppContext) {
        unsafe { std::env::set_var("POINTMAN_NEXT_A11Y", "0") };
        let (_, cx) = launched(cx, "settings-general");
        let page = cx.update(|_, cx| {
            cx.windows().iter().find_map(|w| w.downcast::<next_settings::SettingsView>()).map(|w| w.read(cx).map(|v| v.page()))
        });
        assert_eq!(page.and_then(Result::ok), Some(next_settings::pages::Page::General));
    }

    /// Each Settings window's page, by window.
    fn settings_pages(cx: &mut VisualTestContext) -> Vec<Option<next_settings::pages::Page>> {
        cx.update(|_, cx| {
            let windows: Vec<_> = cx.windows().iter().filter_map(|w| w.downcast::<next_settings::SettingsView>()).collect();
            windows.into_iter().map(|w| w.read(cx).map(|v| v.page()).ok()).collect()
        })
    }

    #[gpui::test]
    fn show_settings_puts_the_open_settings_window_on_the_page_not_a_second_window(cx: &mut TestAppContext) {
        use next_settings::pages::Page;
        unsafe { std::env::set_var("POINTMAN_NEXT_A11Y", "0") };
        let (root, cx) = launched(cx, "settings-general");
        assert_eq!(settings_pages(cx), [Some(Page::General)]);
        cx.update(|_, cx| root.update(cx, |r, cx| r.show_settings(Page::Account, cx)));
        assert_eq!(settings_pages(cx), [Some(Page::Account)], "the open window, now on the Account");
        assert_eq!(cx.update(|_, cx| cx.windows().len()), 2, "still Settings beside the main window");
    }

    #[gpui::test]
    fn show_settings_opens_settings_on_the_page_when_none_is_open(cx: &mut TestAppContext) {
        use next_settings::pages::Page;
        unsafe { std::env::set_var("POINTMAN_NEXT_A11Y", "0") };
        let (root, cx) = launched(cx, "files");
        assert!(settings_pages(cx).is_empty());
        cx.update(|_, cx| root.update(cx, |r, cx| r.show_settings(Page::General, cx)));
        assert_eq!(settings_pages(cx), [Some(Page::General)]);
    }

    /// VEL-105: Settings on Privacy & Security; there with the vault's first item open (its page has Revoke); Account
    /// with Pair a Device's sheet up.
    #[gpui::test]
    fn settings_security_vault_item_and_pair_open_settings_there(cx: &mut TestAppContext) {
        use next_settings::pages::Page;
        unsafe { std::env::set_var("POINTMAN_NEXT_A11Y", "0") };
        let view = |cx: &mut VisualTestContext| cx.update(|_, cx| cx.windows().iter().find_map(|w| w.downcast::<next_settings::SettingsView>()).unwrap());
        let (_, cx) = launched(cx, "settings-security");
        assert_eq!(settings_pages(cx), [Some(Page::Security)]);
        let v = view(cx);
        let ids = cx.update(|_, cx| v.read(cx).map(|v| v.rows().iter().filter_map(|r| r.id.clone()).collect::<Vec<_>>()).unwrap());
        assert!(!ids.iter().any(|i| i == next_settings::security::REVOKE), "the vault's list, no item open: {ids:?}");
    }

    #[gpui::test]
    fn settings_vault_item_opens_the_vaults_first_item(cx: &mut TestAppContext) {
        use next_settings::pages::Page;
        unsafe { std::env::set_var("POINTMAN_NEXT_A11Y", "0") };
        let (_, cx) = launched(cx, "settings-vault-item");
        assert_eq!(settings_pages(cx), [Some(Page::Security)]);
        let v = cx.update(|_, cx| cx.windows().iter().find_map(|w| w.downcast::<next_settings::SettingsView>()).unwrap());
        let ids = cx.update(|_, cx| v.read(cx).map(|v| v.rows().iter().filter_map(|r| r.id.clone()).collect::<Vec<_>>()).unwrap());
        assert!(ids.iter().any(|i| i == next_settings::security::REVOKE), "an item's page (its Revoke): {ids:?}");
    }

    #[gpui::test]
    fn settings_pair_opens_pair_a_devices_sheet(cx: &mut TestAppContext) {
        use next_settings::pages::Page;
        unsafe { std::env::set_var("POINTMAN_NEXT_A11Y", "0") };
        let (_, cx) = launched(cx, "settings-pair");
        assert_eq!(settings_pages(cx), [Some(Page::Account)]);
        let v = cx.update(|_, cx| cx.windows().iter().find_map(|w| w.downcast::<next_settings::SettingsView>()).unwrap());
        assert_eq!(cx.update(|_, cx| v.read(cx).map(|v| v.pair_sheet_open()).ok()), Some(true));
    }

    /// VEL-105: Settings on Agents, on Machines (a keep-awake time's editor waits for the machine's schedule), and on
    /// Terminals.
    #[gpui::test]
    fn settings_agents_opens_settings_there(cx: &mut TestAppContext) {
        unsafe { std::env::set_var("POINTMAN_NEXT_A11Y", "0") };
        let (_, cx) = launched(cx, "settings-agents");
        assert_eq!(settings_pages(cx), [Some(next_settings::pages::Page::Agents)]);
    }

    #[gpui::test]
    fn settings_awake_opens_settings_on_machines(cx: &mut TestAppContext) {
        unsafe { std::env::set_var("POINTMAN_NEXT_A11Y", "0") };
        let (_, cx) = launched(cx, "settings-awake");
        assert_eq!(settings_pages(cx), [Some(next_settings::pages::Page::Machines)]);
    }

    #[gpui::test]
    fn settings_terminals_opens_settings_there(cx: &mut TestAppContext) {
        unsafe { std::env::set_var("POINTMAN_NEXT_A11Y", "0") };
        let (_, cx) = launched(cx, "settings-terminals");
        assert_eq!(settings_pages(cx), [Some(next_settings::pages::Page::Terminals)]);
    }

    /// VEL-105: @velocity's profile beside the Inbox's first thread, with Edit how it runs over it; your own profile.
    #[gpui::test]
    fn profile_agent_edit_opens_the_profile_and_its_editor(cx: &mut TestAppContext) {
        let (root, cx) = launched(cx, "profile-agent-edit");
        cx.update(|window, cx| window.draw(cx).clear());
        cx.update(|window, cx| window.draw(cx).clear());
        root.read_with(cx, |r, _| {
            assert_eq!(r.sheet.as_ref().map(|s| s.kind), Some(Kind::Agent));
            assert_eq!(r.sheet_title(), "How @velocity runs");
        });
    }

    #[gpui::test]
    fn profile_me_opens_your_profile(cx: &mut TestAppContext) {
        let (root, cx) = launched(cx, "profile-me");
        cx.update(|window, cx| window.draw(cx).clear());
        root.read_with(cx, |r, _| assert!(r.sheet.is_none(), "nothing over it"));
    }

    /// VEL-105: Needs you with its first approval's card picked, where Return and ⌫ go.
    #[gpui::test]
    fn needs_you_card_picks_the_first_approvals_card(cx: &mut TestAppContext) {
        // the approvals are the stills' (POINTMAN_NEXT_APPROVALS=1); the plain fixture has none, and there's no card to pick
        let board: next_board::SharedBoard = std::rc::Rc::new(std::cell::RefCell::new(next_board::FixtureBoard::new().with_approvals()));
        let first = board.borrow().approvals().first().map(|a| a.id.clone()).expect("the fixture has approvals");
        let (root, cx) = launched_on(cx, "needs-you-card", board);
        root.read_with(cx, |r, _| {
            let k = r.panels.focused_key().expect("a panel has the keys");
            assert_eq!(r.list_panels.get(&k).and_then(|s| s.picked.clone()), Some(first));
        });
    }

    #[gpui::test]
    fn no_window_made_in_a_test_has_your_settings_file(cx: &mut TestAppContext) {
        unsafe { std::env::set_var("POINTMAN_NEXT_A11Y", "0") };
        let (_, cx) = launched(cx, "settings");
        let file = cx.update(|_, cx| {
            cx.windows().iter().find_map(|w| w.downcast::<next_settings::SettingsView>()).map(|w| w.read(cx).map(|v| v.file().to_path_buf()))
        });
        let file = file.and_then(Result::ok).expect("the Settings window");
        // VEL-150: the Settings window wrote yours; zoom keys, Workflows' graph and the vim setting read or write it too
        let yours = std::path::PathBuf::from(std::env::var("HOME").unwrap_or_default()).join("Library");
        assert!(!file.starts_with(&yours), "the Settings window's file: {file:?}");
        assert_eq!(file, next_theme::settings::path(), "the one every reader and writer here goes to");
        let others = [
            ("layouts.json", crate::layout::path()),
            ("drafts.json", next_reply::drafts::Drafts::default_path()),
            ("files kept by name", next_files::local::named_dir("k")),
            ("offline copies and this Mac's device mark", next_live::places::folder()),
            ("caches", next_live::places::caches()),
            ("caches", next_theme::settings::caches()),
        ];
        for (what, place) in others {
            assert!(!place.starts_with(&yours), "{what}: {place:?}");
        }
    }

    /// EXT-197: `slash:<command>` opens the form or the picker that command needs, posting nothing
    #[gpui::test]
    fn slash_opens_the_form_or_picker_its_command_needs(cx: &mut TestAppContext) {
        for (text, kind, title) in [("/browser add spacesheep", Kind::Credential, "Add a Test login"), ("/browser test https://x", Kind::Machine, "/browser test")] {
            cx.update(|cx| {
                next_theme::install(cx, "day");
                next_ui::text_input::bind_keys(cx);
            });
            let (root, cx) = cx.add_window_view(|window, cx| Root::new(next_board::fixture(), next_theme::settings::Settings::default(), window, cx));
            root.update_in(cx, |r, window, cx| {
                window.focus(&r.focus);
                assert!(super::slash_at_launch(r, text, window, cx), "{text}");
            });
            cx.run_until_parked();
            cx.update(|window, cx| window.draw(cx).clear());
            cx.run_until_parked();
            root.read_with(cx, |r, _| assert_eq!((r.sheet.as_ref().map(|s| s.kind), r.sheet_title()), (Some(kind), title.to_string()), "{text}"));
        }
    }

    #[gpui::test]
    fn settings_opens_the_settings_window(cx: &mut TestAppContext) {
        // the Settings window attaches to AppKit's accessibility, which the test platform's windows don't have: off, as
        // POINTMAN_NEXT_A11Y=0 has it (only `a11y::attach` reads it, and the tests' own windows don't call that)
        unsafe { std::env::set_var("POINTMAN_NEXT_A11Y", "0") };
        let (_, cx) = launched(cx, "settings");
        assert_eq!(cx.update(|_, cx| cx.windows().len()), 2, "Settings beside the main window");
    }
}

#[cfg(test)]
mod test_board_tests {
    use next_live::test_board::{Facts, Source};

    #[test]
    fn settings_row_says_where_the_token_is_never_the_token() {
        assert_eq!(super::test_board_row(None), None, "none set: Off");
        let open = Facts { host: "test.pointman.network".into(), token: Some(Source::Keychain), problem: None };
        assert_eq!(
            super::test_board_row(Some(&open)),
            Some(next_settings::rows::TestBoard { host: "test.pointman.network".into(), token: Some("Token in the Keychain".into()), problem: None })
        );
        let refused = Facts { host: "james.pointman.network".into(), token: None, problem: Some("james.pointman.network is James's real board: a test board can never be it".into()) };
        let row = super::test_board_row(Some(&refused)).unwrap();
        assert_eq!((row.token, row.problem.as_deref()), (None, refused.problem.as_deref()));
    }
}
