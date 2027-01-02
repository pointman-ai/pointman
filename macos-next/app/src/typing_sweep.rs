//! dd-tasks (VEL-149): the typing sweep. Every text input in the window, in each layout it can be in, gets every key a
//! person types without ⌘ ⌥ ⌃ (each letter both cases, each digit and punctuation mark, Space, the arrows, Home, End,
//! ⌦, and every key keys.toml binds without them), one at a time, through the window's real key path (the key monitor,
//! then the window). After each key the input holds exactly what was typed, it still has the keys, and nothing else in
//! the window moved: no panel opened, closed or took the keys, no list or post moved, no menu or sheet came up, nothing
//! was copied, opened or sent.
//!
//! The inputs come from the code, not from a list: `next_ui::text_input::made` has every input alive, each with where in
//! the code it was made, and the sweep clicks into each one a layout shows. And each place in the code that makes an
//! input must have been swept, so an input added later fails here until a layout below shows it.
//!
//! A child module of root.rs, so it reaches the window's own fields.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use gpui::{App, Entity, EntityId, Keystroke, Modifiers, TestAppContext, VisualTestContext, Window};
use next_actions::Stroke;
use next_ui::text_input::{self, TextInput};

use super::panels::{Panel, SidePlace};
use super::*;

/// What a key typed into an empty input should leave there: its character, or nothing (an arrow, Home, ⌦).
fn typed(key: &str) -> String {
    Keystroke::parse(key).expect("a key").with_simulated_ime().key_char.unwrap_or_default()
}

/// Every key the sweep types: each letter both cases, each digit and punctuation mark with and without ⇧, Space, the
/// arrows, Home, End and ⌦, and every key without ⌘ ⌥ ⌃ that keys.toml binds (a one-key shortcut added later is swept
/// without anyone listing it). Not Return, Tab or Esc: each input does its own thing with them (sends, moves on, gives
/// the keys back), as it should. Not F-keys: nobody types them.
fn sweep_keys(keys: &next_actions::Keys) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    let mut add = |k: String| {
        if !out.contains(&k) {
            out.push(k);
        }
    };
    for c in ('a'..='z').chain('0'..='9').chain("`-=[]\\;',./".chars()) {
        add(c.to_string());
        add(format!("shift-{c}"));
    }
    for k in ["space", "left", "right", "up", "down", "home", "end", "delete"] {
        add(k.to_string());
    }
    for k in one_key_shortcuts(keys).into_keys() {
        add(k);
    }
    out.retain(|k| !matches!(k.as_str(), "enter" | "shift-enter" | "tab" | "shift-tab" | "escape" | "shift-escape"));
    out
}

/// Keys a field may hand on instead of typing them, each with why: the Mac's own pattern, not a shortcut firing. A
/// field's code place (as `name` gives it, from macos-next) and the keys.
///
/// A Settings form's one-line fields (Add MCP Server's, New Secret's): Return, ↓ and ↑ leave the field for the next or
/// previous row, its text kept, as Swift's form (McpServerForm.swift's `McpField`); then the keys are the page's. Allowed
/// only because no bare key one ↓ or ↑ out of a field can reach removes, saves or closes on one press: on the form's rows
/// ↑ ↓ j k move, ← h off a choice goes back to the page list, / to Settings' search, ← → h l on a choice change it,
/// Space and Return flip a switch, start typing in a field, add a header, or ask first (Remove Server…); ⌫ on a header
/// asks first; and out of the last field before a Cancel, ↓ and Return go to the form's main button, not Cancel.
/// Space and Return on Cancel, Add or Store are two or more rows away; Esc is the form's Cancel, as on the Mac.
const HANDS_ON: [(&str, &[&str], &str); 6] = [
    ("app/src/search.rs:", &["down", "up"], "↓ ↑ in a field with a list under it go into the list (Spotlight, Finder's search)"),
    ("crates/next-trace/src/navigator.rs:", &["down", "up"], "the traces' search: ↓ ↑ go into the list under it"),
    ("crates/next-workflows/src/lib.rs:", &["down", "up"], "the workflows' search: ↓ ↑ go into the list under it"),
    ("crates/next-extensions/src/lib.rs:", &["down"], "the extensions' search: ↓ goes into the cards under it (↑, nothing above it, stays)"),
    ("crates/next-settings/src/lib.rs:", &["down", "up"], "Settings' search: ↓ ↑ go into the rows under it"),
    ("crates/next-settings/src/mcp_form.rs:", &["down", "up"], "a Settings form's field: ↓ ↑ leave it for the next or previous row, its text kept (Swift's form)"),
];

/// Whether `key` is one `input` (its `name`) may hand on.
fn hands_on(input: &str, key: &str) -> bool {
    HANDS_ON.iter().any(|(at, keys, _)| input.starts_with(at) && keys.contains(&key))
}

/// keys.toml's keys with no ⌘ ⌥ ⌃ (a sequence by its first key: g of gg), as GPUI writes them, each with the actions it
/// starts. F-keys aren't typing, so they aren't here.
fn one_key_shortcuts(keys: &next_actions::Keys) -> BTreeMap<String, Vec<String>> {
    let mut out: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for a in keys.actions_here() {
        for t in keys.keys(&a.id) {
            let s: &Stroke = t.first();
            if s.is_command() || s.is_function() {
                continue;
            }
            out.entry(s.gpui()).or_default().push(a.id.clone());
        }
    }
    out
}

/// A panel's kind, for what changed.
fn kind(p: &Panel) -> &'static str {
    match p {
        Panel::Thread(_) => "thread",
        Panel::Project(_) => "project",
        Panel::Workflows(_) => "workflows",
        Panel::Today(_) => "today",
        Panel::Todos(_) => "todos",
        Panel::Traces(_) => "traces",
        Panel::Trace(..) => "trace",
        Panel::Extensions(_) => "extensions",
        Panel::Pane(..) => "pane",
        Panel::Settings(_) => "settings",
        Panel::Terminal(..) => "terminal",
        Panel::Pinned(_) => "pinned",
        Panel::Machines(_) => "machines",
        Panel::Telemetry(_) => "telemetry",
        Panel::Inbox => "inbox",
        Panel::NeedsYou => "needs you",
        Panel::Side(_) => "side thread",
        Panel::Page(_) => "page",
        Panel::Kept(_) => "kept",
        Panel::Card(_) => "card",
    }
}

/// What a key typed into an input mustn't change, by name.
fn state(r: &Root, cx: &App) -> BTreeMap<&'static str, String> {
    let leaves: Vec<String> = r
        .panels
        .tiles
        .leaves()
        .iter()
        .map(|t| match t.content.key() {
            Some(k) => format!("{k}={}", r.panels.held.get(&k).map(kind).unwrap_or("?")),
            None => "empty".into(),
        })
        .collect();
    let mut sides: Vec<String> =
        r.panels.inside.iter().map(|(k, s)| format!("{k}:{} at {:?}", s.root, s.posts.read(cx).selected())).collect();
    sides.sort();
    let mut keyed: Vec<&String> = r.panels.keyed.iter().collect();
    keyed.sort();
    BTreeMap::from([
        ("panels", leaves.join(" ")),
        ("panel with the keys", format!("{:?}", r.panels.focused_key())),
        ("zoomed", format!("{}", r.panels.tiles.zoomed.is_some())),
        ("side threads", sides.join(" ")),
        ("side threads with the keys", format!("{keyed:?}")),
        ("area", format!("{:?}", r.area)),
        ("place", format!("{:?}", r.place)),
        ("thread", format!("{:?}", r.current_thread())),
        ("list row", format!("{:?}", r.item_ix)),
        ("sidebar row", format!("{}", r.cursor)),
        ("post picked", format!("{:?} {:?}", r.post_ix, r.posts_view.as_ref().map(|v| v.read(cx).selected()))),
        ("ringed", format!("{:?}", r.posts_view.as_ref().map(|v| v.read(cx).ringed().is_some()))),
        ("posts", format!("{}", r.posts.len())),
        (
            "menus",
            format!(
                "thread {} post {} new {} layout {:?} panel {}",
                r.thread_menu,
                r.post_menu.is_some(),
                r.new_menu,
                r.panels.layout_menu,
                r.panels.panel_menu.is_some()
            ),
        ),
        (
            "sheets",
            format!(
                "sheet {} keys {} refs {} call {} name {}",
                r.sheet.is_some(),
                r.keymap,
                r.refs.is_some(),
                r.call_start.is_some(),
                r.panels.naming.is_some()
            ),
        ),
        ("waiting for a next key", format!("{}", r.keys.pending.is_some())),
        ("windows", format!("{}", cx.windows().len())),
        ("status", r.status.clone()),
    ])
}

fn draw(cx: &mut VisualTestContext) {
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear());
    cx.run_until_parked();
}

fn act(root: &Entity<Root>, cx: &mut VisualTestContext, id: &str) {
    cx.update(|window, cx| root.update(cx, |r, cx| r.run(id, window, cx)));
    draw(cx);
}

/// The window on `thread`, the keys in its panel.
fn open_thread(root: &Entity<Root>, cx: &mut VisualTestContext, thread: &str) {
    root.update(cx, |r, _| {
        r.open_place(Place::Channel(thread.into()));
        r.area = Area::Thread;
    });
    draw(cx);
}

/// Two channel panels side by side: the planning channel, and another opened in the new panel (Channel in its picker).
fn beside_a_thread(root: &Entity<Root>, cx: &mut VisualTestContext) {
    open_thread(root, cx, "ch_28818");
    act(root, cx, "panels.split_right");
    let ks = Keystroke::parse("1").expect("a key");
    cx.update(|window, cx| root.update(cx, |r, cx| r.on_key(&ks, window, cx)));
    draw(cx);
    root.update(cx, |r, _| r.open_place(Place::Channel("ch_17421".into())));
    draw(cx);
    root.read_with(cx, |r, _| assert_eq!((r.panels.count(), r.current_thread().as_deref()), (2, Some("ch_17421"))));
}

/// VEL-208: Today in its panel beside the open thread, with the keys.
fn today_panel(root: &Entity<Root>, cx: &mut VisualTestContext) {
    cx.update(|window, cx| root.update(cx, |r, cx| r.open_side_panel(crate::sidebar::SidePanel::Today, window, cx)));
    draw(cx);
}

/// The thread, and beside it the fixture's `pane` in a panel of its own, with the keys.
fn extension_pane(root: &Entity<Root>, cx: &mut VisualTestContext, pane: &str) {
    open_thread(root, cx, "ch_28818");
    let spec = root.read_with(cx, |r, _| {
        let panes = r.board.borrow().panes();
        panes.iter().find(|p| p.id.as_deref() == Some(pane)).map(next_panes::one::spec_of).expect("the fixture's pane")
    });
    cx.update(|window, cx| {
        root.update(cx, |r, cx| {
            r.open_pane_panel(&spec, None, window, cx);
            r.enter_panel(false, window, cx);
        })
    });
    draw(cx);
}

/// A click, through the window's tree, on the first node whose id `pick` takes (as VoiceOver's press); none: nothing.
fn click_in_tree(root: &Entity<Root>, cx: &mut VisualTestContext, pick: impl Fn(&str) -> bool) {
    act_in_tree(root, cx, next_ui::accesskit::Action::Click, pick);
}

/// VoiceOver's `action` on the first node of the window's tree whose id `pick` takes; none: nothing.
fn act_in_tree(root: &Entity<Root>, cx: &mut VisualTestContext, action: next_ui::accesskit::Action, pick: impl Fn(&str) -> bool) {
    let window = root.read_with(cx, |r, _| r.window_id);
    let node = cx.update(|_, cx| next_ui::a11y::nodes(cx, window).into_iter().find(|(_, n)| n.author_id().is_some_and(&pick)).map(|(i, _)| i));
    if let Some(node) = node {
        use next_ui::accesskit::{ActionRequest, TreeId};
        let req = ActionRequest { action, target_tree: TreeId::ROOT, target_node: node, data: None };
        cx.update(|window, cx| next_ui::a11y::perform(cx, window, req));
    }
    draw(cx);
}

/// Where a person clicks an input: in view first. One out of view is wheeled into it, as a person scrolls the panel or
/// sheet it's in, then clicked where it is now.
///
/// In view means inside the area its scrolling parents leave it (`TextInput::shown_in`), not only inside the window: the
/// workflow editor is a card 36 rem tall in the middle of the window, and its step cards scroll inside it, so a field
/// further down is drawn inside the window but cut off by the card's page, and a click there lands on the card's foot
/// or the backdrop. Near the window's foot it isn't clickable either: under the panels sit the status line (a strip's
/// 30 pt) and the gaps and padding round a panel and its pane, about 51 pt in all, so an input drawn in that band is
/// under the status line.
///
/// The wheel goes over the middle of that area, in the input's column: its scrolling body is there. Done when the
/// input's middle is in it, or the wheel no longer moves it (its panel's end).
fn into_view(vcx: &mut VisualTestContext, input: &Entity<TextInput>) -> gpui::Bounds<gpui::Pixels> {
    let mut last = None;
    for _ in 0..12 {
        let (bounds, clip) = vcx.update(|_, cx| {
            let t = input.read(cx);
            (t.bounds().expect("drawn"), t.shown_in().expect("drawn"))
        });
        let size = vcx.update(|window, _| window.viewport_size());
        let (top, foot) = (clip.top().max(px(8.)), clip.bottom().min(size.height - px(Parts::PANEL_STRIP + 30.)));
        let y = bounds.center().y;
        if (y >= top && y <= foot) || last == Some(bounds) {
            return bounds;
        }
        last = Some(bounds);
        let x = bounds.center().x.max(clip.left().max(px(8.))).min(clip.right().min(size.width - px(8.)));
        let mid = if top < foot { (top + foot) / 2. } else { size.height / 2. };
        vcx.simulate_event(gpui::ScrollWheelEvent {
            position: gpui::point(x, mid),
            delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.), mid - y)),
            ..Default::default()
        });
        draw(vcx);
    }
    vcx.update(|_, cx| input.read(cx).bounds()).expect("drawn")
}

/// Workflows, a workflow's editor open on it (↩ on its row; in a panel with one column ↩ shows it first, and again opens
/// its editor).
fn workflow_editor(root: &Entity<Root>, cx: &mut VisualTestContext) -> Option<Entity<next_workflows::WorkflowsView>> {
    root.update_in(cx, |r, window, cx| r.run("go.workflows", window, cx));
    draw(cx);
    let v = root.read_with(cx, |r, _| r.workflows_view())?;
    for _ in 0..2 {
        if v.read_with(cx, |v, _| v.editor.is_none()) {
            cx.update(|window, cx| v.update(cx, |v, cx| v.run("workflows.open", window, cx)));
            draw(cx);
        }
    }
    assert!(v.read_with(cx, |v, _| v.editor.is_some()), "its editor");
    Some(v)
}

/// A layout the inputs are swept in, and how the window gets there.
struct Case {
    name: &'static str,
    set: fn(&Entity<Root>, &mut VisualTestContext),
}

fn cases() -> Vec<Case> {
    let mut out = vec![
        Case { name: "a thread alone", set: |root, cx| open_thread(root, cx, "ch_28818") },
        Case {
            name: "a thread with a side thread open in it",
            set: |root, cx| {
                open_thread(root, cx, "ch_30003");
                cx.update(|window, cx| {
                    root.update(cx, |r, cx| r.open_side("ch_30003", "post_70008", None, SidePlace::Inside, false, window, cx))
                });
                draw(cx);
            },
        },
        Case { name: "a thread beside a thread", set: beside_a_thread },
        Case {
            name: "editing your last post",
            set: |root, cx| {
                open_thread(root, cx, "ch_28818");
                act(root, cx, "thread.edit_last");
            },
        },
        Case {
            name: "an agent's form",
            set: |root, cx| {
                open_thread(root, cx, "ch_28818");
                let field = |name: &str, plain| next_posts::secret_ask::FormField { name: name.into(), label: name.into(), plain, optional: false };
                let form = next_posts::secret_ask::FormAsk {
                    post: "post_sweep".into(),
                    name: "browser.zoom".into(),
                    title: "Zoom login".into(),
                    by: "boardsmith".into(),
                    fields: vec![field("EMAIL", true), field("PASSWORD", false)],
                    ..Default::default()
                };
                root.update(cx, |r, cx| r.want_form(form, None, cx));
                draw(cx);
                draw(cx);
            },
        },
        Case {
            name: "an extension's credential form",
            set: |root, cx| {
                open_thread(root, cx, "ch_28818");
                let form = next_board::ext_forms::fixture().remove(0);
                root.update(cx, |r, cx| r.want_credential_form(form, None, None, cx));
                draw(cx);
                draw(cx);
            },
        },
        // EXT-197: browser's open form (a value's name and the value, the Sign-in page), and the command picker
        Case {
            name: "an extension's open form",
            set: |root, cx| {
                open_thread(root, cx, "ch_28818");
                root.update(cx, |r, cx| r.want_credential_form(next_board::ext_forms::browser(), Some("spacesheep".into()), None, cx));
                draw(cx);
                draw(cx);
            },
        },
        Case {
            name: "an extension's open form, Enter values",
            set: |root, cx| {
                open_thread(root, cx, "ch_28818");
                root.update(cx, |r, cx| r.want_credential_form(next_board::ext_forms::browser(), Some("spacesheep".into()), None, cx));
                draw(cx);
                draw(cx);
                root.update_in(cx, |r, window, cx| r.credential_side(false, window, cx));
                draw(cx);
            },
        },
        Case {
            name: "a command's picker",
            set: |root, cx| {
                open_thread(root, cx, "ch_28818");
                let reply = root.read_with(cx, |r, _| r.reply.clone());
                reply.update(cx, |b, cx| b.send_text("/browser test https://x", cx));
                draw(cx);
                draw(cx);
            },
        },
        Case {
            name: "New Channel",
            set: |root, cx| {
                open_thread(root, cx, "ch_28818");
                act(root, cx, "new.channel");
            },
        },
        Case {
            name: "New Direct Message",
            set: |root, cx| {
                open_thread(root, cx, "ch_28818");
                act(root, cx, "new.dm");
            },
        },
        Case {
            name: "editing a todo",
            set: |root, cx| {
                today_panel(root, cx);
                let today = root.read_with(cx, |r, _| r.today.clone());
                if let Some(id) = today.read_with(cx, |t, _| t.todos().first().map(|i| i.id.clone())) {
                    cx.update(|window, cx| today.update(cx, |t, cx| t.start_edit(&id, window, cx)));
                }
                draw(cx);
            },
        },
        Case {
            name: "a file's Share sheet",
            set: |root, cx| {
                open_thread(root, cx, "ch_28818");
                cx.update(|window, cx| {
                    root.update(cx, |r, cx| r.open_file_panel("file_2610", None, None, Some("ch_28818"), window, cx))
                });
                draw(cx);
                let files = root.read_with(cx, |r, _| {
                    r.panels.held.values().find_map(|p| match p {
                        Panel::Card(super::panels::task_panels::Card::File(v, _)) => Some(v.clone()),
                        _ => None,
                    })
                });
                if let Some(v) = files {
                    v.update(cx, |v, cx| v.run("files.share", cx));
                }
                draw(cx);
            },
        },
        Case {
            name: "the ⌘K bar",
            set: |root, cx| {
                open_thread(root, cx, "ch_28818");
                act(root, cx, "go.jump");
            },
        },
        Case {
            name: "New Channel",
            set: |root, cx| {
                open_thread(root, cx, "ch_28818");
                act(root, cx, "new.thread");
            },
        },
        Case {
            name: "Rename",
            set: |root, cx| {
                open_thread(root, cx, "ch_28818");
                act(root, cx, "thread.rename");
            },
        },
        Case {
            name: "Save Layout",
            set: |root, cx| {
                // its name field needs two panels to name
                beside_a_thread(root, cx);
                act(root, cx, "panels.save_layout");
            },
        },
        Case {
            name: "Today",
            set: |root, cx| today_panel(root, cx),
        },
        Case {
            name: "a file beside the thread (a video)",
            set: |root, cx| {
                open_thread(root, cx, "ch_28818");
                cx.update(|window, cx| {
                    root.update(cx, |r, cx| r.open_file_panel("file_2610", None, Some(4.0), Some("ch_28818"), window, cx))
                });
                draw(cx);
            },
        },
        Case {
            name: "a thread in a call",
            set: |root, cx| {
                open_thread(root, cx, next_board::calls_fixture::LIVE_THREAD);
                act(root, cx, "thread.start_call");
                cx.update(|window, cx| {
                    root.update(cx, |r, cx| {
                        r.sync_board(cx);
                        r.bring_calls_forward(window, cx);
                    })
                });
                draw(cx);
            },
        },
        Case {
            name: "Workflows",
            set: |root, cx| {
                root.update_in(cx, |r, window, cx| r.run("go.workflows", window, cx));
                draw(cx);
            },
        },
        Case {
            name: "a workflow's editor",
            set: |root, cx| {
                workflow_editor(root, cx);
            },
        },
        Case {
            // ⌥⌘E from the step cards: the file as text (with the graph up, the graph stands where the text would be)
            name: "a workflow's editor on its file",
            set: |root, cx| {
                if let Some(v) = workflow_editor(root, cx) {
                    v.update(cx, |v, cx| v.make_shows(false, cx));
                    draw(cx);
                    cx.simulate_keystrokes("alt-cmd-e");
                    draw(cx);
                }
            },
        },
        Case {
            // Make's Steps: each step's fields
            name: "a workflow's editor on its step cards",
            set: |root, cx| {
                if let Some(v) = workflow_editor(root, cx) {
                    v.update(cx, |v, cx| v.make_shows(false, cx));
                    draw(cx);
                }
            },
        },
        Case { name: "an extension's pane (a form and a checklist)", set: |root, cx| extension_pane(root, cx, "pane_6") },
        Case {
            // a checklist row's menu (VoiceOver's Show Menu on its row), then Edit: its own box, the row's text in it
            name: "an extension's pane, a checklist row being changed",
            set: |root, cx| {
                extension_pane(root, cx, "pane_6");
                act_in_tree(root, cx, next_ui::accesskit::Action::ShowContextMenu, |id| id.starts_with("pane-check-"));
                click_in_tree(root, cx, |id| id.starts_with("pane-menu-") && id.ends_with("-edit"));
            },
        },
        Case { name: "a thread beside an extension's video pane", set: |root, cx| extension_pane(root, cx, "pane_4") },
        Case {
            name: "a board pane with a card open",
            set: |root, cx| {
                extension_pane(root, cx, "pane_1");
                // the board has the keys: to In Progress's card, ↩ opens it beside the board with its boxes
                cx.simulate_keystrokes("down right right enter");
                draw(cx);
            },
        },
        Case {
            name: "Traces",
            set: |root, cx| {
                root.update(cx, |r, _| r.open_place(Place::Traces));
                draw(cx);
            },
        },
        Case {
            name: "a trace",
            set: |root, cx| {
                root.update(cx, |r, _| r.open_place(Place::Traces));
                draw(cx);
                if let Some(v) = root.read_with(cx, |r, _| r.traces.clone()) {
                    v.update(cx, |n, cx| n.open("ch_28818", true, cx));
                }
                draw(cx);
            },
        },
        Case {
            name: "Files",
            set: |root, cx| {
                root.update(cx, |r, _| r.open_place(Place::Files));
                draw(cx);
            },
        },
        Case {
            name: "Extensions",
            set: |root, cx| {
                open_thread(root, cx, "ch_28818");
                act(root, cx, "go.extensions");
            },
        },
    ];
    // a terminal panel runs a shell: the Mac's
    if cfg!(target_os = "macos") {
        out.push(Case {
            name: "a thread beside a terminal",
            set: |root, cx| {
                open_thread(root, cx, "ch_28818");
                act(root, cx, "view.terminal");
            },
        });
    }
    out
}

/// A fresh window in `case`, with its key monitor (kept alive by the subscription), and the inputs it made that it
/// shows, in a set order (where each was made, then top to bottom, left to right).
fn window<'a>(
    cx: &'a mut TestAppContext,
    case: &Case,
) -> (Entity<Root>, &'a mut VisualTestContext, gpui::Subscription, Vec<Entity<TextInput>>) {
    let before: HashSet<EntityId> = cx.update(|cx| text_input::made(cx).iter().map(|i| i.entity_id()).collect());
    let (root, vcx) = cx.add_window_view(|window, cx| {
        next_ui::a11y::attach_untethered(window, cx, next_ui::APP_NAME);
        Root::new(next_board::fixture(), Settings::default(), window, cx)
    });
    vcx.simulate_resize(gpui::size(px(1600.), px(1000.)));
    let id = vcx.update(|window, _| window.window_handle().window_id());
    let monitor = vcx.update(|_, cx| crate::monitor_keys(root.clone(), id, cx));
    (case.set)(&root, vcx);
    forget_where_drawn(vcx);
    draw(vcx);
    let inputs = shown_inputs(vcx, &before);
    (root, vcx, monitor, inputs)
}

/// Every input forgets where it was drawn, so the next frame says which are on screen: an input drawn once keeps where it
/// was (Today's panel once opened, so Add a todo would look shown in every layout, and a thread's reply box under
/// Workflows, Traces or Files). Each is told it changed, so the views it's in draw afresh rather than from the cache
/// (the list's column, the posts) and those on screen say where they are again.
fn forget_where_drawn(vcx: &mut VisualTestContext) {
    vcx.update(|_, cx| {
        for i in text_input::made(cx) {
            i.update(cx, |t, cx| {
                t.forget_bounds();
                cx.notify();
            });
        }
    });
}

fn close(cx: &mut VisualTestContext) {
    cx.update(|window, _| window.remove_window());
    cx.run_until_parked();
}

/// An input by where it was made and what it shows empty, for the report.
fn name(input: &TextInput) -> String {
    let b = input.born();
    format!("{}:{} ({:?})", short(b.file()), b.line(), input.placeholder())
}

/// A path from the workspace's macos-next folder on.
fn short(file: &str) -> String {
    let file = file.replace('\\', "/");
    for start in ["app/src/", "crates/"] {
        if let Some(i) = file.find(start) {
            return file[i..].to_string();
        }
    }
    file
}

struct Leak {
    case: &'static str,
    input: String,
    key: String,
    what: Vec<String>,
}

/// Everything that changed from `before` to `after`, in words.
fn changes(before: &BTreeMap<&'static str, String>, after: &BTreeMap<&'static str, String>) -> Vec<String> {
    before
        .iter()
        .filter(|(k, v)| after.get(*k) != Some(*v))
        .map(|(k, v)| format!("{k}: {v:?} → {:?}", after.get(*k).cloned().unwrap_or_default()))
        .collect()
}

/// The places in the code that make a text input (`TextInput::new(` or `TextInput::multiline(` outside next-ui itself,
/// its examples and test modules), as `path:line` from macos-next.
fn made_in_code() -> BTreeSet<String> {
    let top = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).parent().expect("macos-next").to_path_buf();
    let mut files = vec![];
    let mut dirs = vec![top.join("app/src")];
    if let Ok(crates) = std::fs::read_dir(top.join("crates")) {
        for c in crates.flatten() {
            if c.file_name() != "next-ui" {
                dirs.push(c.path().join("src"));
            }
        }
    }
    while let Some(d) = dirs.pop() {
        let Ok(entries) = std::fs::read_dir(&d) else { continue };
        for e in entries.flatten() {
            let p = e.path();
            if p.is_dir() {
                dirs.push(p);
            } else if p.extension().is_some_and(|x| x == "rs") {
                files.push(p);
            }
        }
    }
    let mut out = BTreeSet::new();
    for f in files {
        let Ok(text) = std::fs::read_to_string(&f) else { continue };
        let rel = f.strip_prefix(&top).unwrap_or(&f).to_string_lossy().replace('\\', "/");
        if rel == "app/src/typing_sweep.rs" {
            continue;
        }
        // after `#[cfg(test)]` (and any more attributes), a `mod … {`: tests down to its `}` at the same indent (rustfmt's),
        // not the rest of the file: sheets.rs has a small one near its top
        let mut test_cfg = false;
        let mut tests_end: Option<String> = None;
        for (n, line) in text.lines().enumerate() {
            let t = line.trim();
            if let Some(end) = &tests_end {
                if line == end {
                    tests_end = None;
                }
                continue;
            }
            if t.starts_with("#[cfg(test)]") {
                test_cfg = true;
                continue;
            }
            if test_cfg && (t.starts_with("mod ") || t.starts_with("pub mod ")) && t.ends_with('{') {
                tests_end = Some(format!("{}}}", &line[..line.len() - line.trim_start().len()]));
                test_cfg = false;
                continue;
            }
            if !t.starts_with("#[") {
                test_cfg = false;
            }
            if t.starts_with("//") {
                continue;
            }
            if line.contains("TextInput::new(") || line.contains("TextInput::multiline(") {
                out.insert(format!("{rel}:{}", n + 1));
            }
        }
    }
    out
}

/// Types `keys[*at..]` into `input`, which has the keys, one at a time (emptied before each), until one does more than
/// type: that key and what it did. `state` is what nothing typed may change.
fn type_keys(
    vcx: &mut VisualTestContext,
    input: &Entity<TextInput>,
    keys: &[String],
    at: &mut usize,
    typed_keys: &mut usize,
    state: &dyn Fn(&App) -> BTreeMap<&'static str, String>,
) -> Option<(String, Vec<String>)> {
    let label = vcx.update(|_, cx| name(input.read(cx)));
    while *at < keys.len() {
        let key = keys[*at].clone();
        *at += 1;
        if hands_on(&label, &key) {
            continue;
        }
        // emptied without a draw: the window's input handler is still this input's from the last one
        input.update(vcx, |i, cx| i.set_text("", cx));
        vcx.run_until_parked();
        let clip = vcx.read_from_clipboard().and_then(|c| c.text());
        let url = vcx.opened_url();
        let before = vcx.update(|_, cx| state(cx));
        vcx.simulate_keystrokes(&key);
        draw(vcx);
        *typed_keys += 1;
        let after = vcx.update(|_, cx| state(cx));
        let mut what = changes(&before, &after);
        let got = input.read_with(vcx, |i, _| i.value().to_string());
        if got != typed(&key) {
            what.insert(0, format!("the input has {got:?}, not {:?}", typed(&key)));
        }
        if !vcx.update(|window, cx| input.focus_handle(cx).is_focused(window)) {
            what.insert(0, "the input lost the keys".into());
        }
        if vcx.read_from_clipboard().and_then(|c| c.text()) != clip {
            what.push("the clipboard changed".into());
        }
        if vcx.opened_url() != url {
            what.push(format!("opened {:?}", vcx.opened_url()));
        }
        if !what.is_empty() {
            return Some((key, what));
        }
    }
    None
}

/// Draws another window's view (Settings) as its window's root.
struct Host(gpui::AnyView);
impl gpui::Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl gpui::IntoElement {
        gpui::div().size_full().child(self.0.clone())
    }
}

/// A layout of the Settings window, and how it gets there.
struct SettingsCase {
    name: &'static str,
    set: fn(&Entity<next_settings::SettingsView>, &mut VisualTestContext),
    /// the board it opens on: the fixture's, or one with an extension's own page (EXT-190)
    board: fn() -> next_board::SharedBoard,
}

/// EXT-190: the fixture with an extension installed whose page has a field of its own (ambient's movie).
fn with_extension_page() -> next_board::SharedBoard {
    let mut f = next_board::FixtureBoard::new();
    let ambient = serde_json::json!({
        "id": "ambient", "name": "Ambient", "version": "0.1.0", "kind": "KIND_EXTENSION", "runsIn": "RUNS_IN_NODE",
        "state": "STATE_READY",
        "settings": {"type": "object", "properties": {"movie": {"type": "string", "title": "Movie"}}},
        "settingsPage": {"title": "Ambient", "keys": ["app.panes.blur", "movie"]}
    });
    f.extensions.push(serde_json::from_value(ambient).expect("an extension"));
    std::rc::Rc::new(std::cell::RefCell::new(f))
}

fn settings_cases() -> Vec<SettingsCase> {
    vec![
        SettingsCase { name: "Settings as it opens", set: |_, _| {}, board: next_board::fixture },
        SettingsCase { name: "Settings: Add MCP Server", set: |v, cx| add_mcp_server(v, cx), board: next_board::fixture },
        SettingsCase {
            // ↩ on its Name: the row's field has the keys
            name: "Settings: Add MCP Server, typing its Name",
            set: |v, cx| {
                add_mcp_server(v, cx);
                cx.simulate_keystrokes("enter");
                draw(cx);
            },
            board: next_board::fixture,
        },
        SettingsCase {
            // Signs in with: A header (→), then ↩ on the header's secret: New Secret…, the keys in its value
            name: "Settings: Add MCP Server, New Secret… for its header",
            set: |v, cx| {
                add_mcp_server(v, cx);
                if settings_stop(v, cx, "mcp.edit.auth") {
                    cx.simulate_keystrokes("right");
                    draw(cx);
                    if settings_stop(v, cx, "mcp.edit.secret.0.value") {
                        cx.simulate_keystrokes("enter");
                        draw(cx);
                    }
                }
            },
            board: next_board::fixture,
        },
        SettingsCase {
            // EXT-190: an extension's own page, ↩ on its Movie: the row's field has the keys
            name: "Settings: an extension's page, typing its Movie",
            set: |v, cx| {
                v.update(cx, |v, cx| {
                    v.open_page(next_settings::pages::Page::Extension(0), cx);
                    v.enter_page(cx);
                });
                draw(cx);
                if settings_stop(v, cx, "ext.ambient.movie") {
                    cx.simulate_keystrokes("enter");
                    draw(cx);
                }
            },
            board: with_extension_page,
        },
    ]
}

/// Settings › Agents › Add MCP Server: its form, the keys on its Name.
fn add_mcp_server(v: &Entity<next_settings::SettingsView>, cx: &mut VisualTestContext) {
    v.update(cx, |v, cx| {
        v.open_page(next_settings::pages::Page::Agents, cx);
        v.open_form(None, cx);
    });
    draw(cx);
}

/// ↓ through Settings' rows to the stop `id`; whether it got there.
fn settings_stop(v: &Entity<next_settings::SettingsView>, cx: &mut VisualTestContext, id: &str) -> bool {
    for _ in 0..16 {
        if v.read_with(cx, |v, _| v.stop_id() == Some(id)) {
            return true;
        }
        cx.simulate_keystrokes("down");
        draw(cx);
    }
    false
}

/// A Settings window as ⌘, opens it (on a settings file of the test's own) in `case`, and the inputs it shows, in a
/// set order.
fn settings_window<'a>(
    cx: &'a mut TestAppContext,
    case: &SettingsCase,
) -> (Entity<next_settings::SettingsView>, &'a mut VisualTestContext, Vec<Entity<TextInput>>) {
    let before: HashSet<EntityId> = cx.update(|cx| text_input::made(cx).iter().map(|i| i.entity_id()).collect());
    let file = std::env::temp_dir().join(format!("next-typing-sweep-{}.toml", std::process::id()));
    let board = case.board;
    let (host, vcx) = cx.add_window_view(move |window, cx| {
        next_ui::a11y::attach_untethered(window, cx, "Settings");
        Host(next_settings::view_with(board(), file, cx).into())
    });
    vcx.simulate_resize(gpui::size(px(880.), px(720.)));
    draw(vcx);
    let view = host.read_with(vcx, |h, _| h.0.clone().downcast::<next_settings::SettingsView>().ok().expect("the Settings view"));
    (case.set)(&view, vcx);
    forget_where_drawn(vcx);
    draw(vcx);
    let inputs = shown_inputs(vcx, &before);
    (view, vcx, inputs)
}

/// The inputs made since `before` that were drawn, in a set order: where each was made, then top to bottom, left to
/// right.
fn shown_inputs(vcx: &mut VisualTestContext, before: &HashSet<EntityId>) -> Vec<Entity<TextInput>> {
    vcx.update(|_, cx| {
        let mut v: Vec<(String, i64, i64, Entity<TextInput>)> = text_input::made(cx)
            .into_iter()
            .filter(|i| !before.contains(&i.entity_id()))
            .filter_map(|i| {
                let t = i.read(cx);
                let b = t.bounds()?;
                Some((t.born().to_string(), f32::from(b.origin.y) as i64, f32::from(b.origin.x) as i64, i.clone()))
            })
            .collect();
        v.sort_by(|a, b| (&a.0, a.1, a.2).cmp(&(&b.0, b.1, b.2)));
        v.into_iter().map(|(_, _, _, i)| i).collect()
    })
}

/// How many inputs each layout shows, so a field that stops being drawn fails here by its layout's name (VEL-193: ten
/// layouts lost the ⌘K bar and the sweep only typed less). Several panels on a channel have the bar's button, not its
/// field. A layout that gains or loses an input changes its number here.
const SHOWS: [(&str, usize); 37] = [
    ("a thread alone", 2),
    ("a thread with a side thread open in it", 3),
    ("a thread beside a thread", 2),
    ("editing your last post", 2),
    ("an agent's form", 4),
    ("an extension's credential form", 5),
    ("an extension's open form", 5),
    ("an extension's open form, Enter values", 6),
    ("a command's picker", 4),
    ("New Channel", 4),
    ("New Direct Message", 3),
    ("editing a todo", 3),
    ("a file's Share sheet", 2),
    ("the ⌘K bar", 2),
    ("New Channel", 4),
    ("Rename", 3),
    ("Save Layout", 3),
    ("Today", 2),
    ("a file beside the thread (a video)", 1),
    ("a thread in a call", 1),
    ("Workflows", 2),
    ("a workflow's editor", 2),
    ("a workflow's editor on its file", 3),
    ("a workflow's editor on its step cards", 11),
    ("an extension's pane (a form and a checklist)", 3),
    ("an extension's pane, a checklist row being changed", 4),
    ("a thread beside an extension's video pane", 1),
    ("a board pane with a card open", 4),
    ("Traces", 2),
    ("a trace", 3),
    ("Files", 2),
    ("Extensions", 2),
    ("Settings as it opens", 1),
    ("Settings: Add MCP Server", 1),
    ("Settings: Add MCP Server, typing its Name", 2),
    ("Settings: Add MCP Server, New Secret… for its header", 2),
    ("Settings: an extension's page, typing its Movie", 2),
];

/// A terminal panel runs a shell: the Mac's (`cases`).
#[cfg(target_os = "macos")]
const SHOWS_MAC: [(&str, usize); 1] = [("a thread beside a terminal", 2)];
#[cfg(not(target_os = "macos"))]
const SHOWS_MAC: [(&str, usize); 0] = [];

#[gpui::test]
fn each_layout_shows_its_inputs(cx: &mut TestAppContext) {
    cx.update(|cx| {
        next_theme::install(cx, "day");
        next_ui::text_input::bind_keys(cx);
    });
    let mut shown: Vec<(&str, Vec<String>)> = vec![];
    let mut no_bar: Vec<&str> = vec![];
    for case in cases() {
        let (root, vcx, monitor, inputs) = window(cx, &case);
        // the ⌘K bar's field, or its button: never neither, never both (VEL-193)
        let field = root.read_with(vcx, |r, _| inputs.contains(&r.search.field));
        if field == root.read_with(vcx, |r, _| r.bar_folded) {
            no_bar.push(case.name);
        }
        shown.push((case.name, inputs.iter().map(|i| vcx.update(|_, cx| name(i.read(cx)))).collect()));
        drop(monitor);
        close(vcx);
    }
    for case in settings_cases() {
        let (_, vcx, inputs) = settings_window(cx, &case);
        shown.push((case.name, inputs.iter().map(|i| vcx.update(|_, cx| name(i.read(cx)))).collect()));
        close(vcx);
    }
    let want: Vec<(&str, usize)> = SHOWS.into_iter().chain(SHOWS_MAC).collect();
    let mut sorted = want.clone();
    sorted.sort();
    let mut got: Vec<(&str, usize)> = shown.iter().map(|(n, i)| (*n, i.len())).collect();
    got.sort();
    let report: String = shown.iter().map(|(n, i)| format!("  {n}: {} {i:?}\n", i.len())).collect();
    assert!(no_bar.is_empty(), "layouts that don't show one of the ⌘K bar and its button: {no_bar:?}");
    assert_eq!(got, sorted, "what each layout shows:\n{report}");
}

/// The sweep. Fails on any leak, and on any place in the code that makes an input no layout here showed.
#[gpui::test]
fn typing_in_any_input_never_triggers_a_shortcut(cx: &mut TestAppContext) {
    cx.update(|cx| {
        next_theme::install(cx, "day");
        next_ui::text_input::bind_keys(cx);
    });
    // the window's own keys: keys.toml's and those the screens add (Keys::register), as a window has them
    let (keys, shortcuts) = {
        let (root, vcx, monitor, _) = window(cx, &Case { name: "keys", set: |_, _| {} });
        let got = root.read_with(vcx, |r, _| (sweep_keys(&r.keys), one_key_shortcuts(&r.keys)));
        drop(monitor);
        close(vcx);
        got
    };
    let mut leaks: Vec<Leak> = vec![];
    let mut swept: BTreeSet<String> = BTreeSet::new();
    let mut seen: BTreeSet<String> = BTreeSet::new();
    let mut unreachable: Vec<String> = vec![];
    let mut two_clicks: Vec<String> = vec![];
    let mut typed_keys = 0usize;

    for case in cases() {
        let count = {
            let (_, vcx, monitor, inputs) = window(cx, &case);
            let n = inputs.len();
            drop(monitor);
            close(vcx);
            n
        };
        for n in 0..count {
            let mut at = 0;
            let mut first = true;
            while at < keys.len() {
                let (root, vcx, monitor, inputs) = window(cx, &case);
                let Some(input) = inputs.get(n).cloned() else {
                    drop(monitor);
                    close(vcx);
                    break;
                };
                let label = vcx.update(|_, cx| name(input.read(cx)));
                seen.insert(label.clone());
                // into it as a person gets there: a click in it
                let bounds = into_view(vcx, &input);
                vcx.simulate_click(bounds.center(), Modifiers::none());
                draw(vcx);
                let has_keys = |vcx: &mut VisualTestContext| vcx.update(|window: &mut Window, cx| input.focus_handle(cx).is_focused(window));
                if !has_keys(vcx) {
                    // a person clicks again: the first may only have picked its panel
                    let bounds = into_view(vcx, &input);
                    vcx.simulate_click(bounds.center(), Modifiers::none());
                    draw(vcx);
                    if has_keys(vcx) && first {
                        two_clicks.push(format!("{}: {label}", case.name));
                    }
                }
                if !has_keys(vcx) {
                    if first {
                        let covered = root.read_with(vcx, |r, _| r.sheet.is_some() || r.panels.naming.is_some());
                        let cut_off = vcx.update(|_, cx| {
                            let t = input.read(cx);
                            t.bounds().zip(t.shown_in()).is_some_and(|(b, clip)| !clip.contains(&b.center()))
                        });
                        let why = if covered {
                            " (under the sheet)"
                        } else if cut_off {
                            " (outside the area it scrolls in)"
                        } else {
                            ""
                        };
                        unreachable.push(format!("{}: {label}{why}", case.name));
                    }
                    drop(monitor);
                    close(vcx);
                    break;
                }
                first = false;
                swept.insert(vcx.update(|_, cx| {
                    let b = input.read(cx).born();
                    format!("{}:{}", short(b.file()), b.line())
                }));
                let r = root.clone();
                if let Some((key, what)) = type_keys(vcx, &input, &keys, &mut at, &mut typed_keys, &|cx| state(r.read(cx), cx)) {
                    leaks.push(Leak { case: case.name, input: label.clone(), key, what });
                }
                drop(monitor);
                close(vcx);
            }
        }
    }

    // the Settings window's inputs: its keys are its own (the main window's monitor doesn't see them)
    for case in settings_cases() {
        let count = {
            let (_, vcx, inputs) = settings_window(cx, &case);
            let n = inputs.len();
            close(vcx);
            n
        };
        for n in 0..count {
            let mut at = 0;
            let mut first = true;
            while at < keys.len() {
                let (view, vcx, inputs) = settings_window(cx, &case);
                let Some(input) = inputs.get(n).cloned() else {
                    close(vcx);
                    break;
                };
                let label = vcx.update(|_, cx| name(input.read(cx)));
                seen.insert(label.clone());
                let bounds = into_view(vcx, &input);
                vcx.simulate_click(bounds.center(), Modifiers::none());
                draw(vcx);
                if !vcx.update(|window, cx| input.focus_handle(cx).is_focused(window)) {
                    if first {
                        unreachable.push(format!("{}: {label}", case.name));
                    }
                    close(vcx);
                    break;
                }
                first = false;
                swept.insert(vcx.update(|_, cx| {
                    let b = input.read(cx).born();
                    format!("{}:{}", short(b.file()), b.line())
                }));
                let v = view.clone();
                let settings_state = move |cx: &App| {
                    BTreeMap::from([("Settings page", format!("{:?}", v.read(cx).page())), ("windows", format!("{}", cx.windows().len()))])
                };
                if let Some((key, what)) = type_keys(vcx, &input, &keys, &mut at, &mut typed_keys, &settings_state) {
                    leaks.push(Leak { case: case.name, input: label.clone(), key, what });
                }
                close(vcx);
            }
        }
    }

    // the terminal itself: every key goes to it, none is the window's
    #[cfg(target_os = "macos")]
    {
        let case = Case {
            name: "a terminal",
            set: |root, cx| {
                open_thread(root, cx, "ch_28818");
                act(root, cx, "view.terminal");
            },
        };
        let mut at = 0;
        while at < keys.len() {
            let (root, vcx, monitor, _) = window(cx, &case);
            if !vcx.update(|window, cx| Terminals::focused(window, cx)) {
                unreachable.push("a terminal: Show Terminal didn't give it the keys".into());
                drop(monitor);
                close(vcx);
                break;
            }
            while at < keys.len() {
                let key = keys[at].clone();
                at += 1;
                let before = vcx.update(|_, cx| state(root.read(cx), cx));
                vcx.simulate_keystrokes(&key);
                draw(vcx);
                typed_keys += 1;
                let after = vcx.update(|_, cx| state(root.read(cx), cx));
                let mut what = changes(&before, &after);
                if !vcx.update(|window, cx| Terminals::focused(window, cx)) {
                    what.insert(0, "the terminal lost the keys".into());
                }
                if !what.is_empty() {
                    leaks.push(Leak { case: case.name, input: "the terminal itself".into(), key, what });
                    break;
                }
            }
            drop(monitor);
            close(vcx);
        }
    }

    let in_code = made_in_code();
    let not_swept: Vec<&String> = in_code
        .iter()
        .filter(|site| !swept.contains(*site))
        .collect();
    // a swept input the code scan didn't find: the scan is wrong, and so is every count it makes
    let not_scanned: Vec<&String> = swept.iter().filter(|site| !in_code.contains(*site)).collect();
    let mut report = format!(
        "typing sweep: {} keys ({} of them keys.toml's one-key shortcuts), {} inputs swept of {} made in the code, {} keys typed\n",
        keys.len(),
        shortcuts.len(),
        in_code.len() - not_swept.len(),
        in_code.len(),
        typed_keys
    );
    for s in &swept {
        report += &format!("  swept: {s}\n");
    }
    if !leaks.is_empty() {
        report += &format!("\n{} LEAKS: a key typed into an input did something else\n", leaks.len());
        for l in &leaks {
            let fires = shortcuts.get(&l.key).map(|a| a.join(", ")).unwrap_or_default();
            report += &format!("  [{}] {} | key {:?} (keys.toml: {fires}) | {}\n", l.case, l.input, l.key, l.what.join("; "));
        }
    }
    if !not_swept.is_empty() {
        report += &format!("\n{} places in the code make an input no layout here showed (add a case that shows it):\n", not_swept.len());
        for s in &not_swept {
            report += &format!("  {s}\n");
        }
    }
    if !not_scanned.is_empty() {
        report += &format!("\n{} swept inputs the code scan didn't find (fix made_in_code):\n", not_scanned.len());
        for s in &not_scanned {
            report += &format!("  {s}\n");
        }
    }
    if !two_clicks.is_empty() {
        report += "\ntook a second click to get the keys (the first picked its panel):\n";
        for u in &two_clicks {
            report += &format!("  {u}\n");
        }
    }
    report += "\nkeys a field may hand on (not leaks):\n";
    for (at, keys, why) in HANDS_ON {
        report += &format!("  {at} {keys:?}: {why}\n");
    }
    if !unreachable.is_empty() {
        report += "\nshown but a click didn't give it the keys (covered, or not on screen):\n";
        for u in &unreachable {
            report += &format!("  {u}\n");
        }
    }
    println!("{report}");
    assert!(leaks.is_empty() && not_swept.is_empty() && not_scanned.is_empty(), "{report}");
}
