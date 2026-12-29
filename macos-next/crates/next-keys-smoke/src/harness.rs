//! The app's window over the fixture board, as main.rs opens it: the key monitor first (`pointman_next::monitor_keys`,
//! the main window's keys to `Root::on_key`), then the window's own actions. Keys are pressed with keys.toml's spelling.

use std::sync::{Mutex, MutexGuard, Once};

use gpui::{Entity, Focusable, TestAppContext, VisualTestContext, prelude::*};
use next_theme::settings::Settings;
use next_ui::a11y;
use next_ui::accesskit::{Node, NodeId};

pub use crate::root::{Area, Root};
pub use crate::sidebar::Place;

/// The settings file the window reads and writes (zoom, keys): a scratch one, never yours.
fn scratch_settings() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let dir = std::env::temp_dir().join(format!("next-keys-smoke-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("a scratch folder");
        // SAFETY: once, before any test reads the environment (every test comes through here first). A test window has
        // no platform window for a second window's tree to attach to (Settings): POINTMAN_NEXT_A11Y=0 leaves it off
        // there; the main window's tree is untethered (`attach_untethered`) and stays.
        unsafe {
            std::env::set_var("POINTMAN_NEXT_SETTINGS", dir.join("settings.toml"));
            std::env::set_var("POINTMAN_NEXT_A11Y", "0");
        }
    });
}

pub struct Smoke<'a> {
    pub root: Entity<Root>,
    pub cx: &'a mut VisualTestContext,
    /// the board the window reads
    pub fixture: std::rc::Rc<std::cell::RefCell<next_board::FixtureBoard>>,
    /// the window's tree as macOS's adapter holds it: every frame's update goes through it, as the app's window sends
    /// it, so an update the adapter would panic on (and abort the app) fails the scenario
    tree: Option<accesskit_consumer::Tree>,
    /// one window at a time: the settings file and the reply box's drafts beside it are the process's
    _alone: MutexGuard<'static, ()>,
}

static ALONE: Mutex<()> = Mutex::new(());

/// The adapter's side of an update (AppKit's notifications): nothing to tell here.
struct Unheard;

impl accesskit_consumer::TreeChangeHandler for Unheard {
    fn node_added(&mut self, _: &accesskit_consumer::NodeRef) {}
    fn node_updated(&mut self, _: &accesskit_consumer::NodeRef, _: &accesskit_consumer::NodeRef) {}
    fn focus_moved(&mut self, _: Option<&accesskit_consumer::NodeRef>, _: Option<&accesskit_consumer::NodeRef>) {}
    fn node_removed(&mut self, _: &accesskit_consumer::NodeRef) {}
}

/// Opens the main window on the fixture board, with the keys where the app starts them (the sidebar, on Today).
pub fn open(cx: &mut TestAppContext) -> Smoke<'_> {
    let alone = ALONE.lock().unwrap_or_else(|e| e.into_inner());
    scratch_settings();
    // no draft from the scenario before
    let settings = next_theme::settings::path();
    let _ = std::fs::remove_file(settings.with_file_name("drafts.json"));
    let _ = std::fs::remove_file(&settings);
    cx.update(|cx| {
        next_theme::install(cx, "night");
        next_ui::text_input::bind_keys(cx);
    });
    // the fixture itself, kept to read what went to core (Today's inputs), as Swift's SmokeToday records them
    let fixture = std::rc::Rc::new(std::cell::RefCell::new(next_board::FixtureBoard::new()));
    let board: next_board::SharedBoard = fixture.clone();
    let (root, cx) = cx.add_window_view(|window, cx| {
        a11y::attach_untethered(window, cx, next_ui::APP_NAME);
        Root::new(board.clone(), Settings::default(), window, cx)
    });
    cx.update(|window, cx| {
        a11y::add_screen(cx, &root);
        root.update(cx, |r, cx| r.install_menus(cx));
        window.focus(&root.read(cx).focus);
        pointman_next::monitor_keys(root.clone(), window.window_handle().window_id(), cx).detach();
    });
    let mut s = Smoke { root, cx, fixture, tree: None, _alone: alone };
    s.draw();
    s
}

/// keys.toml's spelling ("opt+cmd+up", "ctrl+w>h", "g>g", "delete") as GPUI's ("alt-cmd-up", "ctrl-w h", "g g",
/// "backspace").
pub fn gpui_keys(spec: &str) -> String {
    spec.split('>')
        .map(|step| {
            step.split('+')
                .map(|p| match p {
                    "opt" => "alt",
                    "delete" => "backspace",
                    "pageup" => "pageup",
                    other => other,
                })
                .collect::<Vec<_>>()
                .join("-")
        })
        .collect::<Vec<_>>()
        .join(" ")
}

impl Smoke<'_> {
    /// One key or a sequence, as keys.toml writes them; several, space-separated ("j j k", "ctrl+w>v").
    pub fn press(&mut self, keys: &str) {
        for k in keys.split_whitespace() {
            self.cx.simulate_keystrokes(&gpui_keys(k));
        }
        self.draw();
    }

    /// Typing (each character a key), as `simulate_input`.
    pub fn type_text(&mut self, text: &str) {
        self.cx.simulate_input(text);
        self.draw();
    }

    pub fn draw(&mut self) {
        self.cx.run_until_parked();
        self.cx.update(|window, cx| window.draw(cx).clear());
        self.cx.run_until_parked();
        let update = self.cx.update(|window, cx| a11y::tree_update(cx, window));
        match &mut self.tree {
            Some(tree) => tree.update_and_process_changes(update, &mut Unheard),
            None => self.tree = Some(accesskit_consumer::Tree::new(update, true)),
        }
    }

    pub fn read<T>(&mut self, f: impl FnOnce(&Root) -> T) -> T {
        self.cx.read_entity(&self.root, |r, _| f(r))
    }

    pub fn update<T>(&mut self, f: impl FnOnce(&mut Root, &mut gpui::Context<Root>) -> T) -> T {
        let out = self.root.update(self.cx, f);
        self.draw();
        out
    }

    /// As `update`, with the window: what moves the keys needs it.
    pub fn with_window<T>(&mut self, f: impl FnOnce(&mut Root, &mut gpui::Window, &mut gpui::Context<Root>) -> T) -> T {
        let root = self.root.clone();
        let out = self.cx.update(|window, cx| root.update(cx, |r, cx| f(r, window, cx)));
        self.draw();
        out
    }

    /// Your keys as core keeps them (`app.keys.<id>`, VEL-108): each action's set on the board, as Settings › Keys
    /// or the Swift app sets it, and taken as the window takes a change on the board.
    pub fn your_keys(&mut self, keys: &[(&str, &[&str])]) {
        let values = keys.iter().map(|(id, list)| (format!("{}{id}", next_board::KEYS_PREFIX), serde_json::json!(list))).collect();
        next_board::Board::set_config(&mut *self.fixture.borrow_mut(), values).expect("your keys");
        self.update(|r, cx| r.sync_board(cx));
    }

    /// The settings file as `toml` (`[compose]\nvim = true`), taken as the window takes a change to it.
    pub fn settings(&mut self, toml: &str) {
        std::fs::write(next_theme::settings::path(), toml).expect("the scratch settings file");
        self.with_window(|r, window, cx| {
            r.settings_seen = None;
            r.check_settings(window, cx);
        });
    }

    /// The panels' tile ids, in reading order.
    pub fn panels(&mut self) -> Vec<u64> {
        self.read(|r| r.panels.tiles.leaves().iter().map(|t| t.id).collect())
    }

    pub fn focused_panel(&mut self) -> u64 {
        self.read(|r| r.panels.tiles.focused)
    }

    /// The thread the window's posts and reply box are on (the active thread panel's).
    pub fn thread(&mut self) -> Option<String> {
        self.read(|r| r.item_ix.and_then(|i| r.items.get(i)).and_then(|i| i.thread.clone()))
    }

    pub fn area(&mut self) -> Area {
        self.read(|r| r.area)
    }

    pub fn place(&mut self) -> Place {
        self.read(|r| r.place.clone())
    }

    /// whether the reply box has GPUI's focus: what you type goes there
    pub fn typing(&mut self) -> bool {
        let reply = self.read(|r| r.reply.clone());
        self.cx.update(|window, cx| reply.focus_handle(cx).is_focused(window))
    }

    /// Whether one of Today's fields (Add a todo, a todo's text) has the keys.
    pub fn today_typing(&mut self) -> bool {
        let today = self.read(|r| r.today.clone());
        self.cx.update(|window, cx| today.read(cx).typing(window, cx))
    }

    /// What's gone to core from Today, in words (`todos/todos add milk`).
    pub fn today_sent(&self) -> Vec<String> {
        self.fixture.borrow().today.inputs.iter().map(|(s, b, i)| format!("{s}/{b} {}", next_board::today::words(i))).collect()
    }

    /// The window's focused node, as the accessibility tree would send it.
    pub fn focused(&mut self) -> NodeId {
        self.cx.update(|window, cx| a11y::focused(cx, window))
    }

    /// The reply box's text.
    pub fn reply_text(&mut self) -> String {
        let reply = self.read(|r| r.reply.clone());
        self.cx.read_entity(&reply, |r, cx| r.text(cx))
    }

    /// The window's accessibility tree now: (id, node).
    pub fn nodes(&mut self) -> Vec<(u64, Node)> {
        let window = self.cx.update(|window, _| window.window_handle().window_id());
        self.cx.update(|_, cx| a11y::nodes(cx, window).into_iter().map(|(id, n)| (id.0, n)).collect())
    }

    /// A node's children as macOS's adapter gives them to VoiceOver (AXChildren: those `common_filter` keeps), by id,
    /// with their bounds in the window.
    pub fn ax_children(&self, id: u64) -> Vec<(u64, Option<next_ui::accesskit::Rect>)> {
        let state = self.tree.as_ref().expect("a frame drawn").state();
        let node = state.node_by_tree_local_id(NodeId(id), next_ui::accesskit::TreeId::ROOT).unwrap_or_else(|| panic!("{id} in the tree"));
        node.filtered_children(accesskit_consumer::common_filter)
            .map(|c| (state.locate_node(c.id()).expect("its id").0.0, c.bounding_box()))
            .collect()
    }

    /// The selected node's id among ids in `range`.
    pub fn selected_id_in(&mut self, range: std::ops::Range<u64>) -> Option<u64> {
        self.nodes().into_iter().find(|(id, n)| range.contains(id) && n.is_selected() == Some(true)).map(|(id, _)| id)
    }

    /// The selected node's label among ids in `range` (a screen's list), as agent-desktop would read it.
    pub fn selected_in(&mut self, range: std::ops::Range<u64>) -> Option<String> {
        self.nodes()
            .into_iter()
            .find(|(id, n)| range.contains(id) && n.is_selected() == Some(true))
            .map(|(_, n)| n.label().unwrap_or_default().to_string())
    }

    /// The sidebar row the keys are on, by title.
    pub fn sidebar_row(&mut self) -> String {
        self.read(|r| r.rows.get(r.cursor).map(|row| row.title().to_string()).unwrap_or_default())
    }

    /// Puts the keys in the sidebar on the row titled `title` (and opens it, as moving onto a place does).
    pub fn sidebar_to(&mut self, title: &str) {
        self.update(|r, _| {
            let ix = r.rows.iter().position(|row| row.title() == title).unwrap_or_else(|| panic!("no sidebar row {title}"));
            r.cursor = ix;
            r.area = Area::Sidebar;
            r.open_row(ix);
        });
    }

    /// Opens the Inbox, with at least `n` channels in its list, the keys in it: the first one's id (a channel has no list
    /// of its own, MB-821). The sample has four with something new, and the launch reads the one Today opens: three.
    pub fn inbox_with(&mut self, n: usize) -> String {
        self.update(|r, _| {
            r.open_place(Place::Inbox);
            assert!(r.items.len() >= n, "the fixture's Inbox has {} of {n}", r.items.len());
            r.area = Area::List;
            r.items[0].thread.clone().expect("a channel")
        })
    }

    /// Opens the sidebar's first channel, the keys in its posts: its id.
    pub fn a_channel(&mut self) -> String {
        self.update(|r, _| {
            let id = crate::sidebar::channel_order(&r.rows).into_iter().next().expect("a channel");
            r.open_place(Place::Channel(id.clone()));
            r.area = Area::Thread;
            id
        })
    }
}
