//! VEL-130: `/secrets list` as the vault's rows, in the answer's panel above the box (no popup), read through the
//! board's `secrets` (ListSecrets), never parsed from core's typed answer. A row: the secret's name in the code face,
//! who can use it ("You" first, two names, "+3"), its last use, and its value hidden, as a secret chip's is.
//!
//! - **Keys, no pointer needed:** Tab from the box gives the list the keys, its first row picked; ↑ ↓ pick; V or
//!   Return reveals or hides the picked row's value; C copies it without drawing it (Copied for a moment); R reads
//!   the vault again; Esc gives the keys back to the box, and Esc in the box closes the panel. ⇞ ⇟ still scroll a page.
//! - **One reveal path:** a row's value is the chips' own (the board's `reveal_secret`, `hide_secret`, `secret_chip`),
//!   kept under [`VAULT`] in place of a post's id; Copy is the app's (secret_keys.rs: concealed on the clipboard).
//!   A value hides again when the pick moves, when the panel closes, and on the chip's own 30 s.
//! - **States:** the list Next last had at once, read again behind it; three grey rows after 400 ms the first time;
//!   empty; failed, with Retry; offline, the last list with when it's from and no reveal; a file, which has no reveal;
//!   and a secret no machine can open from here, or that core turned down ("Not on this Mac").

use std::time::{Duration, Instant};

use gpui::{AnyElement, Context, FontWeight, IntoElement, SharedString, div, prelude::*, px};
use next_board::secrets::{self, Chip, Phase};
use next_board::{ListLoad, pb};
use next_theme::tokens::{Fill, Radius, Space, TypeStyle, Typed, alpha, pt};
use next_theme::{Palette, icon};
use next_ui::accesskit::{Action as A11yAction, Node, NodeId, Role};
use next_ui::track;

use crate::ReplyBox;

/// What the rows' chips are kept under, in place of a post's id (no post is called this).
pub const VAULT: &str = "vault";
/// the list, its Retry, and each row (and the picked row's Copy) from 195_000
pub const A_VAULT: u64 = 190_006;
pub const A_VAULT_RETRY: u64 = 190_007;
pub const A_VAULT_LINE: u64 = 190_008;
pub const A_VAULT0: u64 = 195_000;
const A_VAULT_END: u64 = 200_000;
/// how often the panel draws again while something in it moves by itself (a reveal, its countdown, Copied)
const TICK: Duration = Duration::from_millis(100);
/// the least a row is high (24 pt) and its columns' widths, which grow with the text size
const ROW: f32 = 24.;
const WHO_W: f32 = 170.;
const USED_W: f32 = 130.;
const VALUE_W: f32 = 150.;

/// A row's value copied: the app copies it (concealed, as a chip's Copy), the row says Copied.
pub struct VaultCopy(pub String);
impl gpui::EventEmitter<VaultCopy> for ReplyBox {}

/// The panel while it's open.
pub struct Panel {
    /// the picked row
    pub sel: usize,
    /// the list has the keys
    pub keys: bool,
    /// MB-1155: `/secrets get NAME`: that secret's row alone
    pub only: Option<String>,
    opened: Instant,
    /// C on a hidden row: its name, copied as its value comes and never drawn, then hidden again
    copy_when_in: Option<String>,
    /// the row that says Copied, since then
    copied: Option<(String, Instant)>,
    ticking: bool,
}

impl Panel {
    pub fn new() -> Panel {
        Panel { sel: 0, keys: false, only: None, opened: Instant::now(), copy_when_in: None, copied: None, ticking: false }
    }

    /// the row that says Copied now
    pub fn copied(&self) -> Option<&str> {
        self.copied.as_ref().filter(|(_, at)| at.elapsed() < secrets::COPIED_FOR).map(|(n, _)| n.as_str())
    }
}

impl Default for Panel {
    fn default() -> Panel {
        Panel::new()
    }
}

/// What a row's value can do here.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Value {
    /// a value or an .env: revealed and copied as a chip
    Chip,
    /// a file: no reveal
    File,
    /// no version ready, or no machine holds it: nothing can open it from here
    NotHere,
}

/// A secret as its row says it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub name: String,
    /// "You, velocity, airlane +2"; "–" for nobody
    pub who: String,
    /// every name, for its tooltip
    pub everyone: String,
    /// "you, velocity and airlane", for VoiceOver
    pub who_spoken: String,
    /// "3 h ago · loupe", "never"
    pub used: String,
    /// "last used 3 hours ago by loupe", "never used"
    pub used_spoken: String,
    pub value: Value,
}

fn and(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// Who can use it: "You" first when you're on its list, then up to two names, then "+N"; every name; and spoken.
pub fn who(access: &[String], me: &str) -> (String, String, String) {
    if access.is_empty() {
        return ("–".into(), "nobody yet".into(), "nobody yet".into());
    }
    let you = !me.is_empty() && access.iter().any(|h| h == me);
    let others: Vec<String> = access.iter().filter(|h| !you || *h != me).cloned().collect();
    let mut shown: Vec<String> = you.then(|| "You".to_string()).into_iter().chain(others.iter().take(2).cloned()).collect();
    if others.len() > 2 {
        let last = shown.pop().unwrap_or_default();
        shown.push(format!("{last} +{}", others.len() - 2));
    }
    let spoken: Vec<String> = you.then(|| "you".to_string()).into_iter().chain(others).collect();
    (shown.join(", "), access.join(", "), and(&spoken))
}

/// "4 min ago", "3 h ago", "2 days ago", and as VoiceOver says them ("3 hours ago").
pub fn ago(then: i64, now: i64) -> (String, String) {
    let s = (now - then).max(0);
    let (n, short, long) = match s {
        0..60 => return ("just now".into(), "just now".into()),
        60..3_600 => (s / 60, "min", "minute"),
        3_600..86_400 => (s / 3_600, "h", "hour"),
        86_400..2_592_000 => (s / 86_400, if s < 172_800 { "day" } else { "days" }, "day"),
        2_592_000..31_536_000 => (s / 2_592_000, "mo", "month"),
        _ => (s / 31_536_000, "yr", "year"),
    };
    (format!("{n} {short} ago"), format!("{n} {long}{} ago", if n == 1 { "" } else { "s" }))
}

/// Its last use, the latest first in its log: a save, a run or a reveal (a store, a reseal or a grant isn't one).
pub fn last_use(s: &pb::Secret) -> Option<(i64, String)> {
    use pb::secret::r#use::Action;
    s.log
        .iter()
        .find(|u| matches!(u.action.as_known(), Some(Action::ACTION_SAVED | Action::ACTION_RUN | Action::ACTION_REVEALED)))
        .map(|u| (u.at.as_option().map_or(0, |t| t.seconds), u.by.as_option().map(|m| m.name.clone()).unwrap_or_default()))
}

pub fn row(s: &pb::Secret, me: &str, now: i64) -> Row {
    let access: Vec<String> = s.access.iter().map(|m| m.name.clone()).collect();
    let (who, everyone, who_spoken) = who(&access, me);
    let (used, used_spoken) = match last_use(s) {
        None => ("never".to_string(), "never used".to_string()),
        Some((at, by)) => {
            let (short, long) = ago(at, now);
            let by_you = by == me;
            match by.is_empty() {
                true => (short, format!("last used {long}")),
                false => (format!("{short} · {}", if by_you { "you" } else { &by }), format!("last used {long} by {}", if by_you { "you" } else { &by })),
            }
        }
    };
    let value = match s.kind.as_known() {
        Some(pb::secret::Kind::KIND_FILE) => Value::File,
        Some(pb::secret::Kind::KIND_VALUE | pb::secret::Kind::KIND_ENV) if !s.machines.is_empty() => Value::Chip,
        _ => Value::NotHere,
    };
    Row { name: s.name.clone(), who, everyone, who_spoken, used, used_spoken, value }
}

/// What a row's value says, for VoiceOver and its words: never the value itself.
fn value_words(row: &Row, chip: &Chip, offline: bool, now: Instant) -> String {
    match (&row.value, &chip.phase) {
        (Value::File, _) => "a file, no reveal".into(),
        (Value::NotHere, _) | (_, Phase::CantShow(_)) => "not on this Mac".into(),
        (_, Phase::Shown { .. }) => format!("shown, hides in {} seconds", chip.phase.left(now)),
        (_, Phase::Asking(_)) => "revealing".into(),
        _ if offline => "hidden, needs a connection".into(),
        (_, Phase::Failed(why) | Phase::Offline(why)) => format!("hidden. {why}"),
        _ => "hidden".into(),
    }
}

/// "GRAFANA_API_KEY, usable by you and loupe, last used 3 hours ago by loupe, hidden"
pub fn spoken(row: &Row, chip: &Chip, offline: bool, now: Instant) -> String {
    format!("{}, usable by {}, {}, {}", row.name, row.who_spoken, row.used_spoken, value_words(row, chip, offline, now))
}

impl ReplyBox {
    /// the vault's rows as the board has them now
    pub(crate) fn vault_rows(&self) -> Vec<Row> {
        let b = self.board.borrow();
        let (me, now) = (b.me(), next_board::unix_now());
        let only = self.vault.as_ref().and_then(|v| v.only.as_deref());
        b.secrets().iter().filter(|s| only.is_none_or(|n| n.eq_ignore_ascii_case(&s.name))).map(|s| row(s, &me, now)).collect()
    }

    /// the panel's rows, read again from now on; `only`: one secret's row (`/secrets get NAME`), which has the keys
    /// at once, so V reveals it and C copies it (MB-1155)
    pub(crate) fn open_vault(&mut self, only: Option<String>, cx: &mut Context<Self>) {
        self.board.borrow().hide_secret(VAULT, None);
        self.board.borrow_mut().reload_secrets();
        self.vault = Some(Panel { keys: only.is_some(), only, ..Panel::new() });
        self.watch_vault(cx);
    }

    /// closed: every value it showed is let go, and the box has its keys back
    pub(crate) fn close_vault(&mut self, cx: &mut Context<Self>) {
        if self.vault.take().is_some() {
            self.board.borrow().hide_secret(VAULT, None);
            self.vim_keys_to_box(cx);
        }
    }

    /// whether the list has the keys
    pub fn vault_keys(&self) -> bool {
        self.vault.as_ref().is_some_and(|v| v.keys)
    }

    /// Tab: the list takes the keys, or gives them back
    pub fn vault_take_keys(&mut self, on: bool, cx: &mut Context<Self>) {
        let n = self.vault_rows().len();
        let Some(v) = self.vault.as_mut() else { return };
        v.keys = on;
        v.sel = v.sel.min(n.saturating_sub(1));
        self.vim_keys_to_box(cx);
        cx.notify();
    }

    /// The picked row's name, if there's one.
    pub fn vault_picked(&self) -> Option<String> {
        let sel = self.vault.as_ref()?.sel;
        self.vault_rows().into_iter().nth(sel).map(|r| r.name)
    }

    /// ↑ ↓: another row picked, the one left hidden again
    pub fn vault_step(&mut self, by: isize, cx: &mut Context<Self>) {
        let rows = self.vault_rows();
        let Some(v) = self.vault.as_mut() else { return };
        if rows.is_empty() {
            return;
        }
        let to = (v.sel as isize + by).clamp(0, rows.len() as isize - 1) as usize;
        if to != v.sel {
            self.board.borrow().hide_secret(VAULT, Some(&rows[v.sel.min(rows.len() - 1)].name));
            v.sel = to;
            self.answer_scroll.scroll_to_item(to);
        }
        cx.notify();
    }

    /// whether reveals are off: core out of reach, or the last read found it so
    fn vault_offline(&self) -> bool {
        let b = self.board.borrow();
        !b.connection().live || matches!(b.secrets_load(), ListLoad::Failed { offline: true, .. })
    }

    /// V, Return, or a click on its value: the picked row's value revealed, or hidden again, as a chip's press does
    pub fn vault_toggle(&mut self, cx: &mut Context<Self>) {
        let Some(row) = self.vault_picked_row() else { return };
        if row.value != Value::Chip || self.vault_offline() {
            return;
        }
        let b = self.board.borrow();
        match b.secret_chip(VAULT, &row.name).phase {
            Phase::Shown { .. } => b.hide_secret(VAULT, Some(&row.name)),
            phase if phase.can_ask() => b.reveal_secret(VAULT, &row.name),
            _ => {}
        }
        drop(b);
        self.watch_vault(cx);
        cx.notify();
    }

    fn vault_picked_row(&self) -> Option<Row> {
        let sel = self.vault.as_ref()?.sel;
        self.vault_rows().into_iter().nth(sel)
    }

    /// C: the picked row's value copied. Shown, at once; hidden, it's asked for and copied as it comes, never drawn.
    pub fn vault_copy(&mut self, cx: &mut Context<Self>) {
        let Some(row) = self.vault_picked_row() else { return };
        if row.value != Value::Chip || self.vault_offline() {
            return;
        }
        let phase = self.board.borrow().secret_chip(VAULT, &row.name).phase;
        match phase {
            Phase::Shown { .. } => self.vault_copied(&row.name, false, cx),
            phase if phase.can_ask() => {
                if let Some(v) = self.vault.as_mut() {
                    v.copy_when_in = Some(row.name.clone());
                }
                self.board.borrow().reveal_secret(VAULT, &row.name);
                // the fixture answers at once
                self.vault_moved(cx);
            }
            Phase::Asking(_) => {
                if let Some(v) = self.vault.as_mut() {
                    v.copy_when_in = Some(row.name.clone());
                }
            }
            _ => {}
        }
        self.watch_vault(cx);
        cx.notify();
    }

    /// The app copies it (concealed); asked for only to copy, it's hidden again once the app has it.
    fn vault_copied(&mut self, name: &str, then_hide: bool, cx: &mut Context<Self>) {
        if let Some(v) = self.vault.as_mut() {
            v.copied = Some((name.to_string(), Instant::now()));
        }
        cx.emit(VaultCopy(name.to_string()));
        if then_hide {
            let (board, name) = (self.board.clone(), name.to_string());
            cx.defer(move |_| board.borrow().hide_secret(VAULT, Some(&name)));
        }
    }

    /// R, or Retry: the vault read again
    pub fn vault_retry(&mut self, cx: &mut Context<Self>) {
        self.board.borrow_mut().reload_secrets();
        self.watch_vault(cx);
        cx.notify();
    }

    /// A key while the panel's open. Tab gives the list the keys (with no list of suggestions open); with them, ↑ ↓ V
    /// C R are its, and any other key without ⌘ or ⌃ gives them back and types. True: it was the panel's.
    pub(crate) fn vault_key(&mut self, e: &gpui::KeyDownEvent, cx: &mut Context<Self>) -> bool {
        if self.vault.is_none() {
            return false;
        }
        let m = &e.keystroke.modifiers;
        if m.platform || m.control || m.function || m.alt {
            return false;
        }
        let key = e.keystroke.key.as_str();
        if key == "tab" && self.shown.is_empty() {
            let on = !self.vault_keys();
            self.vault_take_keys(on, cx);
            return true;
        }
        if !self.vault_keys() || key == "pageup" || key == "pagedown" {
            return false;
        }
        match (key, m.shift) {
            ("up", false) => self.vault_step(-1, cx),
            ("down", false) => self.vault_step(1, cx),
            ("v", false) => self.vault_toggle(cx),
            ("c", false) => self.vault_copy(cx),
            ("r", false) => self.vault_retry(cx),
            _ => {
                self.vault_take_keys(false, cx);
                return false;
            }
        }
        true
    }

    /// Draws again on a timer while something in the panel moves by itself.
    pub(crate) fn watch_vault(&mut self, cx: &mut Context<Self>) {
        let Some(v) = self.vault.as_mut() else { return };
        if v.ticking {
            return;
        }
        v.ticking = true;
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(TICK).await;
                if !matches!(this.update(cx, |v, cx| v.vault_moved(cx)), Ok(true)) {
                    break;
                }
            }
        })
        .detach();
    }

    /// One tick: a value asked for only to copy is copied as it comes; true while anything still moves.
    pub(crate) fn vault_moved(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(v) = self.vault.as_ref() else { return false };
        if let Some(name) = v.copy_when_in.clone() {
            let phase = self.board.borrow().secret_chip(VAULT, &name).phase;
            if !matches!(phase, Phase::Asking(_)) {
                if let Some(v) = self.vault.as_mut() {
                    v.copy_when_in = None;
                }
                // came: copied, then hidden again; refused or failed: the row says why, as a chip does
                if matches!(phase, Phase::Shown { .. }) {
                    self.vault_copied(&name, true, cx);
                }
            }
        }
        let b = self.board.borrow();
        let first_read = b.secrets_read_at().is_none() && b.secrets_load() == ListLoad::Loading;
        let busy = b.secrets_busy();
        drop(b);
        let Some(v) = self.vault.as_mut() else { return false };
        let copied = v.copied.as_ref().is_some_and(|(_, at)| at.elapsed() < secrets::COPIED_FOR);
        let moving = busy || copied || v.copy_when_in.is_some() || (first_read && v.opened.elapsed() < Duration::from_secs(30));
        if !moving {
            v.ticking = false;
        }
        cx.notify();
        moving
    }

    /// "Vault · 12 secrets · only you see this"
    pub(crate) fn vault_title(&self) -> String {
        if let Some(name) = self.vault.as_ref().and_then(|v| v.only.as_deref()) {
            return format!("Vault · {name} · only you see this");
        }
        let n = self.board.borrow().secrets().len();
        match n {
            0 => "Vault · only you see this".into(),
            1 => "Vault · 1 secret · only you see this".into(),
            n => format!("Vault · {n} secrets · only you see this"),
        }
    }

    /// the keys, in the panel's header
    pub(crate) fn vault_hint(&self, long: bool) -> String {
        let keys = if self.vault_keys() {
            "\u{2191}\u{2193} choose \u{00B7} V reveal \u{00B7} C copy \u{00B7} esc"
        } else {
            "\u{21E5} choose \u{00B7} V reveal \u{00B7} C copy"
        };
        if long { format!("{keys} \u{00B7} \u{21DE}\u{21DF} scroll") } else { keys.into() }
    }

    /// the keys as VoiceOver says them
    pub(crate) fn vault_hint_spoken(&self) -> &'static str {
        if self.vault_keys() {
            "Up and Down choose a secret, V reveals it, C copies it, Escape goes back to the reply box"
        } else {
            "Tab chooses a secret, V reveals it, C copies it"
        }
    }

    /// Why the list isn't fresh, and whether it's the failed state (red): failed, or offline and when it's from.
    pub(crate) fn vault_line(&self) -> Option<(String, bool)> {
        let b = self.board.borrow();
        let (load, at, live, none) = (b.secrets_load(), b.secrets_read_at(), b.connection().live, b.secrets().is_empty());
        drop(b);
        let offline = !live || matches!(load, ListLoad::Failed { offline: true, .. });
        let failed = matches!(load, ListLoad::Failed { .. });
        // offline with a list: that list, and when it's from
        if failed && (none || !offline) {
            Some(("Couldn't read the vault.".into(), true))
        } else if offline {
            Some((at.map_or("Offline.".into(), |at| format!("Offline. This list is from {}.", ago(at, next_board::unix_now()).0)), false))
        } else {
            None
        }
    }

    /// Under the header: [`vault_line`](Self::vault_line) with Retry, or nothing.
    pub(crate) fn vault_status(&self, p: &Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (words, red) = self.vault_line()?;
        let color = if red { p.alert } else { p.dim };
        let retry = div()
            .id("reply-vault-retry")
            .relative()
            .flex_none()
            .cursor_pointer()
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(p.accent)
            .child(track(&self.rects, A_VAULT_RETRY))
            .child("Retry R")
            .on_click(cx.listener(|v, _, _, cx| v.vault_retry(cx)));
        Some(
            div()
                .flex()
                .items_center()
                .gap(pt(Space::S))
                .typed(TypeStyle::Caption, p)
                .child(div().text_color(color).child(words))
                .child(retry)
                .into_any_element(),
        )
    }

    /// The rows (the scrolling body's children, one a row, so ↑ ↓ scroll the picked one into view), or what's there
    /// instead: three grey rows while the first read is slow, or that the vault's empty.
    pub(crate) fn vault_body(&self, p: &Palette, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let rows = self.vault_rows();
        let Some(panel) = self.vault.as_ref() else { return vec![] };
        if rows.is_empty() {
            let b = self.board.borrow();
            let (load, at) = (b.secrets_load(), b.secrets_read_at());
            drop(b);
            return match load {
                ListLoad::Loading if at.is_none() => {
                    if panel.opened.elapsed() < secrets::SLOW {
                        return vec![];
                    }
                    (0..3)
                        .map(|i| {
                            let bar = |w: f32| div().flex_none().h(pt(10.)).w(pt(w)).rounded(pt(Radius::CHIP)).bg(alpha(p.text, Fill::HOVER_TARGET));
                            div()
                                .flex()
                                .items_center()
                                .gap(pt(Space::M))
                                .h(pt(ROW))
                                .px(pt(Space::S))
                                .child(bar(140. - i as f32 * 20.))
                                .child(div().flex_1())
                                .child(bar(WHO_W - 40.))
                                .child(bar(USED_W - 40.))
                                .child(bar(VALUE_W - 50.))
                                .into_any_element()
                        })
                        .collect()
                }
                ListLoad::Loaded => vec![
                    div()
                        .py(pt(Space::XS))
                        .typed(TypeStyle::Caption, p)
                        .text_color(p.dim)
                        .child(match &panel.only {
                            Some(name) => format!("No secret called {name}. /secrets list shows yours."),
                            None => "No secrets yet. Add one with /secrets add.".into(),
                        })
                        .into_any_element(),
                ],
                _ => vec![],
            };
        }
        let offline = self.vault_offline();
        let now = Instant::now();
        let b = self.board.borrow();
        let chips: Vec<Chip> = rows.iter().map(|r| b.secret_chip(VAULT, &r.name)).collect();
        drop(b);
        let sel = panel.sel.min(rows.len() - 1);
        let pick = alpha(if panel.keys { p.accent } else { p.highlight }, Fill::CHIP);
        let copied = panel.copied.clone().filter(|(_, at)| at.elapsed() < secrets::COPIED_FOR).map(|(n, _)| n);
        let hidden_copy = panel.copy_when_in.clone();
        rows.iter()
            .zip(chips)
            .enumerate()
            .map(|(ix, (r, chip))| {
                // asked for only to copy: its value is never drawn
                let drawn = matches!(chip.phase, Phase::Shown { .. }) && hidden_copy.as_deref() != Some(r.name.as_str());
                let value = self.vault_value(ix, r, &chip, drawn, offline, copied.as_deref() == Some(r.name.as_str()), p, now, cx);
                let line = div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_x(pt(Space::M))
                    .gap_y(pt(2.))
                    // the name in the code face, never cut: at a large text size the rest goes under it
                    .child(
                        div()
                            .flex_grow()
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .mono(TypeStyle::Callout)
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(p.text)
                            .child(r.name.clone()),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_x(pt(Space::M))
                            .gap_y(pt(2.))
                            .typed(TypeStyle::Caption, p)
                            .text_color(p.dim)
                            .child(div().id(("reply-vault-who", ix)).w(pt(WHO_W)).truncate().child(r.who.clone()).tooltip(next_ui::tip(r.everyone.clone())))
                            .child(div().w(pt(USED_W)).whitespace_nowrap().child(r.used.clone()))
                            .child(value),
                    );
                let shown = match &chip.phase {
                    Phase::Shown { value, .. } if drawn => Some(value.clone()),
                    _ => None,
                };
                div()
                    .id(("reply-vault-row", ix))
                    .relative()
                    .flex()
                    .flex_col()
                    // as tall as it is (a revealed one, two lines), never squeezed to fit the panel's height
                    .flex_shrink_0()
                    .justify_center()
                    .gap(pt(Space::XS))
                    .min_h(pt(ROW))
                    .px(pt(Space::S))
                    .py(pt(3.))
                    .rounded(pt(Radius::CONTROL))
                    .when(ix == sel, |d| d.bg(pick))
                    .when(ix != sel, |d| d.hover(|d| d.bg(alpha(p.text, Fill::HOVER_TARGET))))
                    .child(track(&self.rects, A_VAULT0 + 2 * ix as u64))
                    .on_click(cx.listener(move |v, _, _, cx| {
                        if let Some(panel) = v.vault.as_ref()
                            && panel.sel != ix
                        {
                            v.vault_step(ix as isize - panel.sel as isize, cx);
                        }
                        v.vault_take_keys(true, cx);
                    }))
                    .child(line)
                    // revealed: the value under it, in the code face, whole
                    .children(shown.map(|value| div().w_full().mono(TypeStyle::Callout).text_color(p.text).child(value)))
                    .into_any_element()
            })
            .collect()
    }

    /// A row's value: its chip's look (a lock and still dots, the light passing while it's asked for), its countdown
    /// once shown, why not, or Copied for a moment.
    #[allow(clippy::too_many_arguments)]
    fn vault_value(
        &self,
        ix: usize,
        r: &Row,
        chip: &Chip,
        drawn: bool,
        offline: bool,
        copied: bool,
        p: &Palette,
        now: Instant,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let cell =
            div().id(("reply-vault-value", ix)).flex().flex_none().w(pt(VALUE_W)).items_center().gap(pt(6.)).typed(TypeStyle::Caption, p).text_color(p.dim);
        if copied {
            return cell
                .text_color(p.done)
                .font_weight(FontWeight::SEMIBOLD)
                .child(icon("checkmark").size(TypeStyle::Caption.size()).weight(FontWeight::SEMIBOLD).color(p.done))
                .child("Copied")
                .into_any_element();
        }
        let press = |cell: gpui::Stateful<gpui::Div>| {
            cell.cursor_pointer().on_click(cx.listener(move |v, _, _, cx| {
                cx.stop_propagation();
                if let Some(panel) = v.vault.as_ref()
                    && panel.sel != ix
                {
                    v.vault_step(ix as isize - panel.sel as isize, cx);
                }
                v.vault_toggle(cx);
            }))
        };
        match (&r.value, &chip.phase) {
            (Value::File, _) => cell.child(words("file")).into_any_element(),
            (Value::NotHere, _) => cell.child(words("Not on this Mac")).into_any_element(),
            (_, Phase::CantShow(why)) => cell.child(words("Not on this Mac")).tooltip(next_ui::tip(why.clone())).into_any_element(),
            _ if offline => cell.child(words("Needs a connection")).into_any_element(),
            (_, Phase::Shown { .. }) if drawn => press(cell)
                .child(icon("eye.slash").size(TypeStyle::Caption.size()).weight(FontWeight::SEMIBOLD).color(p.dim))
                .child(div().text_color(p.faint).child(format!("Hides in {} s", chip.phase.left(now))))
                .into_any_element(),
            (_, phase @ (Phase::Failed(why) | Phase::Offline(why))) => {
                let (tint, symbol) = next_posts::secret::look(phase, p);
                press(cell)
                    .child(icon(symbol).size(TypeStyle::Caption.size()).weight(FontWeight::SEMIBOLD).color(tint))
                    .child(div().font_weight(FontWeight::SEMIBOLD).text_color(p.accent).child("Retry"))
                    .tooltip(next_ui::tip(why.clone()))
                    .into_any_element()
            }
            (_, phase) => {
                let asking = match phase {
                    Phase::Asking(since) if phase.slow(now) => Some(now.saturating_duration_since(*since).as_secs_f64()),
                    _ => None,
                };
                let quiet = !matches!(phase, Phase::Asking(_));
                press(cell)
                    .child(
                        div()
                            .flex()
                            .flex_none()
                            .items_center()
                            .gap(pt(6.))
                            .px(pt(9.))
                            .py(px(2.))
                            .rounded(pt(16.))
                            .bg(alpha(p.warm, if quiet { 0.08 } else { 0.12 }))
                            .border_1()
                            .border_color(alpha(p.warm, 0.3))
                            .child(icon("lock.fill").size(TypeStyle::Caption.size()).weight(FontWeight::SEMIBOLD).color(p.warm))
                            .child(next_posts::secret::dots(p.warm, asking)),
                    )
                    .into_any_element()
            }
        }
    }

    /// The list for VoiceOver: each row as it reads ("NAME, usable by you and loupe, last used 3 hours ago, hidden"),
    /// pressed to reveal or hide; the picked one with its Copy; Retry where the read failed.
    pub(crate) fn vault_nodes(&self, bounds: &dyn Fn(&mut Node, u64), add: &mut dyn FnMut(u64, Node)) -> Vec<NodeId> {
        let Some(panel) = self.vault.as_ref() else { return vec![] };
        let offline = self.vault_offline();
        let now = Instant::now();
        let mut kids = vec![];
        let rows = self.vault_rows();
        let (load, at) = {
            let b = self.board.borrow();
            (b.secrets_load(), b.secrets_read_at())
        };
        let line = self.vault_line().map(|(w, _)| w).or_else(|| {
            rows.is_empty().then(|| match load {
                ListLoad::Loading if at.is_none() => "Reading the vault…".into(),
                _ => "No secrets yet. Add one with /secrets add.".into(),
            })
        });
        if let Some(words) = line {
            let mut n = Node::new(Role::Label);
            n.set_label(words);
            bounds(&mut n, A_VAULT_LINE);
            add(A_VAULT_LINE, n);
            kids.push(NodeId(A_VAULT_LINE));
        }
        if self.vault_line().is_some() {
            let mut n = Node::new(Role::Button);
            n.set_label("Retry reading the vault");
            n.add_action(A11yAction::Click);
            bounds(&mut n, A_VAULT_RETRY);
            add(A_VAULT_RETRY, n);
            kids.push(NodeId(A_VAULT_RETRY));
        }
        let mut items = vec![];
        for (ix, r) in rows.iter().enumerate() {
            let id = A_VAULT0 + 2 * ix as u64;
            if id + 1 >= A_VAULT_END {
                break;
            }
            let chip = self.board.borrow().secret_chip(VAULT, &r.name);
            let mut n = Node::new(Role::ListBoxOption);
            n.set_label(spoken(r, &chip, offline, now));
            n.set_selected(ix == panel.sel);
            if r.value == Value::Chip && !offline {
                n.add_action(A11yAction::Click);
            }
            if ix == panel.sel && r.value == Value::Chip && !offline {
                let mut c = Node::new(Role::Button);
                c.set_label(format!("Copy {}", r.name));
                c.add_action(A11yAction::Click);
                bounds(&mut c, id);
                add(id + 1, c);
                n.set_children(vec![NodeId(id + 1)]);
            }
            bounds(&mut n, id);
            add(id, n);
            items.push(NodeId(id));
        }
        let mut list = Node::new(Role::ListBox);
        list.set_label(self.vault_title());
        list.set_children(items);
        bounds(&mut list, A_VAULT);
        add(A_VAULT, list);
        kids.push(NodeId(A_VAULT));
        kids
    }

    /// VoiceOver's press on one of the list's nodes. False: not one of them.
    pub(crate) fn vault_act(&mut self, id: u64, cx: &mut Context<Self>) -> bool {
        if id == A_VAULT_RETRY {
            self.vault_retry(cx);
            return true;
        }
        if !(A_VAULT0..A_VAULT_END).contains(&id) || self.vault.is_none() {
            return false;
        }
        let ix = ((id - A_VAULT0) / 2) as usize;
        let sel = self.vault.as_ref().map_or(0, |v| v.sel);
        if ix != sel {
            self.vault_step(ix as isize - sel as isize, cx);
        }
        if (id - A_VAULT0) % 2 == 1 {
            self.vault_copy(cx)
        } else {
            self.vault_toggle(cx)
        }
        true
    }
}

fn words(w: &str) -> gpui::Div {
    div().truncate().child(SharedString::from(w.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn who_says_you_first_then_two_names_then_how_many_more() {
        assert_eq!(who(&names(&["james"]), "james").0, "You");
        assert_eq!(who(&names(&["velocity", "james"]), "james").0, "You, velocity");
        assert_eq!(
            who(&names(&["james", "loupe", "airlane", "dd-files", "shipwright"]), "james"),
            (
                "You, loupe, airlane +2".to_string(),
                "james, loupe, airlane, dd-files, shipwright".to_string(),
                "you, loupe, airlane, dd-files and shipwright".to_string()
            )
        );
        assert_eq!(who(&names(&["velocity", "airlane"]), "james").0, "velocity, airlane", "not on it: no You");
        assert_eq!(who(&names(&["a", "b", "c"]), "james").0, "a, b +1");
        assert_eq!(who(&[], "james").0, "–");
    }

    #[test]
    fn ago_is_short_on_the_row_and_whole_for_voiceover() {
        let now = 1_000_000;
        assert_eq!(ago(now - 20, now).0, "just now");
        assert_eq!(ago(now - 4 * 60, now), ("4 min ago".to_string(), "4 minutes ago".to_string()));
        assert_eq!(ago(now - 3 * 3_600 - 59, now), ("3 h ago".to_string(), "3 hours ago".to_string()));
        assert_eq!(ago(now - 86_400, now), ("1 day ago".to_string(), "1 day ago".to_string()));
        assert_eq!(ago(now - 3 * 86_400, now).0, "3 days ago");
        assert_eq!(ago(now + 50, now).0, "just now", "a clock a little ahead");
    }

    #[test]
    fn a_rows_words_come_from_listsecrets_never_a_value() {
        let now = next_board::unix_now();
        let vault = next_board::fixture_secrets();
        let rows: Vec<Row> = vault.iter().map(|s| row(s, "james", now)).collect();
        assert_eq!(rows[0].name, "GRAFANA_API_KEY");
        assert_eq!(rows[0].who, "velocity, vel29-trace", "james isn't on its list");
        assert!(rows[0].used.ends_with(" ago · velocity"), "{}", rows[0].used);
        assert_eq!(rows[0].value, Value::Chip);
        assert!(rows[1].used.ends_with(" ago · airlane"), "a save is a use: {}", rows[1].used);
        assert_eq!((rows[2].used.as_str(), rows[2].used_spoken.as_str()), ("never", "never used"), "no log");
        assert_eq!((rows[2].value.clone(), rows[3].value.clone()), (Value::File, Value::NotHere), "a file; no version ready");
        let saved = vault[1].log[0].at.as_option().unwrap().seconds;
        assert_eq!(last_use(&vault[1]), Some((saved, "airlane".to_string())), "a save is a use");
        let chip = Chip::default();
        assert_eq!(
            spoken(&rows[0], &chip, false, Instant::now()),
            format!("GRAFANA_API_KEY, usable by velocity and vel29-trace, {}, hidden", rows[0].used_spoken)
        );
        assert!(spoken(&rows[0], &chip, true, Instant::now()).ends_with("hidden, needs a connection"));
        let shown = Chip { phase: Phase::Shown { value: "glc_live".into(), at: Instant::now() }, copied: false };
        assert!(!spoken(&rows[0], &shown, false, Instant::now()).contains("glc_live"), "never the value");
        assert!(spoken(&rows[2], &chip, false, Instant::now()).ends_with("a file, no reveal"));
        assert!(spoken(&rows[3], &chip, false, Instant::now()).ends_with("not on this Mac"));
    }

    #[test]
    fn the_fixtures_vault_has_forty_rows_in_every_state() {
        let now = next_board::unix_now();
        let rows: Vec<Row> = next_board::fixture_vault(40).iter().map(|s| row(s, "james", now)).collect();
        assert_eq!(rows.len(), 40);
        assert!(rows.iter().any(|r| r.who.contains(" +")), "someone's list is long");
        assert!(rows.iter().filter(|r| r.used == "never").count() >= 5);
        assert!(rows.iter().any(|r| r.value == Value::File) && rows.iter().any(|r| r.value == Value::NotHere));
        assert!(rows.iter().filter(|r| r.value == Value::Chip).count() > 30);
    }
}
