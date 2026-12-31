//! Keyboard hints (MB-1242): the bar at the window's foot with the keys that work now, most used first, in two halves:
//! where the keys are (a message, the reply box, the sidebar…) and what works anywhere. A click on one presses it.
//! `app.keyboard_hints` = false takes the bar away.
//!
//! A child module of root.rs, so it reaches the window's own fields.

use gpui::{AnyElement, App, Context, Focusable as _, FontWeight, Window, div, prelude::*, px};
use next_actions::Keys;
use next_theme::tokens::{Fill, Parts, Radius, Space, TypeStyle, Typed, alpha, pt};
use next_theme::palette;
use next_ui::accesskit::{Node, NodeId, Role};
use next_ui::track;

use super::{Area, Root, panels::Panel};

/// the bar's node, among the keymap sheet's ids
pub const A_HINTS: u64 = 62_900;

/// Where the keys are, as the bar sees it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Spot {
    /// the posts: whether the selected one is yours, waits on you for a permission, and is in a side thread
    Message { mine: bool, permission: bool, side: bool },
    /// a reply box: a list of names or commands is up, it's changing a post, its Esc goes to vim's normal mode
    Reply { picking: bool, editing: bool, vim: bool },
    Sidebar,
    List,
    /// r waits for its number
    React,
    /// a menu, a sheet or a picker is over the window
    Over,
    /// another screen, a terminal or a field: its own keys, so only what works anywhere
    Other,
    /// a screen pane's Mac has every key but the one that gives them back
    Remote,
}

/// One hint: its keycaps, what they do, and the keys a click on it presses (as gpui spells them).
#[derive(Clone, Debug, PartialEq)]
pub struct Hint {
    pub caps: Vec<String>,
    pub what: String,
    pub press: Vec<String>,
}

/// A key as its cap says it: `?` rather than ⇧/, and esc in letters.
fn cap(symbol: &str) -> String {
    if symbol == "⇧/" { "?".into() } else { symbol.replace('⎋', "esc") }
}

/// A key that isn't keys.toml's: the reply box's, a card's.
fn fixed(cap: &str, press: &str, what: &str) -> Hint {
    Hint { caps: vec![cap.into()], what: what.into(), press: vec![press.into()] }
}

/// The spot's name, its hints, and the ones that work anywhere; keys.toml's by the keys they have now (none: left out).
pub fn hints(spot: Spot, keys: &Keys) -> (&'static str, Vec<Hint>, Vec<Hint>) {
    let act = |ids: &[&str], what: &str| -> Option<Hint> {
        let first: Vec<_> = ids.iter().filter_map(|id| keys.keys(id).into_iter().next()).collect();
        let press = first.first()?.steps.iter().map(|s| s.gpui()).collect();
        Some(Hint { caps: first.iter().map(|t| cap(&t.symbol())).collect(), what: what.into(), press })
    };
    let anywhere = |all: &str| [act(&["go.jump"], "Jump to"), act(&["view.sidebar"], "Sidebar"), act(&[all], "All keys")].into_iter().flatten().collect();
    let some = |l: Vec<Option<Hint>>| l.into_iter().flatten().collect::<Vec<_>>();
    match spot {
        Spot::Message { mine, permission, side } => (
            "Message",
            some(vec![
                permission.then(|| fixed("A", "a", "Approve")),
                permission.then(|| fixed("N", "n", "Not now")),
                act(&["post.next", "post.previous"], "Move"),
                if side { None } else { act(&["post.open_side"], "Open thread") },
                if side { act(&["post.to_reply"], "Reply") } else { act(&["post.reply"], "Reply") },
                act(&["post.react"], "React"),
                act(&["post.copy_text"], "Copy text"),
                act(&["post.quote"], "Quote"),
                act(&["post.follow"], "Follow"),
                if side { Some(fixed("esc", "escape", "Back")) } else { act(&["post.to_reply"], "Type") },
                if mine { act(&["post.edit"], "Edit") } else { None },
            ]),
            anywhere("post.shortcuts"),
        ),
        Spot::Reply { picking: true, .. } => (
            "Reply box",
            vec![Hint { caps: vec!["↑".into(), "↓".into()], what: "Move".into(), press: vec!["down".into()] }, fixed("↩", "enter", "Choose"), fixed("esc", "escape", "Close")],
            anywhere("view.shortcuts"),
        ),
        Spot::Reply { editing, vim, .. } => (
            "Reply box",
            some(vec![
                Some(fixed("↩", "enter", if editing { "Save" } else { "Send" })),
                Some(fixed("⇧↩", "shift-enter", "New line")),
                Some(fixed("esc", "escape", if vim { "Normal mode" } else if editing { "Cancel" } else { "Messages" })),
                (!editing).then(|| fixed("/", "/", "Commands")),
                Some(fixed("@", "@", "Mention")),
                act(&["thread.attach"], "Attach"),
            ]),
            anywhere("view.shortcuts"),
        ),
        Spot::Sidebar => (
            "Sidebar",
            some(vec![
                act(&["sidebar.next", "sidebar.previous"], "Move"),
                act(&["sidebar.open"], "Open"),
                act(&["sidebar.search"], "Search"),
                act(&["sidebar.mention"], "Next mention"),
                act(&["sidebar.fold"], "Fold"),
                act(&["sidebar.new_group"], "New group"),
            ]),
            anywhere("view.shortcuts"),
        ),
        Spot::List => (
            "List",
            some(vec![
                act(&["list.next", "list.previous"], "Move"),
                act(&["list.reply"], "Reply"),
                act(&["list.done"], "Done"),
                act(&["list.select_post"], "Messages"),
                act(&["list.search"], "Search"),
                act(&["list.pinned"], "Pinned"),
            ]),
            anywhere("list.shortcuts"),
        ),
        Spot::React => {
            let mut l: Vec<Hint> = super::post_menu::REACTIONS.iter().enumerate().map(|(i, e)| fixed(&(i + 1).to_string(), &(i + 1).to_string(), e)).collect();
            l.push(fixed("esc", "escape", "Cancel"));
            ("React", l, vec![])
        }
        Spot::Over => ("", vec![fixed("esc", "escape", "Close")], vec![]),
        Spot::Other => ("", vec![], anywhere("view.shortcuts")),
        Spot::Remote => ("Screen", some(vec![act(&["screen.control"], "Stop controlling")]), vec![]),
    }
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
            || self.lists.menu.is_some()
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
        // the window's own handle has the keys, or a side thread's posts do; else a field, a terminal or a panel's screen
        // (asked by handle: the first frame has no focus path to read yet)
        let ours = self.focus.is_focused(window) || window.focused(cx).is_none();
        if !ours && !side.is_some_and(|s| s.posts.focus_handle(cx).is_focused(window)) {
            return Spot::Other;
        }
        match self.area {
            Area::Sidebar => Spot::Sidebar,
            _ if self.shows_view() => Spot::Other,
            Area::List => Spot::List,
            Area::Thread => {
                if matches!(self.panels.focused_panel(), Some(Panel::Inbox | Panel::NeedsYou)) {
                    return Spot::List;
                }
                if side.is_none() && !self.keys_in_posts(window) {
                    return Spot::Other;
                }
                let post = self.keyed_post(cx).map(|(_, p)| p);
                Spot::Message {
                    mine: post.as_ref().is_some_and(|p| self.board.borrow().is_mine(p)),
                    permission: post.as_ref().is_some_and(|p| next_board::posts::open_permission(p).is_some()),
                    side: side.is_some(),
                }
            }
        }
    }

    /// The bar, unless your settings hide it or there's no workspace yet. What doesn't fit goes from the end of its half.
    pub(super) fn hints_element(&self, window: &Window, cx: &Context<Self>) -> Option<AnyElement> {
        if !self.look.hints || self.welcome {
            return None;
        }
        let p = palette(cx).clone();
        let (place, here, anywhere) = hints(self.hints_spot(window, cx), &self.keys);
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
                .cursor_pointer()
                .hover(|d| d.bg(alpha(p.text, Fill::HOVER_TARGET)).text_color(p.text))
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
        let name = |s: &'static str| div().flex_none().pr(pt(Space::XS)).font_weight(FontWeight::SEMIBOLD).text_color(p.text).child(s);
        // a row that wraps, one row tall: a hint with no room is on the next row, out of sight
        let half = |first: &'static str, id: &'static str, l: Vec<Hint>| {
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
        let right = if anywhere.is_empty() { "" } else { "Anywhere" };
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

    const POST: Spot = Spot::Message { mine: false, permission: false, side: false };

    #[test]
    fn a_messages_keys_most_used_first_and_the_ones_that_work_anywhere() {
        let (place, here, any) = hints(POST, &Keys::builtin());
        assert_eq!(place, "Message");
        assert_eq!(said(&here), ["J K Move", "↩ Open thread", "O Reply", "R React", "Y Copy text", "⇧↩ Quote", "F Follow", "I Type"]);
        assert_eq!(said(&any), ["⌘K Jump to", "⌘B Sidebar", "? All keys"]);
        let (_, mine, _) = hints(Spot::Message { mine: true, permission: false, side: false }, &Keys::builtin());
        assert_eq!((said(&mine[..8]), said(&mine[8..])), (said(&here), vec!["E Edit".to_string()]), "yours: Edit at the end, the rest where they were");
    }

    #[test]
    fn they_change_with_where_the_keys_are() {
        let k = Keys::builtin();
        let first = |s: Spot| said(&hints(s, &k).1).into_iter().next();
        assert_eq!(first(Spot::Message { mine: false, permission: true, side: false }).as_deref(), Some("A Approve"));
        assert_eq!(first(Spot::Reply { picking: false, editing: false, vim: false }).as_deref(), Some("↩ Send"));
        assert_eq!(first(Spot::Reply { picking: false, editing: true, vim: false }).as_deref(), Some("↩ Save"));
        assert_eq!(first(Spot::React).as_deref(), Some("1 👍"));
        assert_eq!(first(Spot::Other), None, "a screen's own keys aren't guessed at");
        assert!(said(&hints(Spot::Reply { picking: false, editing: false, vim: true }, &k).1).contains(&"esc Normal mode".to_string()));
        let side = said(&hints(Spot::Message { mine: false, permission: false, side: true }, &k).1);
        assert!(side.contains(&"esc Back".to_string()) && !side.iter().any(|s| s.contains("Open thread")), "{side:?}");
    }

    #[test]
    fn your_own_keys_and_none_for_one_you_took_away() {
        let mut k = Keys::builtin();
        k.adopt(&[("post.react".to_string(), vec!["x".to_string()]), ("post.follow".to_string(), vec![])].into());
        let (_, here, _) = hints(POST, &k);
        let react = here.iter().find(|h| h.what == "React").unwrap();
        assert_eq!((react.caps.clone(), react.press.clone()), (vec!["X".to_string()], vec!["x".to_string()]));
        assert!(!here.iter().any(|h| h.what == "Follow"));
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
