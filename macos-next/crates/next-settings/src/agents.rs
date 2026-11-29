//! VEL-105 step 4 (dd-notify): Settings › Agents' changes, as the Swift app's Agents & Extensions page has them
//! (Support/Extensions.swift's ExtensionRow; Panes/PaneSettings.swift's AgentPanesSection):
//!
//! - **An extension:** Return on its row opens its menu, as the row's contextMenu: Sign In while it needs it, Add on
//!   Every Machine, Add Only on M, Remove from Every Machine, Remove Only from M (next-board's agents_writes.rs); a
//!   Remove asks first. ↑↓ pick, Return does it, Esc closes. A sign-in's link opens in the browser once core has it;
//!   a machine that hasn't made one, or failed to, says so under the extensions.
//! - **Holding back one agent:** while "Let agents arrange my panes" is on, a row "Not @handle" for each held back,
//!   which Return or ⌫ allows again; "Not this agent…" lists the workspace's other agents (↑↓, Return holds one back).
//!   Your settings' `app.panes.blocked`, written as the page's other settings are.
//!
//! The menu, the list and the question are modal, as Swift's: nothing under them acts.

use gpui::{AnyElement, Context, FontWeight, IntoElement, div, prelude::*, rems};
use next_actions::Stroke;
use next_board::agents_writes::{self as aw, Change, Choice, SignIn};
use next_board::{Extension, pb};
use next_theme::Palette;
use next_theme::tokens::{TypeStyle, Typed};
use next_ui::accesskit::{Action as A11yAction, Node, NodeId, Role};
use next_ui::track;

use crate::pages::Page;
use crate::rows::{ButtonRole, Data, Kind, Row, Tone};
use crate::{SettingsView, bounds, tint};

/// the menu or list over the page, its question, Cancel and yes; a choice's node A_AG_CHOICE0 + its place
pub const A_AG_SHEET: u64 = 150_480;
pub const A_AG_NO: u64 = 150_481;
pub const A_AG_YES: u64 = 150_482;
pub const A_AG_CHOICE0: u64 = 150_483;
/// at most this many choices get nodes (a workspace's agents: the rest scroll)
const CHOICES: usize = 16;

/// the rows' ids: the first extension (the section's stop) and each other, a held-back agent (by handle), Not this agent…
pub const FIRST_EXTENSION: &str = "agents.extensions";
pub const EXTENSION: &str = "agents.extension.";
pub const BLOCKED: &str = "agents.blocked.";
pub const BLOCK: &str = "agents.block";
/// the MCP server form's sign-in row (mcp_form.rs)
pub const MCP_SIGN_IN: &str = "mcp.edit.sign-in";
/// what that row says until a sign-in has words of its own
pub const MCP_SIGN_IN_LINE: &str = "Return signs in: its page opens in your browser";

/// What the page has up, kept while the board is read again (Data's `agents`).
#[derive(Clone, Debug, Default)]
pub struct Here {
    pub menu: Option<Menu>,
    pub asking: Option<(String, String, Option<Vec<String>>)>,
    pub picker: Option<Picker>,
    /// under the extensions: a change the board wouldn't send, or a sign-in's words
    pub line: Option<String>,
    /// the sign-in link opened already, so it opens once
    pub opened: Option<String>,
}

/// An extension's menu: its id and name, its choices, the one picked.
#[derive(Clone, Debug, PartialEq)]
pub struct Menu {
    pub id: String,
    pub name: String,
    pub choices: Vec<Item>,
    pub at: usize,
}

/// A choice of the menu: signing in, or a change to its machines.
#[derive(Clone, Debug, PartialEq)]
pub enum Item {
    SignIn,
    Change(Choice),
}

impl Item {
    fn words(&self) -> String {
        match self {
            Item::SignIn => "Sign In".into(),
            Item::Change(c) => c.words.clone(),
        }
    }
}

/// Not this agent…'s list: the workspace's agents not held back, and the one picked.
#[derive(Clone, Debug, PartialEq)]
pub struct Picker {
    pub agents: Vec<String>,
    pub at: usize,
}

/// Online machines, by name, as the menu adds to them.
pub fn machines(data: &Data) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for n in data.nodes.iter().filter(|n| n.online) {
        let m = n.machine.as_option().map(|m| m.name.clone()).filter(|m| !m.is_empty()).unwrap_or_else(|| n.name.clone());
        if !m.is_empty() && !out.contains(&m) {
            out.push(m);
        }
    }
    out
}

/// It asks you to sign in (its sign-in state isn't signed in).
fn needs_sign_in(e: &Extension) -> bool {
    e.sign_in.as_option().is_some_and(|s| !s.signed_in)
}

/// Its menu (ExtensionRow's contextMenu, and Sign In while it needs it).
pub fn menu_of(e: &Extension, data: &Data) -> Vec<Item> {
    let mut out = vec![];
    if needs_sign_in(e) {
        out.push(Item::SignIn);
    }
    out.extend(aw::menu(e, &machines(data), data.owns_workspace).into_iter().map(Item::Change));
    out
}

/// The extension a row's id names: the section's first stop is the first of the list (`first`).
fn extension_of<'a>(data: &'a Data, id: &str, first: Option<&str>) -> Option<&'a Extension> {
    let want = if id == FIRST_EXTENSION { first? } else { id.strip_prefix(EXTENSION)? };
    data.extensions.iter().find(|e| e.id == want)
}

/// Panes' rows while agents may arrange them: "Not @handle" for each held back, then Not this agent… while there's
/// another agent to hold back; then Swift's footer.
pub fn panes_rows(data: &Data, out: &mut Vec<Row>) {
    if data.panes_agents {
        for h in &data.panes_blocked {
            out.push(Row::stop(
                format!("{BLOCKED}{h}"),
                Kind::Action { title: format!("Not @{h}"), detail: Some("Return or ⌫ allows it again".into()), shortcut: None, on: false },
            ));
        }
        if data.agent_handles.iter().any(|h| !data.panes_blocked.contains(h)) {
            out.push(Row::stop(BLOCK, Kind::Button { title: "Not this agent…".into(), role: ButtonRole::Plain, enabled: true }));
        }
    }
    out.push(Row::note(aw::PANES_FOOTER));
}

/// Under the extensions: a change that wasn't sent, or a sign-in's words.
pub fn extensions_line(data: &Data, out: &mut Vec<Row>) {
    if let Some(l) = &data.agents.line {
        out.push(Row { id: None, kind: Kind::Info { title: l.clone(), lines: vec![], badge: Some(("Not done".into(), Tone::Alert)), mono: false } });
    }
}

impl SettingsView {
    /// Shown a page from another: nothing of Agents' stays up.
    pub(crate) fn agents_show(&mut self) {
        self.data.agents = Here::default();
    }

    fn agents_refresh(&mut self, cx: &mut Context<Self>) {
        self.read_board();
        self.rebuild(false);
        self.reveal();
        cx.notify();
    }

    fn agents_done(&mut self, r: Result<(), String>, cx: &mut Context<Self>) {
        self.data.agents.line = r.err();
        self.agents_refresh(cx);
    }

    /// Every look at the board: a sign-in's link opens in the browser once; one that won't come says why.
    pub(crate) fn agents_follow(&mut self, cx: &mut Context<Self>) {
        let Some((_, got)) = self.board.borrow().sign_in() else { return };
        match got {
            Ok(SignIn::Link(url)) if self.data.agents.opened.as_deref() != Some(url.as_str()) => {
                cx.open_url(&url);
                self.data.agents.opened = Some(url);
                self.data.agents.line = None;
            }
            Ok(s @ (SignIn::Waiting | SignIn::Failed(_))) => self.data.agents.line = s.words(),
            Err(why) => self.data.agents.line = Some(format!("{}: {why}", aw::SIGN_IN_REFUSED)),
            _ => {}
        }
    }

    /// Return (or a click) on a row of the Agents page: false, not one of its own.
    pub(crate) fn agents_activate(&mut self, id: &str, cx: &mut Context<Self>) -> bool {
        if self.page != Page::Agents {
            return false;
        }
        if let Some(h) = id.strip_prefix(BLOCKED) {
            self.allow_agent(h, cx);
            return true;
        }
        // an MCP server's form: Sign In, its page in the browser once core has it (McpServerForm's signIn)
        if id == MCP_SIGN_IN {
            if let Some(name) = self.mcp.form.as_ref().map(|f| f.draft.name.clone()).filter(|n| !n.is_empty()) {
                self.data.agents.opened = None;
                let r = self.board.borrow_mut().start_sign_in(&name);
                self.agents_done(r, cx);
            }
            return true;
        }
        if id == BLOCK {
            let agents: Vec<String> = self.data.agent_handles.iter().filter(|h| !self.data.panes_blocked.contains(h)).cloned().collect();
            if !agents.is_empty() {
                self.data.agents.picker = Some(Picker { agents, at: 0 });
                cx.notify();
            }
            return true;
        }
        let first = self.first_extension();
        let Some(e) = extension_of(&self.data, id, first.as_deref()).cloned() else { return false };
        if next_board::mcp_writes::is_server(&e) {
            return false; // its form's (mcp_form.rs)
        }
        let choices = menu_of(&e, &self.data);
        if choices.is_empty() {
            return false;
        }
        self.data.agents.menu = Some(Menu { id: e.id.clone(), name: e.name.clone(), choices, at: 0 });
        cx.notify();
        true
    }

    /// The first extension the page lists (its section's stop), as rows.rs orders them.
    fn first_extension(&self) -> Option<String> {
        let rest: Vec<Extension> = self.data.extensions.iter().filter(|e| e.kind != pb::extension::Kind::KIND_PROFILE).cloned().collect();
        next_board::extensions::ordered(&rest).first().map(|e| e.id.clone())
    }

    /// A held-back agent allowed again: off the list.
    fn allow_agent(&mut self, handle: &str, cx: &mut Context<Self>) {
        let list: Vec<String> = self.data.panes_blocked.iter().filter(|h| h.as_str() != handle).cloned().collect();
        self.send_config(next_board::arranged::BLOCKED_KEY, serde_json::json!(list), cx);
    }

    /// One held back: on the list.
    fn block_agent(&mut self, handle: &str, cx: &mut Context<Self>) {
        let mut list = self.data.panes_blocked.clone();
        list.push(handle.to_string());
        self.send_config(next_board::arranged::BLOCKED_KEY, serde_json::json!(list), cx);
    }

    /// The menu's pick: Sign In, an add at once, a remove asked first.
    fn agents_pick(&mut self, cx: &mut Context<Self>) {
        let Some(menu) = self.data.agents.menu.take() else { return };
        let Some(item) = menu.choices.get(menu.at).cloned() else { return };
        match item {
            Item::SignIn => {
                self.data.agents.opened = None;
                let r = self.board.borrow_mut().start_sign_in(&menu.id);
                self.agents_done(r, cx);
            }
            Item::Change(Choice { change: change @ (Change::Add(_) | Change::Update(_)), .. }) => {
                let r = self.board.borrow_mut().change_extension(&menu.id, change);
                self.agents_done(r, cx);
            }
            Item::Change(Choice { change: Change::Remove(from), .. }) => {
                self.data.agents.asking = Some((menu.id, menu.name, from));
                cx.notify();
            }
        }
    }

    pub fn agents_cancel(&mut self, cx: &mut Context<Self>) {
        self.data.agents.menu = None;
        self.data.agents.asking = None;
        self.data.agents.picker = None;
        cx.notify();
    }

    /// The question's yes, or the list's pick.
    pub fn agents_confirm(&mut self, cx: &mut Context<Self>) {
        if let Some((id, _, from)) = self.data.agents.asking.take() {
            let r = self.board.borrow_mut().change_extension(&id, Change::Remove(from));
            self.agents_done(r, cx);
            return;
        }
        if let Some(p) = self.data.agents.picker.take() {
            if let Some(h) = p.agents.get(p.at).cloned() {
                self.block_agent(&h, cx);
            }
            cx.notify();
            return;
        }
        self.agents_pick(cx);
    }

    fn agents_move(&mut self, by: isize, cx: &mut Context<Self>) {
        let step = |at: usize, n: usize| -> usize { (at as isize + by).clamp(0, n.saturating_sub(1) as isize) as usize };
        if let Some(m) = self.data.agents.menu.as_mut() {
            m.at = step(m.at, m.choices.len());
        }
        if let Some(p) = self.data.agents.picker.as_mut() {
            p.at = step(p.at, p.agents.len());
        }
        cx.notify();
    }

    fn agents_up(&self) -> bool {
        self.data.agents.menu.is_some() || self.data.agents.asking.is_some() || self.data.agents.picker.is_some()
    }

    /// A press while the menu, the list or the question is up (modal: Some(true) whatever it is); ⌫ on a held-back
    /// agent allows it. None: the page's keys.
    pub(crate) fn agents_key(&mut self, s: &Stroke, cx: &mut Context<Self>) -> Option<bool> {
        let plain = s.mods == 0;
        if self.agents_up() {
            match s.key.as_str() {
                "enter" if plain => self.agents_confirm(cx),
                "escape" if plain => self.agents_cancel(cx),
                "up" | "k" if plain && self.data.agents.asking.is_none() => self.agents_move(-1, cx),
                "down" | "j" if plain && self.data.agents.asking.is_none() => self.agents_move(1, cx),
                _ => {}
            }
            return Some(true);
        }
        if self.page == Page::Agents && plain && s.key == "delete" {
            let h = self.stop_id().and_then(|id| id.strip_prefix(BLOCKED)).map(str::to_string)?;
            self.allow_agent(&h, cx);
            return Some(true);
        }
        None
    }

    pub(crate) fn agents_hints(&self) -> Option<Vec<(&'static str, &'static str)>> {
        if self.data.agents.asking.is_some() {
            return Some(vec![("Return", "remove"), ("Esc", "cancel")]);
        }
        if self.data.agents.menu.is_some() {
            return Some(vec![("↑↓", "pick"), ("Return", "do it"), ("Esc", "close")]);
        }
        if self.data.agents.picker.is_some() {
            return Some(vec![("↑↓", "pick"), ("Return", "hold it back"), ("Esc", "close")]);
        }
        if self.page == Page::Agents && self.stop_id().is_some_and(|id| id.starts_with(BLOCKED)) {
            return Some(vec![("↑↓", "rows"), ("Return", "allow"), ("⌫", "allow"), ("Esc", "back")]);
        }
        None
    }

    /// The menu, the list or the question over the page.
    pub(crate) fn agents_overlay(&self, p: &Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let pill = |id: &'static str, a: u64, words: String, default: bool, alert: bool| {
            div()
                .id(id)
                .relative()
                .px_3()
                .py_1()
                .rounded_md()
                .cursor_pointer()
                .typed(TypeStyle::Subheadline, p)
                .font_weight(if default { FontWeight::SEMIBOLD } else { FontWeight::NORMAL })
                .bg(if default && alert { p.alert } else if default { p.accent } else { p.edge })
                .text_color(if default && alert { p.alert_ink } else if default { p.ink } else { p.text })
                .child(track(&self.rects, a))
                .child(words)
        };
        let frame = div()
            .relative()
            .w(rems(26.))
            .p_4()
            .flex()
            .flex_col()
            .gap_2()
            .rounded_lg()
            .border_1()
            .border_color(p.edge)
            .bg(p.top)
            .shadow_lg()
            .child(track(&self.rects, A_AG_SHEET));
        let card = if let Some((_, name, from)) = &self.data.agents.asking {
            frame
                .child(div().font_weight(FontWeight::BOLD).child(aw::remove_ask(name, from)))
                .child(div().typed(TypeStyle::Subheadline, p).text_color(p.dim).child(aw::REMOVE_WHY))
                .child(
                    div()
                        .flex()
                        .justify_end()
                        .gap_2()
                        .pt_2()
                        .child(pill("agents-ask-no", A_AG_NO, "Cancel".into(), false, true).on_click(cx.listener(|v, _, _, cx| v.agents_cancel(cx))))
                        .child(pill("agents-ask-yes", A_AG_YES, aw::REMOVE_YES.into(), true, true).on_click(cx.listener(|v, _, _, cx| v.agents_confirm(cx)))),
                )
        } else {
            let (title, words, at): (String, Vec<String>, usize) = if let Some(m) = &self.data.agents.menu {
                (m.name.clone(), m.choices.iter().map(Item::words).collect(), m.at)
            } else if let Some(pk) = &self.data.agents.picker {
                ("Not this agent".into(), pk.agents.iter().map(|h| format!("@{h}")).collect(), pk.at)
            } else {
                return None;
            };
            let mut list = div().flex().flex_col().gap_1();
            for (i, w) in words.into_iter().enumerate() {
                let on = i == at;
                list = list.child(
                    div()
                        .id(gpui::SharedString::from(format!("agents-choice-{i}")))
                        .relative()
                        .px_2()
                        .py_1()
                        .rounded_md()
                        .cursor_pointer()
                        .typed(TypeStyle::Body, p)
                        .when(on, |d| d.bg(tint(p.accent, 0.22)))
                        .when(i < CHOICES, |d| d.child(track(&self.rects, A_AG_CHOICE0 + i as u64)))
                        .child(w)
                        .on_click(cx.listener(move |v, _, _, cx| {
                            if let Some(m) = v.data.agents.menu.as_mut() {
                                m.at = i;
                            }
                            if let Some(pk) = v.data.agents.picker.as_mut() {
                                pk.at = i;
                            }
                            v.agents_confirm(cx);
                        })),
                );
            }
            frame
                .child(div().font_weight(FontWeight::BOLD).child(title))
                .child(list)
                .child(div().flex().justify_end().pt_2().child(pill("agents-close", A_AG_NO, "Close".into(), false, false).on_click(cx.listener(|v, _, _, cx| v.agents_cancel(cx)))))
        };
        Some(
            div()
                .id("agents-overlay")
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .occlude()
                .flex()
                .items_center()
                .justify_center()
                .bg(tint(p.bottom, 0.5))
                .child(card)
                .into_any_element(),
        )
    }

    /// Their nodes over the page's: a dialog, its choices or its buttons; the picked choice (or the yes) has the focus.
    pub(crate) fn agents_fragment(
        &self,
        nodes: &mut Vec<(NodeId, Node)>,
        kids: &mut Vec<NodeId>,
        focus: &mut Option<NodeId>,
        rects: &std::collections::HashMap<u64, gpui::Bounds<gpui::Pixels>>,
    ) {
        if !self.agents_up() {
            return;
        }
        let mut push = |id: u64, mut n: Node| {
            bounds(&mut n, rects, id);
            nodes.push((NodeId(id), n));
        };
        let mut ids = vec![];
        let mut dialog = Node::new(Role::Dialog);
        if let Some((_, name, from)) = &self.data.agents.asking {
            for (id, words) in [(A_AG_NO, "Cancel"), (A_AG_YES, aw::REMOVE_YES)] {
                let mut b = Node::new(Role::Button);
                b.set_label(words);
                b.add_action(A11yAction::Click);
                push(id, b);
                ids.push(NodeId(id));
            }
            dialog.set_label(aw::remove_ask(name, from));
            dialog.set_description(aw::REMOVE_WHY);
            *focus = Some(NodeId(A_AG_YES));
        } else {
            let (title, words, at): (String, Vec<String>, usize) = if let Some(m) = &self.data.agents.menu {
                (m.name.clone(), m.choices.iter().map(Item::words).collect(), m.at)
            } else if let Some(pk) = &self.data.agents.picker {
                ("Not this agent".into(), pk.agents.iter().map(|h| format!("@{h}")).collect(), pk.at)
            } else {
                return;
            };
            for (i, w) in words.into_iter().enumerate().take(CHOICES) {
                let mut item = Node::new(Role::MenuItem);
                item.set_label(w);
                item.add_action(A11yAction::Click);
                push(A_AG_CHOICE0 + i as u64, item);
                ids.push(NodeId(A_AG_CHOICE0 + i as u64));
                if i == at {
                    *focus = Some(NodeId(A_AG_CHOICE0 + i as u64));
                }
            }
            let mut close = Node::new(Role::Button);
            close.set_label("Close");
            close.add_action(A11yAction::Click);
            push(A_AG_NO, close);
            ids.push(NodeId(A_AG_NO));
            dialog.set_label(title);
        }
        dialog.set_children(ids);
        push(A_AG_SHEET, dialog);
        kids.push(NodeId(A_AG_SHEET));
    }

    /// A click from the tree on the menu's, the list's or the question's nodes (modal). None: not theirs.
    pub(crate) fn agents_act(&mut self, id: u64, action: A11yAction, cx: &mut Context<Self>) -> Option<bool> {
        if !self.agents_up() {
            return None;
        }
        if action != A11yAction::Click {
            return Some(false);
        }
        match id {
            A_AG_NO => self.agents_cancel(cx),
            A_AG_YES => self.agents_confirm(cx),
            i if (A_AG_CHOICE0..A_AG_CHOICE0 + CHOICES as u64).contains(&i) => {
                let at = (i - A_AG_CHOICE0) as usize;
                if let Some(m) = self.data.agents.menu.as_mut() {
                    m.at = at;
                }
                if let Some(pk) = self.data.agents.picker.as_mut() {
                    pk.at = at;
                }
                self.agents_confirm(cx);
            }
            _ => return Some(false),
        }
        Some(true)
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use next_actions::Keys;
    use next_board::{Board, FixtureBoard};
    use next_theme::settings::Settings;

    use super::*;

    fn page(d: &Data) -> Vec<Row> {
        crate::rows::rows(Page::Agents, d, &Settings::default(), &Keys::builtin(), "/tmp/settings.toml")
    }

    /// Each extension is a stop now; holding back is Swift's rows; the footers aren't "not in Pointman Next yet".
    #[test]
    fn the_agents_page_has_its_stops_and_swifts_words() {
        let d = Data::of(&FixtureBoard::new());
        let rows = page(&d);
        let ids: Vec<String> = rows.iter().filter_map(|r| r.id.clone()).collect();
        assert!(ids.contains(&FIRST_EXTENSION.to_string()), "{ids:?}");
        assert!(ids.iter().filter(|i| i.starts_with(EXTENSION)).count() + 1 >= d.extensions.iter().filter(|e| e.kind != pb::extension::Kind::KIND_PROFILE && !next_board::mcp_writes::is_server(e)).count());
        let notes: Vec<String> = rows.iter().filter_map(|r| match &r.kind { Kind::Note(t) => Some(t.clone()), _ => None }).collect();
        assert!(notes.contains(&aw::PANES_FOOTER.to_string()), "{notes:?}");
        assert!(notes.iter().all(|n| !n.contains("not in Pointman Next yet")), "{notes:?}");
    }

    /// Not this agent… holds one back (`app.panes.blocked`); its row then allows it again with ⌫'s Allow; an
    /// extension's menu adds at once and asks before a remove.
    #[gpui::test]
    fn holding_back_an_agent_and_an_extensions_menu(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| next_theme::install(cx, "night"));
        next_board::arranged::fixture_blocked_set(vec![]);
        let fixture = Rc::new(RefCell::new(FixtureBoard::new()));
        let board: next_board::SharedBoard = fixture.clone();
        // its own folder: the view measures the settings file's folder (Storage), never the whole temp folder
        let file = crate::scratch_file("agents");
        crate::ensure(&file);
        let v = cx.update(|cx| crate::view_with(board, file, cx));
        let handle = v.update(cx, |v, cx| {
            v.show(Page::Agents, cx);
            assert!(v.agents_activate(BLOCK, cx), "Not this agent…");
            let p = v.data.agents.picker.clone().expect("the list");
            v.agents_confirm(cx);
            p.agents[0].clone()
        });
        assert_eq!(fixture.borrow().panes_blocked(), vec![handle.clone()], "held back");
        v.update(cx, |v, cx| {
            v.read_board();
            v.rebuild(false);
            assert!(v.agents_activate(&format!("{BLOCKED}{handle}"), cx), "Allow");
        });
        assert!(fixture.borrow().panes_blocked().is_empty(), "allowed again");
        // an extension with a menu: the first that has one
        let pick = {
            let b = fixture.borrow();
            let d = Data::of(&*b);
            d.extensions.iter().find(|e| !next_board::mcp_writes::is_server(e) && !menu_of(e, &d).is_empty()).map(|e| (e.id.clone(), menu_of(e, &d)))
        };
        if let Some((id, choices)) = pick {
            v.update(cx, |v, cx| {
                assert!(v.agents_activate(&format!("{EXTENSION}{id}"), cx) || v.agents_activate(FIRST_EXTENSION, cx));
                let m = v.data.agents.menu.clone().expect("its menu");
                let remove_at = m.choices.iter().position(|c| matches!(c, Item::Change(Choice { change: Change::Remove(_), .. })));
                if let Some(at) = remove_at {
                    v.data.agents.menu.as_mut().unwrap().at = at;
                    v.agents_confirm(cx);
                    assert!(v.data.agents.asking.is_some(), "a remove asks first");
                    v.agents_cancel(cx);
                }
            });
            assert!(fixture.borrow().agents.changes.is_empty(), "cancelled: nothing");
            let _ = choices;
        }
    }
}
