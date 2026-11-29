//! VEL-105 step 3 (dd-security): Settings › Privacy & Security's Machine keys and Vault, as the Swift app's
//! (Support/Machines.swift's MachinesSection; Support/Vault.swift's VaultSection and VaultItemSheet). Traces kept for is
//! rows.rs's, under them.
//!
//! - **Machine keys:** each key's row, and under one that isn't approved, Approve… and Turn Down (Swift's buttons).
//!   Return on the key or on Approve… asks "Approve studio?" with its fingerprint ("It shows DEAD-…: Approve", Cancel);
//!   ⌫ on the key, or Turn Down, turns it down at once, as Swift's button does. An approve this Mac won't trust says
//!   why under the section, and so does a refusal.
//! - **Vault:** Return (or a click) on an item opens its page in the page's place: what it holds, its version, who
//!   stored it first, the machines it's sealed for, its expiry and note; who can use it (Return or ⌫ on anyone but
//!   whoever stored it asks "Take NAME away from @h?"); its log; and Revoke NAME… (asks "Revoke NAME?", Revoke for
//!   Everyone), whose notice then says which files it's still in. Esc goes back to the list.
//!
//! The questions are modal, as Swift's dialogs: Return says yes, Esc cancels, nothing under them acts. Nothing changes
//! until core says yes (the board's writes: next_board::security); a refusal's words show where it was asked. Storing
//! is the reply box's `/secrets add`: Swift's page has no Store. Never a value.

use gpui::{AnyElement, Context, FontWeight, IntoElement, div, prelude::*, rems};
use next_actions::Stroke;
use next_board::security::{self as sec, Done, Said, Write};
use next_board::{Board, Machine, pb};
use next_theme::Palette;
use next_theme::tokens::{TypeStyle, Typed};
use next_ui::accesskit::{Action as A11yAction, Node, NodeId, Role};
use next_ui::track;

use crate::pages::Page;
use crate::rows::{ButtonRole, Data, Kind, Row, Tone};
use crate::{SettingsView, Side, bounds, tint};

/// the question, its Cancel and its yes
pub const A_SEC_ASK: u64 = 150_450;
pub const A_SEC_NO: u64 = 150_451;
pub const A_SEC_YES: u64 = 150_452;

/// Approve… and Turn Down under a key, by the machine's name
pub const APPROVE: &str = "security.approve.";
pub const TURN_DOWN: &str = "security.turndown.";
/// someone on an item's page, by handle
pub const ACCESS: &str = "security.access.";
/// the item page's first stop, its Revoke…, and a revoke's notice
pub const ITEM: &str = "security.item";
pub const REVOKE: &str = "security.revoke";
pub const REVOKED: &str = "security.revoked";

/// A line under a section: its words, its badge's, and its tone.
pub type Line = (String, &'static str, Tone);

/// What the page has open, kept while the board is read again (Data's `security`).
#[derive(Clone, Debug, Default)]
pub struct Here {
    /// the vault item whose page shows in the page's place, by name
    pub open: Option<String>,
    /// its page as the board has it: None while it's read, Err: core's words
    pub item: Option<Result<pb::Secret, String>>,
    /// the question that's up
    pub asking: Option<Ask>,
    /// under Machine keys: an approve this Mac won't trust, a refusal
    pub keys_line: Option<Line>,
    /// under Vault, or on an item's page: a refusal
    pub vault_line: Option<Line>,
    /// a revoke's notice until it's read (Swift's alert): its title and words
    pub revoked: Option<(String, String)>,
    /// one of the page's writes is on its way
    pub busy: bool,
}

/// A question the page asks before a write (Swift's confirmationDialogs).
#[derive(Clone, Debug, PartialEq)]
pub enum Ask {
    /// a machine's key, by its id (`machine`), shown by its name, and the fingerprint the person compares
    Approve { machine: String, shown: String, fingerprint: String },
    Remove { name: String, handle: String },
    Revoke { name: String },
}

impl Ask {
    fn approve(m: &Machine) -> Ask {
        Ask::Approve { machine: sec::machine_ref(m), shown: sec::machine_shown(m), fingerprint: m.fingerprint.clone() }
    }

    pub fn title(&self) -> String {
        match self {
            Ask::Approve { shown, .. } => sec::approve_ask(shown),
            Ask::Remove { name, handle } => sec::remove_ask(name, handle),
            Ask::Revoke { name } => sec::revoke_ask(name),
        }
    }

    /// what it's for, under the question (Remove's has none, as Swift's)
    pub fn why(&self) -> String {
        match self {
            Ask::Approve { shown, fingerprint, .. } => sec::approve_why(shown, fingerprint),
            Ask::Remove { .. } => String::new(),
            Ask::Revoke { .. } => sec::REVOKE_WHY.into(),
        }
    }

    pub fn yes(&self) -> String {
        match self {
            Ask::Approve { fingerprint, .. } => sec::approve_yes(fingerprint),
            Ask::Remove { handle, .. } => sec::remove_yes(handle),
            Ask::Revoke { .. } => sec::REVOKE_YES.into(),
        }
    }

    /// its yes takes something away: drawn in the alert's colour
    pub fn destructive(&self) -> bool {
        !matches!(self, Ask::Approve { .. })
    }
}

// ---- reading the board

/// Before the board is read again: the page's own, with what the board's writes came to since.
pub fn keep(data: &mut Data, board: &mut dyn Board) -> Here {
    let mut h = std::mem::take(&mut data.security);
    while let Some(s) = board.take_security_said() {
        apply(&mut h, s);
    }
    h
}

/// After: back in the data, with the open item's page as the board has it now.
pub fn put(data: &mut Data, board: &dyn Board, mut h: Here) {
    h.item = h.open.as_deref().and_then(|n| board.vault_item(n));
    h.busy = board.security_busy();
    data.security = h;
}

/// A write's answer on the page: a line where it was asked, or a revoke's notice, its page gone.
fn apply(h: &mut Here, s: Said) {
    let line = |s: &Said| {
        s.line().map(|l| match s.result {
            Ok(_) => (l, "Not trusted", Tone::Warm),
            Err(_) => (l, "Not done", Tone::Alert),
        })
    };
    match (&s.write, &s.result) {
        (Write::Approve { .. } | Write::TurnDown { .. }, _) => h.keys_line = line(&s),
        (Write::Revoke { name }, Ok(Done::Revoked { saved })) => {
            h.revoked = Some((sec::revoked_title(name), sec::revoked_words(saved)));
            h.vault_line = None;
            if h.open.as_deref() == Some(name.as_str()) {
                h.open = None;
                h.item = None;
            }
        }
        (Write::RemoveAccess { .. } | Write::Revoke { .. }, _) => h.vault_line = line(&s),
    }
}

// ---- the rows

fn key_row_id(i: usize, m: &Machine) -> String {
    if i == 0 { "security.machines".to_string() } else { format!("security.machine.{}", m.name) }
}

fn vault_row_id(i: usize, s: &pb::Secret) -> String {
    if i == 0 { "security.vault".to_string() } else { format!("security.vault.{}", s.name) }
}

/// The machine key a row is, by its id.
fn key_of(data: &Data, id: &str) -> Option<Machine> {
    if id == "security.machines" {
        return data.machine_keys.first().cloned();
    }
    let name = id.strip_prefix("security.machine.")?;
    data.machine_keys.iter().find(|m| m.name == name).cloned()
}

/// The vault item a row of the list opens, by its id.
fn vault_name(data: &Data, id: &str) -> Option<String> {
    if data.security.open.is_some() {
        return None;
    }
    if id == "security.vault" {
        return data.secrets.first().map(|s| s.name.clone());
    }
    let name = id.strip_prefix("security.vault.")?;
    data.secrets.iter().any(|s| s.name == name).then(|| name.to_string())
}

/// A row Return (or a click) does something on: a key waiting on you, a vault item, a revoke's notice. The tree says
/// it's a button.
pub fn opens(data: &Data, id: &str) -> bool {
    if data.security.open.is_some() {
        return false;
    }
    id == REVOKED || key_of(data, id).is_some_and(|m| sec::waits(&m)) || vault_name(data, id).is_some()
}

/// A time in this Mac's own time zone (loupe: a time reads as local to whoever sees it), as Settings writes times.
fn local(data: &Data, secs: i64) -> String {
    next_board::when(secs + data.awake.offset)
}

fn line_row(l: &Line) -> Row {
    Row { id: None, kind: Kind::Info { title: l.0.clone(), lines: vec![], badge: Some((l.1.to_string(), l.2)), mono: false } }
}

/// The page's Machine keys and Vault, or an item's page in the page's place: true then (nothing else on the page).
pub fn rows(data: &Data, out: &mut Vec<Row>) -> bool {
    let h = &data.security;
    if let Some(name) = &h.open {
        item_page(data, name, out);
        return true;
    }
    out.push(Row::section("Machine keys"));
    for (i, m) in data.machine_keys.iter().enumerate() {
        out.push(crate::rows::machine_key_row(m, key_row_id(i, m)));
        if sec::waits(m) {
            // the blue primary, as Account's Let in and the cards' Approve (velocity 59459)
            out.push(Row::stop(format!("{APPROVE}{}", m.name), Kind::Button { title: "Approve…".into(), role: ButtonRole::Primary, enabled: !h.busy }));
            out.push(Row::stop(format!("{TURN_DOWN}{}", m.name), Kind::Button { title: sec::TURN_DOWN.into(), role: ButtonRole::Destructive, enabled: !h.busy }));
        }
    }
    if data.machine_keys.is_empty() {
        out.push(Row::info(Some("security.machines".into()), "None yet", vec![], None));
    }
    out.extend(h.keys_line.as_ref().map(line_row));
    out.push(Row::note(sec::MACHINES_FOOTER));
    out.push(Row::section("Vault"));
    if let Some((title, words)) = &h.revoked {
        out.push(Row::info(Some(REVOKED.into()), title, words.lines().map(str::to_string).collect(), None));
    }
    for (i, s) in data.secrets.iter().enumerate() {
        out.push(crate::rows::secret_row(s, vault_row_id(i, s), data.awake.offset)); // (Vault.swift's stops)
    }
    if data.secrets.is_empty() {
        out.push(Row::info(Some("security.vault".into()), "Nothing stored yet", vec![], None));
    }
    out.extend(h.vault_line.as_ref().map(line_row));
    out.push(Row::note(sec::VAULT_FOOTER));
    false
}

/// An item's own page (VaultItemSheet): never a value, which core doesn't have.
fn item_page(data: &Data, name: &str, out: &mut Vec<Row>) {
    let h = &data.security;
    out.push(Row::section(&format!("Vault › {name}")));
    out.extend(h.vault_line.as_ref().map(line_row));
    let s = match &h.item {
        None => {
            out.push(Row::info(Some(ITEM.into()), "Reading…", vec![], None));
            return;
        }
        Some(Err(why)) => {
            out.push(Row::info(Some(ITEM.into()), &format!("Couldn't read {name}"), vec![why.clone()], Some(("Not read".into(), Tone::Alert))));
            return;
        }
        Some(Ok(s)) => s,
    };
    out.push(Row::info(Some(ITEM.into()), "What", vec![sec::what(s)], None));
    if let Some(v) = s.version {
        out.push(Row::info(None, "Version", vec![format!("v{v}")], None));
    }
    if let Some(by) = sec::stored_by(s) {
        out.push(Row::info(None, "Stored first by", vec![format!("@{by}")], None));
    }
    let on = sec::sealed_for(s);
    out.push(Row::info(None, "Sealed for", vec![if on.is_empty() { "–".into() } else { on.join(", ") }], None));
    if let Some(t) = s.expires_at.as_option() {
        let badge = s.expired.then(|| ("Expired".to_string(), Tone::Warm));
        out.push(Row::info(None, if s.expired { "Expired" } else { "Expires" }, vec![local(data, t.seconds)], badge));
    }
    if let Some(note) = s.note.as_deref().filter(|n| !n.is_empty()) {
        out.push(Row::info(None, note, vec![], None));
    }
    out.push(Row::section("Who can use it"));
    let who = sec::access(s);
    if who.is_empty() {
        out.push(Row::info(None, "Nobody", vec![], None));
    }
    for handle in who {
        let id = format!("{ACCESS}{handle}");
        if sec::removable(s, &handle) {
            out.push(Row::stop(id, Kind::Action { title: format!("@{handle}"), detail: None, shortcut: Some("⌫ Remove".into()), on: false }));
        } else {
            out.push(Row::info(Some(id), &format!("@{handle}"), vec![], None));
        }
    }
    out.push(Row::section("Log"));
    if s.log.is_empty() {
        out.push(Row::info(None, "No uses yet", vec![], None));
    }
    for u in &s.log {
        let mut lines: Vec<String> = sec::at(u).map(|t| local(data, t)).into_iter().collect();
        lines.extend(u.detail.clone().filter(|d| !d.is_empty()));
        out.push(Row::info(None, &sec::action(u), lines, None));
    }
    if !sec::revoked(s) {
        out.push(Row::stop(REVOKE, Kind::Button { title: sec::revoke_button(name), role: ButtonRole::Destructive, enabled: !h.busy }));
        out.push(Row::note(sec::REVOKE_FOOTER));
    }
}

// ---- the view's

impl SettingsView {
    /// Shown a page from another: nothing of Security's stays open; arriving on it reads the keys again (Swift reads
    /// them each time the section shows).
    pub(crate) fn security_show(&mut self, page: Page) {
        self.data.security = Here::default();
        if page == Page::Security {
            self.board.borrow_mut().reload_machine_keys();
        }
    }

    fn security_refresh(&mut self, cx: &mut Context<Self>) {
        self.read_board();
        self.rebuild(false);
        self.reveal();
        cx.notify();
    }

    fn security_ask(&mut self, ask: Ask, cx: &mut Context<Self>) {
        self.data.security.asking = Some(ask);
        cx.notify();
    }

    pub fn security_cancel(&mut self, cx: &mut Context<Self>) {
        self.data.security.asking = None;
        cx.notify();
    }

    /// The question's yes: the write goes to the board; an Err is one that wasn't sent (a read-only board).
    pub fn security_confirm(&mut self, cx: &mut Context<Self>) {
        let Some(ask) = self.data.security.asking.take() else { return };
        let r = {
            let mut b = self.board.borrow_mut();
            match &ask {
                Ask::Approve { machine, fingerprint, .. } => b.approve_machine_key(machine, fingerprint),
                Ask::Remove { name, handle } => b.remove_vault_access(name, handle),
                Ask::Revoke { name } => b.revoke_secret(name),
            }
        };
        if let Err(e) = r {
            let l = (e, "Not sent", Tone::Alert);
            match ask {
                Ask::Approve { .. } => self.data.security.keys_line = Some(l),
                _ => self.data.security.vault_line = Some(l),
            }
        }
        self.security_refresh(cx);
    }

    /// Turn Down: at once, as Swift's button.
    fn security_turn_down(&mut self, m: &Machine, cx: &mut Context<Self>) {
        let r = self.board.borrow_mut().turn_down_machine_key(&sec::machine_ref(m));
        if let Err(e) = r {
            self.data.security.keys_line = Some((e, "Not sent", Tone::Alert));
        }
        self.security_refresh(cx);
    }

    /// An item's page in the page's place, read again, the keys on its first row.
    fn security_open(&mut self, name: String, cx: &mut Context<Self>) {
        self.board.borrow_mut().reload_vault_item(&name);
        let h = &mut self.data.security;
        h.open = Some(name);
        h.item = None;
        h.vault_line = None;
        h.revoked = None;
        self.read_board();
        self.rebuild(true);
        self.side = Side::Page;
        self.stop = self.stops().first().copied();
        self.reveal();
        cx.notify();
    }

    /// Back to the list, the keys on the item it was.
    fn security_close(&mut self, cx: &mut Context<Self>) {
        let name = self.data.security.open.take();
        self.data.security.item = None;
        self.data.security.vault_line = None;
        self.rebuild(true);
        self.side = Side::Page;
        let id = name.and_then(|n| self.data.secrets.iter().position(|s| s.name == n).map(|i| vault_row_id(i, &self.data.secrets[i])));
        self.stop = id.and_then(|id| self.rows.iter().position(|r| r.id.as_deref() == Some(id.as_str()))).or_else(|| self.stops().first().copied());
        self.reveal();
        cx.notify();
    }

    /// Return (or a click) on a row of the page: false, not one of its own.
    pub(crate) fn security_activate(&mut self, id: &str, cx: &mut Context<Self>) -> bool {
        if self.page != Page::Security {
            return false;
        }
        if id == REVOKED {
            self.data.security.revoked = None;
            self.rebuild(false);
            self.stop = self.stops().first().copied();
            cx.notify();
            return true;
        }
        if let Some(m) = key_of(&self.data, id) {
            if sec::waits(&m) {
                self.security_ask(Ask::approve(&m), cx);
            }
            return true;
        }
        if let Some(name) = id.strip_prefix(APPROVE) {
            if let Some(m) = self.data.machine_keys.iter().find(|m| m.name == name).cloned() {
                self.security_ask(Ask::approve(&m), cx);
            }
            return true;
        }
        if let Some(name) = id.strip_prefix(TURN_DOWN) {
            if let Some(m) = self.data.machine_keys.iter().find(|m| m.name == name).cloned() {
                self.security_turn_down(&m, cx);
            }
            return true;
        }
        if let Some(handle) = id.strip_prefix(ACCESS) {
            self.security_ask_remove(handle, cx);
            return true;
        }
        if id == REVOKE {
            if let Some(name) = self.data.security.open.clone() {
                self.security_ask(Ask::Revoke { name }, cx);
            }
            return true;
        }
        if let Some(name) = vault_name(&self.data, id) {
            self.security_open(name, cx);
            return true;
        }
        false
    }

    /// Remove's question, for anyone on the open item's list but whoever stored it.
    fn security_ask_remove(&mut self, handle: &str, cx: &mut Context<Self>) {
        let (Some(name), Some(Ok(s))) = (self.data.security.open.clone(), self.data.security.item.as_ref()) else { return };
        if sec::removable(s, handle) && sec::access(s).iter().any(|h| h == handle) {
            self.security_ask(Ask::Remove { name, handle: handle.to_string() }, cx);
        }
    }

    /// A press while the question is up (modal: Some(true) whatever it is), or the page's own (⌫, Esc on an item's
    /// page). None: the page's keys as ever.
    pub(crate) fn security_key(&mut self, s: &Stroke, cx: &mut Context<Self>) -> Option<bool> {
        let plain = s.mods == 0;
        if self.data.security.asking.is_some() {
            match s.key.as_str() {
                "enter" if plain => self.security_confirm(cx),
                "escape" if plain => self.security_cancel(cx),
                _ => {}
            }
            return Some(true);
        }
        if self.side != Side::Page || self.page != Page::Security || !plain {
            return None;
        }
        let at = self.stop_id().map(str::to_string);
        match s.key.as_str() {
            "escape" if self.data.security.open.is_some() => self.security_close(cx),
            "delete" => {
                let at = at?;
                if let Some(handle) = at.strip_prefix(ACCESS) {
                    self.security_ask_remove(handle, cx);
                } else if let Some(m) = key_of(&self.data, &at).filter(sec::waits) {
                    self.security_turn_down(&m, cx);
                } else {
                    return None;
                }
            }
            _ => return None,
        }
        Some(true)
    }

    pub(crate) fn security_hints(&self) -> Option<Vec<(&'static str, &'static str)>> {
        if let Some(ask) = &self.data.security.asking {
            let yes = match ask {
                Ask::Approve { .. } => "approve",
                Ask::Remove { .. } => "remove",
                Ask::Revoke { .. } => "revoke for everyone",
            };
            return Some(vec![("Return", yes), ("Esc", "cancel")]);
        }
        if self.side != Side::Page || self.page != Page::Security {
            return None;
        }
        let at = self.stop_id().unwrap_or_default();
        if self.data.security.open.is_some() {
            return Some(match at {
                REVOKE => vec![("↑↓", "rows"), ("Return", "revoke…"), ("Esc", "back to the vault")],
                a if a.starts_with(ACCESS) && self.rows.iter().any(|r| r.id.as_deref() == Some(a) && matches!(r.kind, Kind::Action { .. })) => {
                    vec![("↑↓", "rows"), ("Return", "remove…"), ("⌫", "remove…"), ("Esc", "back to the vault")]
                }
                _ => vec![("↑↓", "rows"), ("Esc", "back to the vault")],
            });
        }
        if at == REVOKED {
            return Some(vec![("↑↓", "rows"), ("Return", "OK"), ("Esc", "back")]);
        }
        if key_of(&self.data, at).is_some_and(|m| sec::waits(&m)) {
            return Some(vec![("↑↓", "rows"), ("Return", "approve…"), ("⌫", "turn down"), ("Esc", "back")]);
        }
        if vault_name(&self.data, at).is_some() {
            return Some(vec![("↑↓", "rows"), ("Return", "open"), ("Esc", "back")]);
        }
        None
    }

    /// The question over the page, as Swift's dialog: its words, Cancel and its yes (the default).
    pub(crate) fn security_overlay(&self, p: &Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let ask = self.data.security.asking.as_ref()?;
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
        let why = ask.why();
        let card = div()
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
            .child(track(&self.rects, A_SEC_ASK))
            .child(div().font_weight(FontWeight::BOLD).child(ask.title()))
            .when(!why.is_empty(), |d| d.child(div().typed(TypeStyle::Subheadline, p).text_color(p.dim).child(why)))
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap_2()
                    .pt_2()
                    .child(pill("security-ask-no", A_SEC_NO, sec::APPROVE_NO.into(), false, ask.destructive()).on_click(cx.listener(|v, _, _, cx| v.security_cancel(cx))))
                    .child(pill("security-ask-yes", A_SEC_YES, ask.yes(), true, ask.destructive()).on_click(cx.listener(|v, _, _, cx| v.security_confirm(cx)))),
            );
        Some(
            div()
                .id("security-overlay")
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

    /// The question's nodes over the page's; its yes has the focus, as an alert's default.
    pub(crate) fn security_fragment(
        &self,
        nodes: &mut Vec<(NodeId, Node)>,
        kids: &mut Vec<NodeId>,
        focus: &mut Option<NodeId>,
        rects: &std::collections::HashMap<u64, gpui::Bounds<gpui::Pixels>>,
    ) {
        let Some(ask) = &self.data.security.asking else { return };
        let mut push = |id: u64, mut n: Node| {
            bounds(&mut n, rects, id);
            nodes.push((NodeId(id), n));
        };
        let mut ids = vec![];
        for (id, words) in [(A_SEC_NO, sec::APPROVE_NO.to_string()), (A_SEC_YES, ask.yes())] {
            let mut b = Node::new(Role::Button);
            b.set_label(words);
            b.add_action(A11yAction::Click);
            push(id, b);
            ids.push(NodeId(id));
        }
        let mut dialog = Node::new(Role::Dialog);
        dialog.set_label(ask.title());
        let why = ask.why();
        if !why.is_empty() {
            dialog.set_description(why);
        }
        dialog.set_children(ids);
        push(A_SEC_ASK, dialog);
        kids.push(NodeId(A_SEC_ASK));
        *focus = Some(NodeId(A_SEC_YES));
    }

    /// A click from the tree: the question's buttons (modal: nothing under it acts), or a row of the page's own (a key
    /// waiting, a vault item, a button). None: not the page's.
    pub(crate) fn security_act(&mut self, id: u64, action: A11yAction, cx: &mut Context<Self>) -> Option<bool> {
        if self.data.security.asking.is_some() {
            match (id, action) {
                (A_SEC_NO, A11yAction::Click) => self.security_cancel(cx),
                (A_SEC_YES, A11yAction::Click) => self.security_confirm(cx),
                _ => return Some(false),
            }
            return Some(true);
        }
        if self.page != Page::Security || action != A11yAction::Click || id < crate::A_ROW0 {
            return None;
        }
        let ix = (id - crate::A_ROW0) as usize;
        let row = self.rows.get(ix)?.clone();
        if !matches!(row.kind, Kind::Info { .. } | Kind::Button { .. }) {
            return None;
        }
        let rid = row.id?;
        self.select(ix, cx);
        Some(self.security_activate(&rid, cx))
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use gpui::{Render, TestAppContext, VisualTestContext};
    use next_board::{Board, FixtureBoard, SharedBoard};
    use next_theme::settings::Settings;
    use next_actions::Keys;

    use gpui::Entity;

    use super::*;
    use crate::view_with;

    fn data(b: &FixtureBoard) -> Data {
        Data::of(b)
    }

    fn page(d: &Data) -> Vec<Row> {
        crate::rows::rows(Page::Security, d, &Settings::default(), &Keys::builtin(), "/tmp/settings.toml")
    }

    fn ids(rows: &[Row]) -> Vec<String> {
        rows.iter().filter_map(|r| r.id.clone()).collect()
    }

    /// Swift's buttons under each key that isn't approved; Return on one of them opens nothing else.
    #[test]
    fn a_key_waiting_has_approve_and_turn_down_and_an_approved_one_none() {
        let d = data(&FixtureBoard::new());
        let ids = ids(&page(&d));
        for m in ["nixos", "studio"] {
            assert!(ids.contains(&format!("{APPROVE}{m}")) && ids.contains(&format!("{TURN_DOWN}{m}")), "{m}: {ids:?}");
        }
        for m in ["mac-m4", "jamess-macbook-air"] {
            assert!(!ids.contains(&format!("{APPROVE}{m}")), "{m} is approved");
        }
        assert!(opens(&d, "security.machine.studio") && !opens(&d, "security.machines"), "mac-m4's is approved already");
        assert!(opens(&d, "security.vault") && opens(&d, "security.vault.rota.work"));
        assert!(!opens(&Data::default(), "security.vault"), "Nothing stored yet opens nothing");
        // Swift's words, not "not in Pointman Next yet"
        let notes: Vec<String> = page(&d).iter().filter_map(|r| match &r.kind { Kind::Note(t) => Some(t.clone()), _ => None }).collect();
        assert!(notes.contains(&sec::MACHINES_FOOTER.to_string()) && notes.contains(&sec::VAULT_FOOTER.to_string()));
        assert!(notes.iter().all(|n| !n.contains("not in Pointman Next yet")), "{notes:?}");
    }

    #[test]
    fn an_items_page_has_who_can_use_it_its_log_and_revoke_and_never_a_value() {
        let mut d = data(&FixtureBoard::new());
        let b = FixtureBoard::new();
        d.security.open = Some("GRAFANA_API_KEY".into());
        d.security.item = b.vault_item("GRAFANA_API_KEY");
        let rows = page(&d);
        let ids = ids(&rows);
        assert_eq!(ids, [ITEM.to_string(), format!("{ACCESS}velocity"), format!("{ACCESS}vel29-trace"), REVOKE.to_string()], "only the item's page");
        let words = format!("{rows:?}");
        for said in ["Sealed for", "mac-m4, nixos", "Stored first by", "@james", "@velocity ran a command with v3 on mac-m4", "Revoke GRAFANA_API_KEY…"] {
            assert!(words.contains(said), "{said} in {words}");
        }
        // anyone but whoever stored it can be removed (the fixture's list hasn't james on it)
        assert!(matches!(&rows.iter().find(|r| r.id.as_deref() == Some("security.access.velocity")).unwrap().kind, Kind::Action { .. }));
        // still reading; or core's words
        d.security.item = None;
        assert!(matches!(&page(&d)[1].kind, Kind::Info { title, .. } if title == "Reading…"));
        d.security.item = Some(Err("there's no GRAFANA_API_KEY in the vault".into()));
        assert!(format!("{:?}", page(&d)).contains("there's no GRAFANA_API_KEY in the vault"));
    }

    #[test]
    fn a_writes_answer_shows_where_it_was_asked() {
        let mut b = FixtureBoard::new();
        b.security.approve_holds = Some("0000-0000-0000-0001".into());
        b.approve_machine_key("machine_3", "77AA-1234-BEEF-0042").unwrap();
        let mut d = data(&b);
        let h = keep(&mut d, &mut b);
        put(&mut d, &b, h);
        let l = d.security.keys_line.clone().unwrap();
        assert_eq!((l.1, l.2), ("Not trusted", Tone::Warm));
        assert!(l.0.contains("won't seal terminals to it"));
        // a revoke closes its page and says which files it's still in
        d.security.open = Some("rota.work".into());
        b.revoke_secret("rota.work").unwrap();
        let h = keep(&mut d, &mut b);
        let mut d = data(&b);
        put(&mut d, &b, h);
        assert_eq!(d.security.open, None);
        assert_eq!(d.security.revoked, Some(("Revoked rota.work".into(), "It's still in these files:\n~/rota/.env on jamess-macbook-air (v1)".into())));
        assert!(ids(&page(&d)).contains(&REVOKED.to_string()));
        assert!(!ids(&page(&d)).contains(&"security.vault.rota.work".to_string()));
        // a refusal: its words under Vault, the item still there
        b.writes.refuse = Some("whoever stored it, or a workspace's owner or admin, through an app".into());
        b.revoke_secret("YOUTUBE_OAUTH").unwrap();
        let h = keep(&mut d, &mut b);
        put(&mut d, &b, h);
        let l = d.security.vault_line.clone().unwrap();
        assert_eq!((l.0.as_str(), l.1), ("Couldn't revoke YOUTUBE_OAUTH: whoever stored it, or a workspace's owner or admin, through an app", "Not done"));
    }

    /// VEL-105 (velocity's stills): beside a long line (a new key's note, a vault item's last use) a row's name keeps a
    /// width of its own, so "nixos" and GRAFANA_API_KEY aren't drawn a letter a line in a narrow window; the long line
    /// wraps under itself instead. Approve… is the blue primary.
    #[gpui::test]
    fn names_keep_their_width_beside_long_lines(cx: &mut TestAppContext) {
        let (v, cx) = windowed(cx, "names", next_board::fixture());
        cx.simulate_resize(gpui::size(gpui::px(720.), gpui::px(1000.)));
        // by their names: a section's first row has the section's id (key_row_id, vault_row_id), not its own
        let row_of = |v: &SettingsView, name: &str| v.rows().iter().position(|r| matches!(&r.kind, Kind::Info { title, .. } if title == name));
        for name in ["nixos", "GRAFANA_API_KEY"] {
            v.update(cx, |v, cx| {
                if v.page() != Page::Security {
                    v.show(Page::Security, cx);
                }
                let ix = row_of(v, name).unwrap_or_else(|| panic!("no {name} row"));
                v.select(ix, cx);
            });
            cx.run_until_parked();
            cx.update(|window, cx| window.draw(cx).clear());
            cx.update(|window, cx| window.draw(cx).clear());
            v.read_with(cx, |v, _| {
                let ix = row_of(v, name).unwrap();
                let b = v.rects.borrow().get(&(crate::A_ROW0 + ix as u64)).copied().unwrap_or_else(|| panic!("{name}'s row isn't drawn"));
                assert!(b.size.height < gpui::px(160.), "{name}'s row is {:?} high: its name is squeezed", b.size.height);
            });
        }
        v.read_with(cx, |v, _| {
            let approve = v.rows().iter().find(|r| r.id.as_deref().is_some_and(|i| i.starts_with(APPROVE))).map(|r| r.kind.clone());
            assert!(matches!(approve, Some(Kind::Button { role: ButtonRole::Primary, .. })), "{approve:?}");
        });
    }

    struct Host(Entity<SettingsView>);
    impl Render for Host {
        fn render(&mut self, _: &mut gpui::Window, _: &mut Context<Self>) -> impl IntoElement {
            self.0.clone()
        }
    }

    fn windowed<'a>(cx: &'a mut TestAppContext, name: &str, board: SharedBoard) -> (Entity<SettingsView>, &'a mut VisualTestContext) {
        // a folder of its own, as tests.rs's: Storage's row measures the settings file's folder as the view opens
        let file = crate::scratch_file(&format!("security-{name}"));
        crate::ensure(&file);
        std::fs::write(&file, "").unwrap();
        cx.update(|cx| {
            next_theme::install(cx, "night");
            next_ui::text_input::bind_keys(cx);
        });
        let (host, cx) = cx.add_window_view(|_, cx| Host(view_with(board, file.clone(), cx)));
        let v = host.read_with(cx, |h, _| h.0.clone());
        cx.run_until_parked();
        (v, cx)
    }

    fn press(cx: &mut VisualTestContext, keys: &str) {
        cx.simulate_keystrokes(keys);
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear());
    }

    fn on(v: &Entity<SettingsView>, cx: &mut VisualTestContext, id: &str) {
        v.update(cx, |v, cx| {
            if v.page() != Page::Security {
                v.show(Page::Security, cx);
            }
            let ix = v.rows().iter().position(|r| r.id.as_deref() == Some(id)).unwrap_or_else(|| panic!("no {id}"));
            v.select(ix, cx);
        });
        cx.run_until_parked();
    }

    fn fixture() -> (Rc<RefCell<FixtureBoard>>, SharedBoard) {
        let f = Rc::new(RefCell::new(FixtureBoard::new()));
        let shared: SharedBoard = f.clone();
        (f, shared)
    }

    /// Return on a waiting key asks first, with its fingerprint; Esc cancels and nothing goes; Return approves.
    #[gpui::test]
    fn approving_a_key_by_keys_asks_with_its_fingerprint_first(cx: &mut TestAppContext) {
        let (f, board) = fixture();
        let (v, cx) = windowed(cx, "approve", board);
        on(&v, cx, "security.machine.studio");
        press(cx, "enter");
        let ask = v.read_with(cx, |v, _| v.data.security.asking.clone()).expect("asked first");
        assert_eq!(ask.title(), "Approve studio?");
        assert_eq!(ask.yes(), "It shows DEAD-BEEF-0000-1111: Approve");
        // modal: ↓ does nothing, Esc cancels, nothing sent
        press(cx, "down");
        assert_eq!(v.read_with(cx, |v, _| v.stop_id().map(str::to_string)), Some("security.machine.studio".into()));
        press(cx, "escape");
        assert!(v.read_with(cx, |v, _| v.data.security.asking.is_none()));
        assert!(!f.borrow().acts().iter().any(|a| a.starts_with("ApproveMachine")));
        press(cx, "enter");
        press(cx, "enter");
        assert_eq!(f.borrow().acts().last().map(String::as_str), Some("ApproveMachine machine_9 DEAD-BEEF-0000-1111"));
        let rows = v.read_with(cx, |v, _| v.rows().to_vec());
        assert!(!ids(&rows).contains(&format!("{APPROVE}studio")), "approved: its buttons go");
    }

    /// ⌫ on a waiting key turns it down at once, as Swift's button; a refusal says why under the section.
    #[gpui::test]
    fn turning_down_by_keys_goes_at_once_and_a_refusal_says_why(cx: &mut TestAppContext) {
        let (f, board) = fixture();
        f.borrow_mut().writes.refuse = Some("a workspace's owners and admins decide which machines get secrets, through an app".into());
        let (v, cx) = windowed(cx, "turndown", board);
        on(&v, cx, "security.machine.nixos");
        press(cx, "backspace");
        assert_eq!(f.borrow().acts().last().map(String::as_str), Some("RejectMachine machine_3"));
        let l = v.read_with(cx, |v, _| v.data.security.keys_line.clone()).expect("its words");
        assert_eq!(l.0, "Couldn't turn down nixos: a workspace's owners and admins decide which machines get secrets, through an app");
    }

    /// Return on an item opens its page; ⌫ on someone asks, Return takes them off; Revoke… asks, Return revokes and its
    /// notice says which files; Esc on a page goes back to the list.
    #[gpui::test]
    fn an_items_page_by_keys_removes_someone_and_revokes_each_after_asking(cx: &mut TestAppContext) {
        let (f, board) = fixture();
        let (v, cx) = windowed(cx, "item", board);
        on(&v, cx, "security.vault.rota.work");
        press(cx, "enter");
        assert_eq!(v.read_with(cx, |v, _| v.data.security.open.clone()), Some("rota.work".into()));
        press(cx, "escape");
        assert_eq!(v.read_with(cx, |v, _| (v.data.security.open.clone(), v.stop_id().map(str::to_string))), (None, Some("security.vault.rota.work".into())));
        on(&v, cx, "security.vault");
        press(cx, "enter");
        on(&v, cx, "security.access.velocity");
        press(cx, "backspace");
        let ask = v.read_with(cx, |v, _| v.data.security.asking.clone()).expect("asked first");
        assert_eq!(ask.title(), "Take GRAFANA_API_KEY away from @velocity?");
        assert!(!f.borrow().acts().iter().any(|a| a.starts_with("UpdateSecret")));
        press(cx, "enter");
        assert_eq!(f.borrow().acts().last().map(String::as_str), Some("UpdateSecret GRAFANA_API_KEY accessRemove velocity"));
        assert!(!v.read_with(cx, |v, _| ids(v.rows())).contains(&"security.access.velocity".to_string()));
        on(&v, cx, REVOKE);
        press(cx, "enter");
        assert_eq!(v.read_with(cx, |v, _| v.data.security.asking.clone()), Some(Ask::Revoke { name: "GRAFANA_API_KEY".into() }));
        press(cx, "enter");
        assert_eq!(f.borrow().acts().last().map(String::as_str), Some("RevokeSecret GRAFANA_API_KEY"));
        v.read_with(cx, |v, _| {
            assert_eq!(v.data.security.open, None, "its page goes");
            assert_eq!(v.data.security.revoked.as_ref().map(|r| r.1.as_str()), Some("It was never saved to a file."));
        });
    }
}
