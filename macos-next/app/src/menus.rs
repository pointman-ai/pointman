//! The menu bar, built from keys.toml's actions as the SwiftUI app's BoardCommands is (MessageBoardMacApp.swift): each
//! item is an action, its key is yours (a menu shows the action's first one-press key; a sequence has none).
//! Choosing an item runs the action by id (`Run`), the same code the key monitor runs.

use gpui::{Action, App, Div, ElementId, KeyBinding, Menu, MenuItem, SharedString, Stateful, SystemMenuType, div, prelude::*};
use next_actions::Keys;
use next_theme::Palette;
use next_theme::tokens::{Fill, Radius, Space, alpha, pt};

#[derive(Clone, PartialEq, Debug, Action)]
#[action(namespace = pointman, no_json)]
pub struct Run {
    pub id: SharedString,
}

gpui::actions!(pointman, [Quit, About]);

/// A menu's item, its name and its command id; `None` is a divider.
pub type Item = Option<(String, String)>;

/// the menus' items by title: `None` is a divider. The View menu's parts as the Swift app has them. `call`: the Thread
/// menu's call item, as ⇧⌘H would do now (CallToggle.title: Start a Call…, Join the Call, Leave the Call).
pub fn layout(channels: &[String], call: &str) -> Vec<(&'static str, Vec<Item>)> {
    let it = |name: &str, id: &str| Some((name.to_string(), id.to_string()));
    let file = vec![
        it("New Channel with a Post", "new.thread"),
        it("New Channel…", "new.channel"),
        it("New Direct Message…", "new.dm"),
        None,
        it("Choose Voice…", "profile.choose_voice"),
    ];
    let thread = vec![
        it("Reply", "thread.reply"),
        it("Attach Files…", "thread.attach"),
        it("Select a Post", "thread.select_post"),
        it("Edit Your Last Post…", "thread.edit_last"),
        it("Jump to Latest", "thread.jump_latest"),
        it("Go to the Thread's First Post", "thread.side_root"),
        None,
        it("Copy Link", "thread.copy_link"),
        it("Rename Channel…", "thread.rename"),
        it("Stop the Agent Working Here", "thread.stop_agent"),
        it("Show or Hide Agents at Work", "thread.status"),
        None,
        it(call, "thread.start_call"),
        it("Archive Channel", "thread.archive"),
        it("Mark Channel Read", "thread.mark_channel_read"),
    ];
    let view = vec![
        it("Reload", "view.refresh"),
        it("Force Reload", "view.force_reload"),
        None,
        it("Toggle Full Screen", "view.full_screen"),
        None,
        it("Actual Size", "view.actual_size"),
        it("Zoom In", "view.zoom_in"),
        it("Zoom Out", "view.zoom_out"),
        None,
        it("Show Terminal", "view.terminal"),
        it("Let an Agent into the Terminal…", "terminal.let_agent"),
        it("Take Back the Terminal", "terminal.take_back"),
        it("Control the Screen", "screen.control"),
        it("Show or Hide Sidebar", "view.sidebar"),
    ];
    let mut go = vec![it("Jump To…", "go.jump"), None, it("Inbox", "go.inbox"), it("Extensions", "go.extensions"), it("Workflows", "go.workflows"), it("Todos", "go.todos"), it("Open the Call", "go.call")];
    for (i, name) in channels.iter().take(9).enumerate() {
        go.push(Some((name.clone(), format!("go.channel_{}", i + 1))));
    }
    go.extend([
        None,
        it("Next Unread Channel", "go.next_unread"),
        it("Previous Unread Channel", "go.previous_unread"),
        it("Next in the Open List", "go.next_thread"),
        it("Previous in the Open List", "go.previous_thread"),
        it("Next Channel", "go.next_channel"),
        it("Previous Channel", "go.previous_channel"),
        None,
        it("Focus the Sidebar", "focus.sidebar"),
        it("Focus the List", "focus.threads"),
        None,
        it("Search", "go.search"),
    ]);
    let today = vec![it("New Todo", "today.add_todo"), it("Todo History", "today.history")];
    vec![("File", file), ("Channel", thread), ("View", view), ("Go", go), ("Today", today)]
}

/// The keys.toml action a drop-down's row does, for the key it shows: a menu's own run id (row.*, side.*) as the
/// action whose key does the same; an action's id as it is.
pub fn key_id(run: &str) -> &str {
    match run {
        "row.read" => "list.mark_read",
        "row.complete" => "needs.complete",
        "row.dismiss" => "needs.dismiss",
        "side.rename" => "sidebar.rename",
        "side.delete" | "side.leave" => "sidebar.delete",
        "side.up" => "sidebar.move_up",
        "side.down" => "sidebar.move_down",
        "side.move_to" => "sidebar.move_to",
        "side.open" => "sidebar.open",
        other => other,
    }
}

/// The key a drop-down's row shows: its action's first key in force (yours, else keys.toml's), as symbols (⌘D).
pub fn key(keys: &Keys, run: &str) -> Option<String> {
    keys.keys(key_id(run)).first().map(|t| t.symbol())
}

/// A drop-down's row: its words, then its key at the right in the dim style. Every in-window menu draws its rows with it.
pub fn row(id: impl Into<ElementId>, words: impl IntoElement, key: Option<String>, p: &Palette) -> Stateful<Div> {
    div()
        .id(id)
        .relative()
        .flex()
        .items_center()
        .gap(pt(Space::M))
        .px(pt(Space::S))
        .py(pt(Space::XS))
        .rounded(pt(Radius::CHIP))
        .cursor_pointer()
        .whitespace_nowrap()
        .hover(|d| d.bg(alpha(p.accent, Fill::CHIP)))
        .child(div().flex_1().min_w_0().child(words))
        .children(key.map(|k| div().flex_none().text_color(p.dim).child(k)))
}

/// Sets the menu bar and the keys the menus show. Call again when your keys change, and when the call item's words do.
pub fn install(cx: &mut App, keys: &Keys, channel_names: &[String], call: &str) {
    let mut bindings = vec![];
    let mut menus = vec![Menu {
        name: next_ui::APP_NAME.into(),
        items: vec![
            MenuItem::action("About Pointman", About),
            MenuItem::action("Check for Updates…", Run { id: "app.check_updates".into() }),
            MenuItem::separator(),
            MenuItem::action("Settings…", Run { id: "settings.open".into() }),
            MenuItem::separator(),
            MenuItem::os_submenu("Services", SystemMenuType::Services),
            MenuItem::separator(),
            MenuItem::action("Quit Pointman", Quit),
        ],
    }];
    for (name, items) in layout(channel_names, call) {
        let mut out = vec![];
        for item in items {
            match item {
                None => out.push(MenuItem::separator()),
                Some((title, id)) => {
                    if keys.action(&id).is_none() {
                        continue;
                    }
                    if let Some(k) = keys.menu_key(&id) {
                        // a terminal keeps every key without ⌘ (keys.toml): a menu's ⌃` or ⌃C isn't the menu's there
                        let context = if k.mods & next_actions::CMD != 0 { None } else { Some("!Terminal") };
                        bindings.push(KeyBinding::new(&k.gpui(), Run { id: id.clone().into() }, context));
                    }
                    out.push(MenuItem::action(title, Run { id: id.into() }));
                }
            }
        }
        menus.push(Menu { name: name.into(), items: out });
    }
    if let Some(k) = keys.menu_key("settings.open") {
        bindings.push(KeyBinding::new(&k.gpui(), Run { id: "settings.open".into() }, None));
    }
    cx.clear_key_bindings();
    next_ui::text_input::bind_keys(cx);
    next_reply::bind_keys(cx, keys);
    bindings.push(KeyBinding::new("cmd-q", Quit, None));
    cx.bind_keys(bindings);
    cx.set_menus(menus);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_menu_item_names_an_action_in_keys_toml() {
        let keys = Keys::builtin();
        for (menu, items) in layout(&["a".into()], "Start a Call…") {
            for (name, id) in items.into_iter().flatten() {
                assert!(keys.action(&id).is_some(), "{menu} › {name}: no action {id}");
            }
        }
    }

    #[test]
    fn the_channel_items_are_the_first_nine() {
        let names: Vec<String> = (0..12).map(|i| format!("c{i}")).collect();
        let go = layout(&names, "Start a Call…").into_iter().find(|m| m.0 == "Go").unwrap().1;
        assert_eq!(go.iter().flatten().filter(|(_, id)| id.starts_with("go.channel_")).count(), 9);
    }

    /// VEL-211: a drop-down row's key is the one in force, keys.toml's until you rebind it; a menu's own run ids show
    /// the key of the action that does the same, and a row with none shows none.
    #[test]
    fn a_rows_key_is_the_one_in_force() {
        let mut keys = Keys::builtin();
        assert_eq!(key(&keys, "panels.new").as_deref(), Some("\u{2318}D"));
        assert_eq!(key(&keys, "side.rename").as_deref(), Some("R"));
        assert_eq!(key(&keys, "row.copy_link"), None);
        keys.adopt(&[("app.keys.panels.new".to_string(), vec!["ctrl+cmd+p".to_string()])].into());
        assert_eq!(key(&keys, "panels.new").as_deref(), Some("\u{2303}\u{2318}P"));
    }

    #[test]
    fn every_row_alias_names_an_action_in_keys_toml() {
        let keys = Keys::builtin();
        for run in ["row.read", "row.complete", "row.dismiss", "side.rename", "side.delete", "side.leave", "side.up", "side.down", "side.move_to", "side.open"] {
            assert!(keys.action(key_id(run)).is_some(), "{run}");
        }
    }

    /// dd-calls (VEL-109): the Thread menu's call item says what ⇧⌘H would do (CallToggle.title)
    #[test]
    fn the_thread_menus_call_item_says_what_the_key_would_do() {
        let thread = layout(&[], "Leave the Call").into_iter().find(|m| m.0 == "Channel").unwrap().1;
        assert!(thread.iter().flatten().any(|(title, id)| title == "Leave the Call" && id == "thread.start_call"));
    }
}
