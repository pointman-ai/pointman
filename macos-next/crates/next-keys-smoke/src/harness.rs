//! The app's window over the fixture board, as main.rs opens it: the key monitor first (`Root::on_key` through
//! `intercept_keystrokes`), then the window's own actions. Keys are pressed with keys.toml's spelling.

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
    /// one window at a time: the settings file and the reply box's drafts beside it are the process's
    _alone: MutexGuard<'static, ()>,
}

static ALONE: Mutex<()> = Mutex::new(());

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
    let (root, cx) = cx.add_window_view(|window, cx| {
        a11y::attach_untethered(window, cx, "Pointman Next");
        Root::new(next_board::fixture(), Settings::default(), window, cx)
    });
    cx.update(|window, cx| {
        a11y::add_screen(cx, &root);
        root.update(cx, |r, cx| r.install_menus(cx));
        window.focus(&root.read(cx).focus);
        let monitor = root.clone();
        cx.intercept_keystrokes(move |ev, window, cx| {
            let ks = ev.keystroke.clone();
            if monitor.update(cx, |r, cx| r.on_key(&ks, window, cx)) {
                cx.stop_propagation();
            }
        })
        .detach();
    });
    let mut s = Smoke { root, cx, _alone: alone };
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
    }

    pub fn read<T>(&mut self, f: impl FnOnce(&Root) -> T) -> T {
        self.cx.read_entity(&self.root, |r, _| f(r))
    }

    pub fn update<T>(&mut self, f: impl FnOnce(&mut Root, &mut gpui::Context<Root>) -> T) -> T {
        let out = self.root.update(self.cx, f);
        self.draw();
        out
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

    /// Opens the first channel with at least `n` threads, the keys in its thread list.
    pub fn channel_with_threads(&mut self, n: usize) -> String {
        self.update(|r, _| {
            let ids: Vec<String> = crate::sidebar::channel_order(&r.rows);
            let id = ids
                .into_iter()
                .find(|id| r.board.borrow().threads(id).len() >= n)
                .unwrap_or_else(|| panic!("no channel with {n} threads in the fixtures"));
            r.open_place(Place::Channel(id.clone()));
            r.area = Area::List;
            id
        })
    }
}
