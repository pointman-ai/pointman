//! Keyboard hints (MB-1242, MB-1254): the bar at the window's foot with the keys that work now, most used first, in two halves:
//! where the keys are (a message, the reply box, the sidebar…) and what works anywhere. A click on one presses it.
//! `app.keyboard_hints` = false takes the bar away.
//!
//! A child module of root.rs, so it reaches the window's own fields.

use gpui::{AnyElement, App, Context, Focusable as _, FontWeight, Window, div, prelude::*, px};
use next_actions::Keys;
use next_actions::hints::{Hint, Hints};
use next_theme::tokens::{Fill, Parts, Radius, Space, TypeStyle, Typed, alpha, pt};
use next_theme::palette;
use next_ui::accesskit::{Node, NodeId, Role};
use next_ui::track;

use next_board::secrets;

use super::panels::{Panel, task_panels::Card};
use super::{Area, Place, Root};
use crate::{sidebar, terminals::Terminals};

/// the bar's node, among the keymap sheet's ids
pub const A_HINTS: u64 = 62_900;

/// Where the keys are in the window's own places, as the bar sees it. A screen's are its own (`Root::screen_hints`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Spot {
    Message(Picked),
    /// a reply box: a list of names or commands is up, it's changing a post, its Esc goes to vim's normal mode
    Reply { picking: bool, editing: bool, vim: bool },
    /// the sidebar: whether the row the keys are on is a heading, that folds
    Sidebar { heading: bool },
    List(Rows),
    /// r waits for its number
    React,
    /// a row's menu, moved through by the keys
    Menu,
    /// a menu, a sheet or a picker is over the window
    Over,
    /// an empty panel: What goes here?
    Picker { typed: bool },
    /// the search bar, or its results in the list's place
    Search { field: bool, typed: bool },
    /// a place with no keys of its own, so only what works anywhere
    Other,
    /// a screen pane's Mac has every key but the one that gives them back
    Remote,
}

/// The selected post: whether it's yours, waits on you for a permission, is in a side thread; has a decision to pick from
/// (and one's picked), items `l` goes through (and one's ringed), a secret to look at.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Picked {
    pub mine: bool,
    pub permission: bool,
    pub side: bool,
    pub decision: bool,
    pub option: bool,
    pub items: bool,
    pub ringed: bool,
    pub secret: bool,
}

/// What a list's selected row is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rows {
    /// a channel's or a project's list, in the middle column
    Column,
    Inbox { picked: bool },
    NeedsYou { picked: bool },
    /// Needs you's approval: open, or answered elsewhere
    Approval { open: bool },
}

/// The ones that work anywhere: `all` is the place's key for the list of every key; `several`: there's another panel.
pub fn anywhere(all: &str, several: bool, keys: &Keys) -> Vec<Hint> {
    Hints::new("", keys)
        .act(&["go.jump"], "Jump to")
        .when(several, |h| h.act(&["panels.focus_next", "panels.focus_previous"], "Panel"))
        .act(&["view.sidebar"], "Sidebar")
        .act(&[all], "All keys")
        .here
}

/// The spot's hints, and the key that lists every key there (none: nothing works anywhere while it has the keys).
pub fn hints<'k>(spot: &Spot, keys: &'k Keys) -> (Hints<'k>, Option<&'static str>) {
    let place = |name: &str| Hints::new(name, keys);
    let here = match *spot {
        Spot::Message(Picked { decision: true, option: true, .. }) => place("Decision").key_said(&["enter"], "Send").say("1–9", "Pick another").key(&["escape"], "Let go"),
        Spot::Message(Picked { ringed: true, .. }) => {
            place("In the message").key(&["enter"], "Open").act(&["post.item_next", "post.item_previous"], "Next item").key(&["escape"], "Back to the message")
        }
        Spot::Message(Picked { mine, permission, side, decision, items, secret, .. }) => place("Message")
            .when(permission, |h| h.key_said(&["a"], "Approve").key_said(&["n"], "Not now"))
            .when(decision, |h| h.say("1–9", "Pick"))
            .act(&["post.next", "post.previous"], "Move")
            .when(!side, |h| h.act(&["post.open_side"], "Open thread"))
            .act(&[if side { "post.to_reply" } else { "post.reply" }], "Reply")
            .when(secret, |h| h.key(&["v"], "Show secret").key(&["c"], "Copy secret"))
            .act(&["post.react"], "React")
            .act(&["post.copy_text"], "Copy text")
            .act(&["post.quote"], "Quote")
            .act(&["post.follow"], "Follow")
            .when(side, |h| h.key(&["escape"], "Back"))
            .when(!side, |h| h.act(&["post.to_reply"], "Type"))
            .when(items, |h| h.act(&["post.item_next"], "Into it"))
            .when(mine, |h| h.act(&["post.edit"], "Edit")),
        Spot::Reply { picking: true, .. } => place("Reply box").picker("Choose"),
        Spot::Reply { editing, vim, .. } => place("Reply box")
            .key(&["enter"], if editing { "Save" } else { "Send" })
            .key(&["shift+enter"], "New line")
            .key(&["escape"], if vim { "Normal mode" } else if editing { "Cancel" } else { "Messages" })
            .when(!editing, |h| h.key(&["/"], "Commands"))
            .typed("@", "Mention")
            .act(&["thread.attach"], "Attach"),
        Spot::Sidebar { heading } => place("Sidebar")
            .act(&["sidebar.next", "sidebar.previous"], "Move")
            .when(heading, |h| h.act(&["sidebar.fold"], "Fold or unfold"))
            .when(!heading, |h| h.act(&["sidebar.open"], "Open"))
            .act(&["sidebar.search"], "Search")
            .act(&["sidebar.mention"], "Next mention")
            .act(&["sidebar.rename"], "Rename")
            .when(!heading, |h| h.act(&["sidebar.move_to"], "Move to group"))
            .act(&["sidebar.new_group"], "New group"),
        Spot::List(Rows::Approval { open }) => place("Approval")
            .when(open, |h| h.act_said(&["list.reply"], "Approve").act_said(&["list.deny"], "Deny"))
            .when(!open, |h| h.act_said(&["list.done"], "Dismiss"))
            .act(&["list.next", "list.previous"], "Move"),
        Spot::List(Rows::Inbox { picked }) => place("Inbox")
            .act(&["list.next", "list.previous"], "Move")
            .when(picked, |h| h.act(&["list.reply"], "Open").act_said(&["list.done"], "Done").act(&["list.mark_read"], "Mark read"))
            .act_said(&["list.done_all"], "All done")
            .act(&["list.pinned"], "Pinned"),
        Spot::List(Rows::NeedsYou { picked }) => place("Needs you")
            .act(&["list.next", "list.previous"], "Move")
            .when(picked, |h| h.act(&["list.reply"], "Open").act_said(&["needs.complete"], "Mark complete").act_said(&["needs.dismiss"], "Dismiss")),
        Spot::List(Rows::Column) => place("List")
            .act(&["list.next", "list.previous"], "Move")
            .act(&["list.reply"], "Reply")
            .act_said(&["list.done"], "Done")
            .act(&["list.select_post"], "Messages")
            .act(&["list.search"], "Search")
            .act(&["list.pinned"], "Pinned"),
        Spot::React => {
            let h = super::post_menu::REACTIONS.iter().enumerate().fold(place("React"), |h, (i, e)| h.key(&[&(i + 1).to_string()], e));
            h.key(&["escape"], "Cancel")
        }
        Spot::Menu => place("Menu").picker("Choose"),
        Spot::Over => place("").key(&["escape"], "Close"),
        Spot::Picker { typed } => place("What goes here?")
            .key(&["down", "up"], "Move")
            .key(&["enter"], "Open")
            .when(!typed, |h| h.say("1–9", "Open by number").say("a–z", "Find"))
            .key(&["escape"], if typed { "Clear" } else { "Close the panel" }),
        Spot::Search { field: true, typed } => place("Search").key(&["down"], "Results").key(&["enter"], "Open").key(&["escape"], if typed { "Clear" } else { "Close" }),
        Spot::Search { field: false, .. } => place("Results").key(&["down", "up"], "Move").key(&["enter"], "Open").key(&["escape"], "Back to the search"),
        Spot::Other => place(""),
        Spot::Remote => place("Screen").act(&["screen.control"], "Stop controlling"),
    };
    let all = match spot {
        Spot::React | Spot::Over | Spot::Menu | Spot::Remote => None,
        Spot::Message(_) => Some("post.shortcuts"),
        Spot::List(_) => Some("list.shortcuts"),
        _ => Some("view.shortcuts"),
    };
    (here, all)
}

impl Root {
    /// Where the keys are now, in the order `on_key` looks.
    fn hints_spot(&self, window: &Window, cx: &App) -> Spot {
        if self.controlling_panes(window, cx).is_some() {
            return Spot::Remote;
        }
        let over = self.updater.prompting
            || self.thread_menu
            || self.post_menu.is_some()
            || self.post_keys.link.is_some()
            || self.call_start.is_some()
            || self.panels.layout_menu.is_some()
            || self.keymap
            || self.sheet.as_ref().is_some_and(|s| !s.aside)
            || self.sheet_over_screen(cx)
            || self.refs.is_some();
        if over {
            return Spot::Over;
        }
        if self.lists.menu.is_some() {
            return Spot::Menu;
        }
        if self.post_keys.reacting.is_some() {
            return Spot::React;
        }
        let side = if self.area == Area::Thread { self.keyed_side().map(|(_, s)| s) } else { None };
        for r in [Some(&self.reply), side.map(|s| &s.reply)].into_iter().flatten() {
            if r.focus_handle(cx).is_focused(window) {
                let r = r.read(cx);
                return Spot::Reply {
                    picking: !r.suggestions().is_empty(),
                    editing: r.editing().is_some(),
                    vim: r.vim_mode() == Some(next_reply::vim::Mode::Insert),
                };
            }
        }
        if self.search.field.focus_handle(cx).is_focused(window) {
            return Spot::Search { field: true, typed: self.searching() };
        }
        // the window's own handle has the keys, or a side thread's posts do; else a field, a terminal or a panel's screen
        // (asked by handle: the first frame has no focus path to read yet)
        let ours = self.focus.is_focused(window) || window.focused(cx).is_none();
        if !ours && !side.is_some_and(|s| s.posts.focus_handle(cx).is_focused(window)) {
            return Spot::Other;
        }
        match self.area {
            Area::Sidebar => Spot::Sidebar { heading: matches!(self.rows.get(self.cursor), Some(sidebar::Row::Heading { .. })) },
            Area::List if self.search_shown() => Spot::Search { field: false, typed: true },
            _ if self.shows_view() => Spot::Other,
            Area::List => Spot::List(Rows::Column),
            Area::Thread => {
                if self.panels.picking() {
                    let typed = self.panels.pickers.get(&self.panels.tiles.focused).is_some_and(|p| !p.query.is_empty());
                    return Spot::Picker { typed };
                }
                if let Some(rows) = self.list_panel_rows() {
                    return Spot::List(rows);
                }
                if side.is_none() && !self.keys_in_posts(window) {
                    return Spot::Other;
                }
                let post = self.keyed_post(cx).map(|(_, p)| p);
                let view = self.keyed_view();
                let view = view.as_ref().map(|v| v.read(cx));
                Spot::Message(Picked {
                    mine: post.as_ref().is_some_and(|p| self.board.borrow().is_mine(p)),
                    permission: post.as_ref().is_some_and(|p| next_board::posts::open_permission(p).is_some()),
                    side: side.is_some(),
                    decision: view.is_some_and(|v| v.decides()),
                    option: view.is_some_and(|v| v.picked().is_some()),
                    items: view.is_some_and(|v| !v.ring_items().is_empty()),
                    ringed: view.is_some_and(|v| v.ringed().is_some()),
                    secret: post.as_ref().is_some_and(|p| !secrets::names(&next_board::post_text(p)).is_empty()),
                })
            }
        }
    }

    /// The screen that has the keys, in its own words: the window's place, or the focused panel's. Every kind of panel
    /// answers here, with no `_`, so a new one doesn't build until it says its keys.
    fn screen_hints(&self, window: &Window, cx: &App) -> Option<Hints<'_>> {
        let keys = &self.keys;
        if let Some(h) = Terminals::key_hints(keys, window, cx) {
            return Some(h);
        }
        let has = |h: gpui::FocusHandle| h.contains_focused(window, cx);
        if self.shows_view() {
            return match self.place {
                Place::Traces => self.traces.as_ref().filter(|v| has(v.focus_handle(cx))).map(|v| v.read(cx).key_hints(keys, window, cx)),
                Place::Telemetry => self.telemetry.as_ref().filter(|v| has(v.focus_handle(cx))).map(|_| Hints::new("Telemetry", keys)),
                Place::Projects => self.projects.as_ref().filter(|v| has(v.focus_handle(cx))).map(|v| v.read(cx).key_hints(keys)),
                Place::Files => self.files.as_ref().filter(|v| has(v.focus_handle(cx))).map(|v| v.read(cx).key_hints(keys, window, cx)),
                _ => None,
            };
        }
        let panel = self.panels.focused_panel()?;
        if !self.panels.focused_view(cx).is_some_and(has) {
            return None;
        }
        match panel {
            Panel::Project(v) | Panel::Card(Card::Item(v, _)) => Some(v.read(cx).key_hints(keys)),
            Panel::Workflows(v) => Some(v.read(cx).key_hints(keys)),
            Panel::Today(v) | Panel::Todos(v) => Some(v.read(cx).key_hints(keys, window, cx)),
            Panel::Traces(v) => Some(v.read(cx).key_hints(keys, window, cx)),
            Panel::Trace(v, _) => Some(v.read(cx).key_hints(keys, window, cx)),
            Panel::Extensions(v) => Some(v.read(cx).key_hints(keys, window, cx)),
            Panel::Pane(v, _) => Some(v.read(cx).key_hints(keys, window, cx)),
            Panel::Settings(v) => Some(v.read(cx).key_hints(keys, cx)),
            Panel::Terminal(v, _) => Some(Terminals::panel_hints(v, keys, cx)),
            Panel::Pinned(v) => Some(v.read(cx).key_hints(keys)),
            Panel::Machines(v) => Some(v.read(cx).key_hints(keys)),
            Panel::Telemetry(_) => Some(Hints::new("Telemetry", keys)),
            Panel::Page(_) => Some(Hints::new("Page", keys).act(&["view.refresh"], "Reload")),
            Panel::Card(Card::File(v, _)) => Some(v.read(cx).key_hints(keys, window, cx)),
            Panel::Card(Card::Profile(_)) => Some(Hints::new("Profile", keys)),
            Panel::Card(Card::Form(v)) => Some(Hints::new("Form", keys).worded(&v.read(cx).hints(window, cx))),
            // theirs are the window's own spots (hints_spot), or a kept panel has none
            Panel::Thread(_) | Panel::Side(_) | Panel::Inbox | Panel::NeedsYou | Panel::Kept(_) => None,
        }
    }

    /// What the bar says now: the place's name and its hints, and those that work anywhere.
    pub(super) fn hints_now(&self, window: &Window, cx: &App) -> (String, Vec<Hint>, Vec<Hint>) {
        let spot = self.hints_spot(window, cx);
        let several = self.panels.count() > 1 && !self.shows_view();
        let (mut h, all) = match self.screen_hints(window, cx).filter(|_| spot == Spot::Other) {
            Some(h) => (h, Some("view.shortcuts")),
            None => hints(&spot, &self.keys),
        };
        // a workflow's instructions over the panel: its keys first (`instructions_key`)
        if all.is_some() && self.area == Area::Thread && !self.shows_view() && self.shown_instructions(self.panels.tiles.focused, cx).is_some() {
            let mine = Hints::new("", &self.keys).act_said(&["instructions.done"], "Instructions done").here;
            h.here.splice(0..0, mine);
        }
        (h.place, h.here, all.map(|a| anywhere(a, several, &self.keys)).unwrap_or_default())
    }

    /// The bar, unless your settings hide it or there's no workspace yet. What doesn't fit goes from the end of its half.
    pub(super) fn hints_element(&self, window: &Window, cx: &Context<Self>) -> Option<AnyElement> {
        if !self.look.hints || self.welcome {
            return None;
        }
        let p = palette(cx).clone();
        let (place, here, anywhere) = self.hints_now(window, cx);
        let key = |half: &'static str, i: usize, h: Hint| {
            let press = h.press;
            div()
                .id((half, i))
                .debug_selector(|| format!("hint-{}", h.what))
                .flex()
                .flex_none()
                .items_center()
                .gap(pt(6.))
                .h(pt(24.))
                .px(pt(6.))
                .rounded(pt(Radius::CHIP))
                .when(!press.is_empty(), |d| d.cursor_pointer().hover(|d| d.bg(alpha(p.text, Fill::HOVER_TARGET)).text_color(p.text)))
                // the keys stay where they are, so the key pressed is the one this says
                .on_mouse_down(gpui::MouseButton::Left, |_, window, _| window.prevent_default())
                .on_click(move |_, window, cx| {
                    let press = press.clone();
                    // after this click: the key goes through the window as if it were typed
                    window.defer(cx, move |window, cx| {
                        for k in press.iter().filter_map(|k| gpui::Keystroke::parse(k).ok()) {
                            window.dispatch_keystroke(k, cx);
                        }
                    });
                })
                .children(h.caps.into_iter().map(|c| {
                    div()
                        .min_w(pt(18.))
                        .px(pt(5.))
                        .rounded(pt(5.))
                        .bg(alpha(p.text, Fill::HINT_CAP.of(&p)))
                        // the system's font: Geist's ↩ and ⇧ don't look like the Mac's keys
                        .font_family(".SystemUIFont")
                        .text_color(p.text)
                        .text_center()
                        .child(c)
                }))
                .child(h.what)
        };
        let name = |s: String| div().flex_none().pr(pt(Space::XS)).font_weight(FontWeight::SEMIBOLD).text_color(p.text).child(s);
        // a row that wraps, one row tall: a hint with no room is on the next row, out of sight
        let half = |first: String, id: &'static str, l: Vec<Hint>| {
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_x(pt(Space::XS))
                .h(pt(24.))
                .overflow_hidden()
                .when(!first.is_empty(), |d| d.child(name(first).h(pt(24.)).flex().items_center()))
                .children(l.into_iter().enumerate().map(|(i, h)| key(id, i, h)))
        };
        let right = if anywhere.is_empty() { String::new() } else { "Anywhere".into() };
        Some(
            div()
                .relative()
                .flex_none()
                .w_full()
                .h(pt(Parts::PANEL_STRIP))
                .px(pt(Space::M))
                .flex()
                .items_center()
                .gap(pt(Space::L))
                .overflow_hidden()
                .whitespace_nowrap()
                .border_t(px(1.))
                .border_color(p.edge)
                .typed(TypeStyle::Caption, &p)
                .text_color(p.dim)
                .child(track(&self.rects, A_HINTS))
                .child(half(place, "hint-here", here).flex_1().min_w_0())
                .child(half(right, "hint-anywhere", anywhere).flex_none())
                .into_any_element(),
        )
    }

    /// The bar in the tree: a label that says how to hear every key. Each key works without it, so its hints aren't
    /// buttons there.
    pub(super) fn hints_node(&self, nodes: &mut Vec<(NodeId, Node)>) -> Option<NodeId> {
        let b = *self.rects.borrow().get(&A_HINTS)?;
        let mut n = Node::new(Role::Label);
        n.set_label("Keyboard hints");
        if let Some(k) = self.keys.keys("view.shortcuts").first() {
            n.set_description(format!("{} lists every key", k.symbol()));
        }
        n.set_author_id("keyboard-hints");
        n.set_bounds(next_ui::arect(b));
        nodes.push((NodeId(A_HINTS), n));
        Some(NodeId(A_HINTS))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn said(l: &[Hint]) -> Vec<String> {
        l.iter().map(|h| format!("{} {}", h.caps.join(" "), h.what)).collect()
    }

    /// What acts at once and can't be taken back with the same key: said in the bar, never pressed by a click.
    const AT_ONCE: [&str; 20] = [
        "Delete", "All done", "Done", "Deny", "Approve", "Not now", "Dismiss", "Mark complete", "Close as done", "End for everyone", "Install", "Update",
        "Remove", "Force invite", "Instructions done", "Yes", "Go ahead", "Post", "Move the card", "Next column",
    ];

    fn none_at_once(l: &[Hint], place: &str) {
        // Todos' Done is a tick, that Space takes off again; a box's or a sheet's Done only closes it
        let plain = |h: &Hint| h.what == "Done" && place != "Inbox" && place != "List";
        for h in l.iter().filter(|h| AT_ONCE.contains(&h.what.as_str()) && !plain(h)) {
            assert!(h.press.is_empty(), "{place}: a click would do {} at once", h.what);
        }
    }

    const POST: Spot = Spot::Message(Picked { mine: false, permission: false, side: false, decision: false, option: false, items: false, ringed: false, secret: false });

    fn here(spot: Spot, k: &Keys) -> Vec<String> {
        said(&hints(&spot, k).0.here)
    }

    #[test]
    fn a_messages_keys_most_used_first_and_the_ones_that_work_anywhere() {
        let k = Keys::builtin();
        let (h, all) = hints(&POST, &k);
        assert_eq!(h.place, "Message");
        assert_eq!(said(&h.here), ["J K Move", "↩ Open thread", "O Reply", "R React", "Y Copy text", "⇧↩ Quote", "F Follow", "I Type"]);
        assert_eq!(said(&anywhere(all.unwrap(), false, &k)), ["⌘K Jump to", "⌘B Sidebar", "? All keys"]);
        assert_eq!(said(&anywhere("view.shortcuts", true, &k))[1], "⌘] ⌘[ Panel", "with another panel to go to");
        let mine = here(Spot::Message(Picked { mine: true, ..Default::default() }), &k);
        assert_eq!((&mine[..8], &mine[8..]), (&said(&h.here)[..], &["E Edit".to_string()][..]), "yours: Edit at the end, the rest where they were");
    }

    #[test]
    fn they_change_with_where_the_keys_are_and_what_is_picked() {
        let k = Keys::builtin();
        let first = |s: Spot| here(s, &k).into_iter().next();
        let msg = |p: Picked| here(Spot::Message(p), &k);
        assert_eq!(msg(Picked { permission: true, ..Default::default() })[0], "A Approve");
        assert_eq!(msg(Picked { decision: true, ..Default::default() })[0], "1–9 Pick");
        assert_eq!(msg(Picked { decision: true, option: true, ringed: true, ..Default::default() }), ["↩ Send", "1–9 Pick another", "esc Let go"]);
        assert_eq!(msg(Picked { ringed: true, ..Default::default() })[0], "↩ Open");
        assert!(msg(Picked { secret: true, ..Default::default() }).contains(&"V Show secret".to_string()));
        let all = Picked { mine: true, permission: true, decision: true, items: true, secret: true, ..Default::default() };
        let lists = [Rows::Column, Rows::Inbox { picked: true }, Rows::NeedsYou { picked: true }, Rows::Approval { open: true }, Rows::Approval { open: false }];
        for s in [Spot::Message(all)].into_iter().chain(lists.map(Spot::List)) {
            let h = hints(&s, &k).0;
            none_at_once(&h.here, &h.place);
        }
        let send = hints(&Spot::Message(Picked { decision: true, option: true, ..Default::default() }), &k).0;
        assert!(send.here[0].press.is_empty(), "a click never sends a decision");
        assert_eq!(first(Spot::Reply { picking: false, editing: false, vim: false }).as_deref(), Some("↩ Send"));
        assert_eq!(first(Spot::Reply { picking: false, editing: true, vim: false }).as_deref(), Some("↩ Save"));
        assert_eq!(first(Spot::React).as_deref(), Some("1 👍"));
        assert_eq!(first(Spot::Other), None, "a place's keys aren't guessed at");
        assert_eq!(first(Spot::List(Rows::Approval { open: true })).as_deref(), Some("↩ Approve"));
        assert!(here(Spot::Sidebar { heading: true }, &k).contains(&"F Fold or unfold".to_string()));
        assert!(here(Spot::Reply { picking: false, editing: false, vim: true }, &k).contains(&"esc Normal mode".to_string()));
        let side = msg(Picked { side: true, ..Default::default() });
        assert!(side.contains(&"esc Back".to_string()) && !side.iter().any(|s| s.contains("Open thread")), "{side:?}");
    }

    #[test]
    fn your_own_keys_and_none_for_one_you_took_away() {
        let mut k = Keys::builtin();
        k.adopt(&[("post.react".to_string(), vec!["x".to_string()]), ("post.follow".to_string(), vec![])].into());
        let (h, _) = hints(&POST, &k);
        let react = h.here.iter().find(|h| h.what == "React").unwrap();
        assert_eq!((react.caps.clone(), react.press.clone()), (vec!["X".to_string()], vec!["x".to_string()]));
        assert!(!h.here.iter().any(|h| h.what == "Follow"));
    }

    /// MB-1254: every kind the picker opens says its keys once it has them, and what's selected changes them.
    #[gpui::test]
    fn every_pane_says_its_own_keys(cx: &mut gpui::TestAppContext) {
        use crate::root::panels::{Kind, ROWS};
        use crate::root::post_writes::tests::{draw, window};
        let (root, cx, _, _, _) = window(cx);
        let now = |cx: &mut gpui::VisualTestContext| cx.update(|window, cx| root.read(cx).hints_now(window, cx));
        let mut seen = vec![];
        for (kind, title, _) in ROWS {
            cx.update(|window, cx| root.update(cx, |r, cx| r.run("panels.new", window, cx)));
            draw(cx);
            assert_eq!(now(cx).0, "What goes here?");
            cx.update(|window, cx| root.update(cx, |r, cx| r.pick(kind, window, cx)));
            draw(cx);
            let (place, here, any) = now(cx);
            seen.push(format!("{title}: {place}: {}", said(&here).join(", ")));
            // telemetry has no keys of its own; File and Artifact only say where they come from
            let quiet = matches!(kind, Kind::Usage | Kind::File | Kind::Artifact | Kind::Thread | Kind::Rota);
            assert!(quiet || (!place.is_empty() && !here.is_empty()), "{title} has no hints:\n{}", seen.join("\n"));
            none_at_once(&here, &place);
            assert!(any.iter().any(|h| h.what == "All keys"), "{title}");
            cx.update(|window, cx| root.update(cx, |r, cx| r.run("panels.close", window, cx)));
            draw(cx);
        }
        println!("{}", seen.join("\n"));
    }

    /// In Todos the keys follow the row: on a todo, its own; on the add field, typing; in it, what ↩ and esc do.
    #[gpui::test]
    fn the_todos_panes_hints_follow_the_row(cx: &mut gpui::TestAppContext) {
        use crate::root::post_writes::tests::{draw, window};
        let (root, cx, _, _, _) = window(cx);
        cx.update(|window, cx| root.update(cx, |r, cx| r.run("go.todos", window, cx)));
        draw(cx);
        let here = |cx: &mut gpui::VisualTestContext| said(&cx.update(|window, cx| root.read(cx).hints_now(window, cx)).1);
        let on_row = here(cx);
        assert_eq!(on_row[..3], ["↓ ↑ Move", "Space Done", "↩ Edit"], "{on_row:?}");
        cx.update(|window, cx| root.update(cx, |r, cx| r.run("today.add_todo", window, cx)));
        draw(cx);
        assert_eq!(here(cx), ["↩ Add", "esc Stop typing"]);
    }

    /// A click on a hint does what its key does, and the keys stay where they were; the settings key takes the bar away.
    #[gpui::test]
    fn a_click_presses_its_key_and_the_setting_takes_the_bar_away(cx: &mut gpui::TestAppContext) {
        use crate::root::post_writes::tests::{draw, window};
        let (root, cx, fixture, _, _) = window(cx);
        let id = cx.update(|w, _| w.window_handle().window_id());
        let _monitor = cx.update(|_, cx| crate::monitor_keys(root.clone(), id, cx));
        cx.update(|window, cx| root.update(cx, |r, _| window.focus(&r.focus)));
        draw(cx);
        let click = |cx: &mut gpui::VisualTestContext, sel: &'static str| {
            let at = cx.debug_bounds(sel).unwrap_or_else(|| panic!("{sel}: drawn")).center();
            cx.simulate_click(at, gpui::Modifiers::none());
            draw(cx);
        };
        click(cx, "hint-React");
        assert!(root.read_with(cx, |r, _| r.post_keys.reacting.is_some()), "R: waits for its number");
        click(cx, "hint-Cancel");
        assert!(root.read_with(cx, |r, _| r.post_keys.reacting.is_none()), "esc: let go");
        assert!(cx.update(|window, cx| root.read(cx).focus.is_focused(window)), "the keys are still the posts'");
        let set = |on: bool| next_board::Board::set_config(&mut *fixture.borrow_mut(), vec![(next_board::HINTS_KEY.into(), on.into())]).unwrap();
        for on in [false, true] {
            set(on);
            root.update(cx, |r, cx| r.sync_board(cx));
            draw(cx);
            assert_eq!(root.read_with(cx, |r, _| r.rects.borrow().contains_key(&A_HINTS)), on, "app.keyboard_hints = {on}");
        }
    }
}
