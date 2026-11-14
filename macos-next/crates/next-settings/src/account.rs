//! VEL-105 step 2 (dd-notify): Settings › Account's buttons, as the Swift app's Account & devices page has them
//! (SettingsPageContent.swift's BoardSection, PairDeviceRow and SignOutSection; TrustedDevices.swift's DevicesSection;
//! SignedInApps.swift):
//!
//! - **Pair a Device…** under Board: a sheet over the page (PairDeviceView, the Mac's sheet): what to do on the new
//!   device, the code as a QR, until when it works, Copy Link (⌘C) and Done (Return, Esc); New Code once it's expired.
//! - **Devices:** under a device waiting, Let in (the owner's check, then this Mac signs its join); under any other,
//!   Remove… asking first, in Swift's words (which devices leave with it, what happens to its sign-in), its yes
//!   "Remove" or "Remove and Sign Out". The section's footer is Swift's.
//! - **Apps signed in as you:** Sign Out under each but this one, at once (Swift's button).
//! - **Sign Out of This Mac…**, last, asking first: Next forgets its token and asks to sign in again.
//!
//! The questions and the sheet are modal, as Swift's dialogs: Return says yes, Esc cancels, nothing under them acts.
//! The board does the writes (next-board's account.rs); one it won't send says why under the page's devices.

use gpui::{AnyElement, ClipboardItem, Context, FontWeight, IntoElement, div, prelude::*, px, rems};
use next_actions::Stroke;
use next_board::account::{self as acc, Pairing};
use next_board::approvals::{device_name, is_in, is_waiting};
use next_board::{Device, pb};
use next_theme::Palette;
use next_theme::tokens::{TypeStyle, Typed};
use next_ui::accesskit::{Action as A11yAction, Node, NodeId, Role};
use next_ui::track;

use crate::pages::Page;
use crate::rows::{ButtonRole, Data, Kind, Row, Tone};
use crate::{SettingsView, bounds, tint};

/// the question, its Cancel and its yes
pub const A_ACC_ASK: u64 = 150_460;
pub const A_ACC_NO: u64 = 150_461;
pub const A_ACC_YES: u64 = 150_462;
/// Pair a Device's sheet, its Copy Link, Done, New Code and the link
pub const A_PAIR: u64 = 150_470;
pub const A_PAIR_COPY: u64 = 150_471;
pub const A_PAIR_DONE: u64 = 150_472;
pub const A_PAIR_NEW: u64 = 150_473;
pub const A_PAIR_LINK: u64 = 150_474;

/// the rows' ids: Pair a Device…, Let in and Remove… under a device (by its id), Sign Out under an app (by its id),
/// Sign Out of This Mac…, and the line a write that wasn't sent leaves
pub const PAIR: &str = "account.pair";
pub const LET_IN: &str = "account.letin.";
pub const REMOVE: &str = "account.remove.";
pub const SIGN_OUT_APP: &str = "account.signout.";
pub const SIGN_OUT: &str = "account.sign-out";
/// your picture's Choose Photo… (Change Photo…) and Remove
pub const PHOTO: &str = "account.photo";
pub const PHOTO_REMOVE: &str = "account.photo.remove";

/// What the page has up, kept while the board is read again (Data's `account`).
#[derive(Clone, Debug, Default)]
pub struct Here {
    /// the question that's up
    pub asking: Option<Ask>,
    /// Pair a Device's sheet is up
    pub pairing: bool,
    /// its link was copied (Copy Link says Copied)
    pub copied: bool,
    /// under Devices: a write the board wouldn't send, in its words
    pub line: Option<String>,
}

/// A question the page asks before a write (Swift's confirmationDialogs).
#[derive(Clone, Debug, PartialEq)]
pub enum Ask {
    /// Remove a device, by its id: its question, its yes and what it does
    Remove { id: String, title: String, yes: &'static str, words: String },
    SignOut,
}

impl Ask {
    pub fn title(&self) -> String {
        match self {
            Ask::Remove { title, .. } => title.clone(),
            Ask::SignOut => acc::SIGN_OUT_ASK.into(),
        }
    }

    pub fn why(&self) -> String {
        match self {
            Ask::Remove { words, .. } => words.clone(),
            Ask::SignOut => acc::SIGN_OUT_WORDS.into(),
        }
    }

    pub fn yes(&self) -> String {
        match self {
            Ask::Remove { yes, .. } => yes.to_string(),
            Ask::SignOut => acc::SIGN_OUT_YES.into(),
        }
    }
}

/// This Mac is in: it can let others in.
fn this_is_in(devices: &[Device]) -> bool {
    devices.iter().any(|d| d.current && is_in(d))
}

/// The Devices section's footer (DevicesSection.footer).
pub fn devices_footer(devices: &[Device]) -> String {
    if this_is_in(devices) {
        return "A device you let in can open terminals on all your machines, with no prompt for each one. Remove takes a device, and any it let in, out everywhere within a minute.".into();
    }
    if let Some(from) = devices.iter().find(|d| is_in(d) && !d.current) {
        return format!("This device is waiting: let it in from {} (Settings › Account & devices).", device_name(from));
    }
    let fp = devices.iter().find(|d| d.current).map(|d| next_board::approvals::plain(&d.fingerprint)).unwrap_or_else(|| "…".into());
    format!(
        "None of your devices is in yet. Make this one the first: run `pointman init` at a machine's own terminal and check its fingerprint, {fp}, there. Then let your others in from here."
    )
}

/// Under your card: Choose Photo… (Change Photo… with one) and Remove with one, then the section's footer
/// (ProfilePictureSection).
pub fn photo_buttons(data: &Data, out: &mut Vec<Row>) {
    let has = data.profile.as_ref().is_some_and(|m| m.avatar_url.as_deref().is_some_and(|u| !u.is_empty()));
    out.push(Row::stop(PHOTO, Kind::Button { title: acc::photo_button(has).into(), role: ButtonRole::Plain, enabled: true }));
    if has {
        out.push(Row::stop(PHOTO_REMOVE, Kind::Button { title: "Remove".into(), role: ButtonRole::Destructive, enabled: true }));
    }
    out.push(Row::note(acc::PHOTO_FOOTER));
}

/// The buttons under a device's row on the Account page: Let in while it waits (and this Mac is in), Remove… for any
/// but this one.
pub fn device_buttons(d: &Device, devices: &[Device], out: &mut Vec<Row>) {
    if this_is_in(devices) && is_waiting(d) {
        out.push(Row::stop(format!("{LET_IN}{}", d.id), Kind::Button { title: "Let in".into(), role: ButtonRole::Primary, enabled: true }));
    }
    if !d.current {
        out.push(Row::stop(format!("{REMOVE}{}", d.id), Kind::Button { title: "Remove…".into(), role: ButtonRole::Destructive, enabled: true }));
    }
}

/// Sign Out under an app signed in as you, but this one.
pub fn app_button(a: &pb::App, out: &mut Vec<Row>) {
    if !a.current {
        out.push(Row::stop(format!("{SIGN_OUT_APP}{}", a.id), Kind::Button { title: acc::SIGN_OUT_APP.into(), role: ButtonRole::Plain, enabled: true }));
    }
}

/// The page's end: a write's line, then Sign Out of This Mac…, while it's signed in to a board.
pub fn foot(data: &Data, out: &mut Vec<Row>) {
    if let Some(l) = &data.account.line {
        out.push(Row { id: None, kind: Kind::Info { title: l.clone(), lines: vec![], badge: Some(("Not sent".into(), Tone::Alert)), mono: false } });
    }
    if !data.connection.board.is_empty() {
        out.push(Row::section(""));
        out.push(Row::stop(SIGN_OUT, Kind::Button { title: acc::SIGN_OUT_HERE.into(), role: ButtonRole::Destructive, enabled: true }));
    }
}

/// "20:41" in this Mac's time zone (`offset`: its seconds east).
fn hm(secs: i64, offset: i64) -> String {
    let s = (secs + offset).rem_euclid(86_400);
    format!("{:02}:{:02}", s / 3600, s % 3600 / 60)
}

/// The QR code's modules for `link` (qrcodegen, medium error correction), row by row; None: too long for one.
pub fn qr(link: &str) -> Option<Vec<Vec<bool>>> {
    let code = qrcodegen::QrCode::encode_text(link, qrcodegen::QrCodeEcc::Medium).ok()?;
    let n = code.size();
    Some((0..n).map(|y| (0..n).map(|x| code.get_module(x, y)).collect()).collect())
}

impl SettingsView {
    /// Shown a page from another: nothing of Account's stays up; arriving on it reads your devices and apps again.
    pub(crate) fn account_show(&mut self, page: Page) {
        self.data.account = Here::default();
        if page == Page::Account {
            self.board.borrow_mut().reload_devices();
        }
    }

    fn account_refresh(&mut self, cx: &mut Context<Self>) {
        self.read_board();
        self.rebuild(false);
        self.reveal();
        cx.notify();
    }

    /// What a write the board wouldn't send left: its words under Devices.
    fn account_done(&mut self, r: Result<(), String>, cx: &mut Context<Self>) {
        self.data.account.line = r.err();
        self.account_refresh(cx);
    }

    /// Return (or a click) on a row of the Account page: false, not one of its own.
    /// Pair a Device's sheet is up (tests, and a launch's `open_then`)
    pub fn pair_sheet_open(&self) -> bool {
        self.data.account.pairing
    }

    pub(crate) fn account_activate(&mut self, id: &str, cx: &mut Context<Self>) -> bool {
        if self.page != Page::Account {
            return false;
        }
        if id == PHOTO {
            // a picture from a file, as the Mac's fileImporter picks one
            let picked = cx.prompt_for_paths(gpui::PathPromptOptions { files: true, directories: false, multiple: false, prompt: None });
            cx.spawn(async move |this, cx| {
                if let Ok(Ok(Some(paths))) = picked.await
                    && let Some(path) = paths.into_iter().next()
                {
                    let _ = this.update(cx, |v, cx| {
                        let r = v.board.borrow_mut().set_avatar(&path);
                        v.account_done(r, cx);
                    });
                }
            })
            .detach();
            return true;
        }
        if id == PHOTO_REMOVE {
            let r = self.board.borrow_mut().remove_avatar();
            self.account_done(r, cx);
            return true;
        }
        if id == PAIR {
            let r = self.board.borrow_mut().make_pairing();
            self.data.account.pairing = r.is_ok();
            self.data.account.copied = false;
            self.account_done(r, cx);
            return true;
        }
        if let Some(d) = id.strip_prefix(LET_IN) {
            let r = self.board.borrow_mut().let_in_device(d);
            self.account_done(r, cx);
            return true;
        }
        if let Some(d) = id.strip_prefix(REMOVE) {
            let devices = self.data.devices.clone();
            if let Some(dev) = devices.iter().find(|x| x.id == d) {
                self.data.account.asking =
                    Some(Ask::Remove { id: d.to_string(), title: acc::remove_ask(dev), yes: acc::remove_title(dev, &devices), words: acc::removing(dev, &devices) });
                cx.notify();
            }
            return true;
        }
        if let Some(a) = id.strip_prefix(SIGN_OUT_APP) {
            let r = self.board.borrow_mut().sign_out_app(a);
            self.account_done(r, cx);
            return true;
        }
        if id == SIGN_OUT {
            self.data.account.asking = Some(Ask::SignOut);
            cx.notify();
            return true;
        }
        false
    }

    pub fn account_cancel(&mut self, cx: &mut Context<Self>) {
        self.data.account.asking = None;
        cx.notify();
    }

    /// The question's yes: the write goes to the board.
    pub fn account_confirm(&mut self, cx: &mut Context<Self>) {
        let Some(ask) = self.data.account.asking.take() else { return };
        let r = match &ask {
            Ask::Remove { id, .. } => self.board.borrow_mut().remove_device(id),
            Ask::SignOut => self.board.borrow_mut().sign_out_here(),
        };
        self.account_done(r, cx);
    }

    /// Pair a Device's sheet put away.
    pub fn pair_done(&mut self, cx: &mut Context<Self>) {
        self.data.account.pairing = false;
        self.data.account.copied = false;
        cx.notify();
    }

    /// Its link on the clipboard (Copy Link).
    pub fn pair_copy(&mut self, cx: &mut Context<Self>) {
        if let Some(Ok(p)) = self.board.borrow().pairing() {
            cx.write_to_clipboard(ClipboardItem::new_string(p.link));
            self.data.account.copied = true;
        }
        cx.notify();
    }

    /// A new code, once the one shown has expired.
    pub fn pair_again(&mut self, cx: &mut Context<Self>) {
        let r = self.board.borrow_mut().make_pairing();
        self.data.account.copied = false;
        self.account_done(r, cx);
    }

    /// A press while the question or the sheet is up (modal: Some(true) whatever it is). None: the page's keys.
    pub(crate) fn account_key(&mut self, s: &Stroke, cx: &mut Context<Self>) -> Option<bool> {
        let plain = s.mods == 0;
        if self.data.account.asking.is_some() {
            match s.key.as_str() {
                "enter" if plain => self.account_confirm(cx),
                "escape" if plain => self.account_cancel(cx),
                _ => {}
            }
            return Some(true);
        }
        if self.data.account.pairing {
            match s.key.as_str() {
                "enter" | "escape" if plain => self.pair_done(cx),
                "c" if s.is_command() => self.pair_copy(cx),
                "n" if s.is_command() => self.pair_again(cx),
                _ => {}
            }
            return Some(true);
        }
        None
    }

    pub(crate) fn account_hints(&self) -> Option<Vec<(&'static str, &'static str)>> {
        if let Some(ask) = &self.data.account.asking {
            let yes = match ask {
                Ask::Remove { .. } => "remove",
                Ask::SignOut => "sign out",
            };
            return Some(vec![("Return", yes), ("Esc", "cancel")]);
        }
        if self.data.account.pairing {
            return Some(vec![("⌘C", "copy the link"), ("⌘N", "new code"), ("Return", "done")]);
        }
        None
    }

    /// The question over the page (Swift's dialog), or Pair a Device's sheet.
    pub(crate) fn account_overlay(&self, p: &Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let card = if let Some(ask) = &self.data.account.asking {
            let why = ask.why();
            div()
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
                .child(track(&self.rects, A_ACC_ASK))
                .child(div().font_weight(FontWeight::BOLD).child(ask.title()))
                .when(!why.is_empty(), |d| d.child(div().typed(TypeStyle::Subheadline, p).text_color(p.dim).child(why)))
                .child(
                    div()
                        .flex()
                        .justify_end()
                        .gap_2()
                        .pt_2()
                        .child(self.pill("account-ask-no", A_ACC_NO, "Cancel".into(), false, p).on_click(cx.listener(|v, _, _, cx| v.account_cancel(cx))))
                        .child(self.pill("account-ask-yes", A_ACC_YES, ask.yes(), true, p).on_click(cx.listener(|v, _, _, cx| v.account_confirm(cx)))),
                )
        } else if self.data.account.pairing {
            self.pair_card(p, cx)
        } else {
            return None;
        };
        Some(
            div()
                .id("account-overlay")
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

    /// A button of the question or the sheet: the default filled (an alert's red for a question that takes something
    /// away), the other plain.
    fn pill(&self, id: &'static str, a: u64, words: String, default: bool, p: &Palette) -> gpui::Stateful<gpui::Div> {
        let alert = default && self.data.account.asking.is_some();
        div()
            .id(id)
            .relative()
            .px_3()
            .py_1()
            .rounded_md()
            .cursor_pointer()
            .typed(TypeStyle::Subheadline, p)
            .font_weight(if default { FontWeight::SEMIBOLD } else { FontWeight::NORMAL })
            .bg(if alert { p.alert } else if default { p.accent } else { p.edge })
            .text_color(if alert { p.alert_ink } else if default { p.ink } else { p.text })
            .child(track(&self.rects, a))
            .child(words)
    }

    /// Pair a Device's sheet (PairDeviceView): what to do, the QR on white, until when it works, the link, Copy Link
    /// and Done; while it's made, "Making a code…"; core's refusal in its words; expired, New Code.
    fn pair_card(&self, p: &Palette, cx: &mut Context<Self>) -> gpui::Div {
        let made = self.board.borrow().pairing();
        let now = next_board::unix_now() as f64;
        let offset = self.data.awake.offset;
        let mut card = div()
            .relative()
            .w(rems(30.))
            .p_4()
            .flex()
            .flex_col()
            .items_center()
            .gap_3()
            .rounded_lg()
            .border_1()
            .border_color(p.edge)
            .bg(p.top)
            .shadow_lg()
            .child(track(&self.rects, A_PAIR))
            .child(div().font_weight(FontWeight::BOLD).child("Pair a Device"))
            .child(div().typed(TypeStyle::Subheadline, p).text_color(p.dim).child(acc::PAIR_WORDS));
        let mut buttons = div().flex().justify_end().gap_2().pt_2().w_full();
        match made {
            None => card = card.child(div().typed(TypeStyle::Subheadline, p).text_color(p.dim).child("Making a code…")),
            Some(Err(why)) => card = card.child(div().typed(TypeStyle::Subheadline, p).text_color(p.alert).child(format!("{}: {why}", acc::PAIR_REFUSED))),
            Some(Ok(code)) => {
                card = card.child(qr_view(&code, p));
                match code.left(now) {
                    Some(_) => {
                        card = card
                            .child(div().typed(TypeStyle::Subheadline, p).text_color(p.dim).child(format!("Works until {}", hm(code.expires as i64, offset))))
                            .child(div().relative().max_w_full().typed(TypeStyle::Caption, p).text_color(p.dim).child(track(&self.rects, A_PAIR_LINK)).child(code.link.clone()));
                        let words = if self.data.account.copied { "Copied" } else { "Copy Link" };
                        buttons = buttons.child(self.pill("pair-copy", A_PAIR_COPY, words.into(), false, p).on_click(cx.listener(|v, _, _, cx| v.pair_copy(cx))));
                    }
                    None => {
                        card = card.child(div().typed(TypeStyle::Subheadline, p).text_color(p.alert).child(acc::PAIR_EXPIRED));
                        buttons = buttons.child(self.pill("pair-new", A_PAIR_NEW, "New Code".into(), false, p).on_click(cx.listener(|v, _, _, cx| v.pair_again(cx))));
                    }
                }
            }
        }
        buttons = buttons.child(self.pill("pair-done", A_PAIR_DONE, "Done".into(), true, p).on_click(cx.listener(|v, _, _, cx| v.pair_done(cx))));
        card.child(buttons)
    }

    /// The question's or the sheet's nodes over the page's; the default button has the focus.
    pub(crate) fn account_fragment(
        &self,
        nodes: &mut Vec<(NodeId, Node)>,
        kids: &mut Vec<NodeId>,
        focus: &mut Option<NodeId>,
        rects: &std::collections::HashMap<u64, gpui::Bounds<gpui::Pixels>>,
    ) {
        let mut push = |id: u64, mut n: Node| {
            bounds(&mut n, rects, id);
            nodes.push((NodeId(id), n));
        };
        let button = |words: String| {
            let mut b = Node::new(Role::Button);
            b.set_label(words);
            b.add_action(A11yAction::Click);
            b
        };
        if let Some(ask) = &self.data.account.asking {
            push(A_ACC_NO, button("Cancel".into()));
            push(A_ACC_YES, button(ask.yes()));
            let mut dialog = Node::new(Role::Dialog);
            dialog.set_label(ask.title());
            dialog.set_description(ask.why());
            dialog.set_children(vec![NodeId(A_ACC_NO), NodeId(A_ACC_YES)]);
            push(A_ACC_ASK, dialog);
            kids.push(NodeId(A_ACC_ASK));
            *focus = Some(NodeId(A_ACC_YES));
            return;
        }
        if !self.data.account.pairing {
            return;
        }
        let mut ids = vec![];
        if let Some(Ok(code)) = self.board.borrow().pairing() {
            if code.left(next_board::unix_now() as f64).is_some() {
                let mut link = Node::new(Role::Label);
                link.set_label(format!("Pairing link: {}", code.link));
                push(A_PAIR_LINK, link);
                ids.push(NodeId(A_PAIR_LINK));
                push(A_PAIR_COPY, button(if self.data.account.copied { "Copied" } else { "Copy Link" }.into()));
                ids.push(NodeId(A_PAIR_COPY));
            } else {
                push(A_PAIR_NEW, button("New Code".into()));
                ids.push(NodeId(A_PAIR_NEW));
            }
        }
        push(A_PAIR_DONE, button("Done".into()));
        ids.push(NodeId(A_PAIR_DONE));
        let mut sheet = Node::new(Role::Dialog);
        sheet.set_label("Pair a Device");
        sheet.set_description(acc::PAIR_WORDS);
        sheet.set_children(ids);
        push(A_PAIR, sheet);
        kids.push(NodeId(A_PAIR));
        *focus = Some(NodeId(A_PAIR_DONE));
    }

    /// A click from the tree: the question's or the sheet's buttons (modal: nothing under them acts). None: not theirs.
    pub(crate) fn account_act(&mut self, id: u64, action: A11yAction, cx: &mut Context<Self>) -> Option<bool> {
        if self.data.account.asking.is_none() && !self.data.account.pairing {
            return None;
        }
        if action != A11yAction::Click {
            return Some(false);
        }
        match id {
            A_ACC_NO => self.account_cancel(cx),
            A_ACC_YES => self.account_confirm(cx),
            A_PAIR_COPY => self.pair_copy(cx),
            A_PAIR_NEW => self.pair_again(cx),
            A_PAIR_DONE => self.pair_done(cx),
            _ => return Some(false),
        }
        Some(true)
    }
}

/// The QR on white with its quiet zone (four modules), each dark module a black square, at Swift's 380 points on the
/// Mac; the link as words when it won't fit one code.
fn qr_view(code: &Pairing, p: &Palette) -> AnyElement {
    const SIZE: f32 = 380.;
    let Some(modules) = qr(&code.link) else {
        return div().typed(TypeStyle::Caption, p).text_color(p.dim).child(code.link.clone()).into_any_element();
    };
    let n = modules.len() as f32 + 8.;
    div()
        .size(px(SIZE))
        .bg(gpui::white())
        .rounded_md()
        .child(
            gpui::canvas(
                |_, _, _| {},
                move |b, _, window, _| {
                    let cell = b.size.width / n;
                    for (y, row) in modules.iter().enumerate() {
                        for (x, on) in row.iter().enumerate() {
                            if *on {
                                let at = gpui::point(b.origin.x + cell * (x as f32 + 4.), b.origin.y + cell * (y as f32 + 4.));
                                window.paint_quad(gpui::fill(gpui::Bounds::new(at, gpui::size(cell, cell)), gpui::black()));
                            }
                        }
                    }
                },
            )
            .size_full(),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use next_actions::Keys;
    use next_board::{Board, FixtureBoard};
    use next_theme::settings::Settings;

    use super::*;

    fn page(d: &Data) -> Vec<Row> {
        crate::rows::rows(Page::Account, d, &Settings::default(), &Keys::builtin(), "/tmp/settings.toml")
    }

    fn ids(rows: &[Row]) -> Vec<String> {
        rows.iter().filter_map(|r| r.id.clone()).collect()
    }

    /// Swift's buttons: Pair a Device…; Let in under the iPad waiting; Remove… under each device but this one; Sign
    /// Out under each app but this one; Sign Out of This Mac… last. The Devices footer is Swift's, not "not in Pointman
    /// Next yet".
    #[test]
    fn the_account_page_has_swifts_buttons() {
        let b = FixtureBoard::new();
        let d = Data::of(&b);
        let ids = ids(&page(&d));
        assert!(ids.contains(&PAIR.to_string()), "{ids:?}");
        assert!(ids.contains(&format!("{LET_IN}dev_13")), "the iPad waits");
        assert!(!ids.contains(&format!("{LET_IN}dev_12")), "the iPhone is in");
        for dev in ["dev_12", "dev_13", "dev_14"] {
            assert!(ids.contains(&format!("{REMOVE}{dev}")), "{dev}");
        }
        assert!(!ids.contains(&format!("{REMOVE}dev_11")), "not this Mac");
        let apps = b.apps();
        for a in &apps {
            assert_eq!(ids.contains(&format!("{SIGN_OUT_APP}{}", a.id)), !a.current, "{}", a.id);
        }
        assert_eq!(ids.last().map(String::as_str), Some(SIGN_OUT));
        let notes: Vec<String> = page(&d).iter().filter_map(|r| match &r.kind { Kind::Note(t) => Some(t.clone()), _ => None }).collect();
        assert!(notes.iter().any(|n| n.starts_with("A device you let in can open terminals")), "{notes:?}");
        assert!(notes.iter().all(|n| !n.contains("not in Pointman Next yet")), "{notes:?}");
    }

    /// The footer says where to let this Mac in from while it waits, and how to make the first device when none is in.
    #[test]
    fn the_devices_footer_says_what_to_do() {
        let mut devices = FixtureBoard::new().devices();
        for d in devices.iter_mut().filter(|d| d.current) {
            d.state = pb::device::State::STATE_WAITING.into();
        }
        assert!(devices_footer(&devices).starts_with("This device is waiting: let it in from James's iPhone"));
        for d in devices.iter_mut() {
            d.state = pb::device::State::STATE_WAITING.into();
        }
        assert!(devices_footer(&devices).contains("run `pointman init`") && devices_footer(&devices).contains("1A2B-3C4D-5E6F-7A8B"));
    }

    /// A link becomes a square QR whose modules are its code's (qrcodegen), with its finder patterns in the corners.
    #[test]
    fn a_pairing_link_is_a_qr() {
        let m = qr("pointman://pair?url=https%3A%2F%2Fpointman.ai&code=ABC123").expect("a code");
        assert!(m.len() >= 21 && m.iter().all(|r| r.len() == m.len()), "square");
        // a finder pattern's dark ring: the top-left 7×7's edge
        assert!((0..7).all(|i| m[0][i] && m[6][i] && m[i][0] && m[i][6]));
        assert!(!m[1][1] && m[2][2], "its light ring, then its dark centre");
    }

    /// Your picture's buttons: Choose Photo… with none; Change Photo… and Remove with one, Remove taking it off at once.
    #[gpui::test]
    fn your_photos_buttons(cx: &mut gpui::TestAppContext) {
        use std::cell::RefCell;
        use std::rc::Rc;
        let b = FixtureBoard::new();
        let none = ids(&page(&Data::of(&b)));
        assert!(none.contains(&PHOTO.to_string()) && !none.contains(&PHOTO_REMOVE.to_string()));
        cx.update(|cx| next_theme::install(cx, "night"));
        let fixture = Rc::new(RefCell::new(FixtureBoard::new()));
        fixture.borrow_mut().account.avatar = Some(Some("https://pointman.ai/avatars/james.webp".into()));
        let rows = page(&Data::of(&*fixture.borrow()));
        assert!(rows.iter().any(|r| r.id.as_deref() == Some(PHOTO) && matches!(&r.kind, Kind::Button { title, .. } if title == "Change Photo…")));
        let board: next_board::SharedBoard = fixture.clone();
        // its own folder: the view measures the settings file's folder (Storage), never the whole temp folder
        let file = crate::scratch_file("account-photo");
        crate::ensure(&file);
        let v = cx.update(|cx| crate::view_with(board, file, cx));
        v.update(cx, |v, cx| {
            v.show(Page::Account, cx);
            assert!(v.account_activate(PHOTO_REMOVE, cx));
        });
        assert_eq!(fixture.borrow().account.avatar, Some(None), "taken off");
        assert_eq!(fixture.borrow_mut().set_avatar(std::path::Path::new("/tmp/notes.txt")), Err(acc::AVATAR_UNREADABLE.into()), "not a picture");
    }

    /// Remove… asks in Swift's words and goes once it's said yes; Esc cancels and nothing goes. Sign Out of This Mac
    /// asks, then the board is signed out. A Let in and an app's Sign Out go at once.
    #[gpui::test]
    fn removes_question_then_the_board(cx: &mut gpui::TestAppContext) {
        use std::cell::RefCell;
        use std::rc::Rc;
        cx.update(|cx| next_theme::install(cx, "night"));
        let fixture = Rc::new(RefCell::new(FixtureBoard::new()));
        let board: next_board::SharedBoard = fixture.clone();
        let file = crate::scratch_file("account-remove");
        crate::ensure(&file);
        let v = cx.update(|cx| crate::view_with(board, file, cx));
        v.update(cx, |v, cx| {
            v.show(Page::Account, cx);
            assert!(v.account_activate(&format!("{REMOVE}dev_13"), cx));
            let ask = v.data.account.asking.clone().expect("asked first");
            assert_eq!(ask.title(), "Remove James's iPad?");
            assert_eq!(ask.yes(), "Remove");
            v.account_cancel(cx);
        });
        assert!(fixture.borrow().approvals.devices_done.is_empty(), "cancelled: nothing");
        v.update(cx, |v, cx| {
            v.account_activate(&format!("{REMOVE}dev_13"), cx);
            v.account_confirm(cx);
        });
        assert_eq!(fixture.borrow().approvals.devices_done, vec![("dev_13".to_string(), false)]);
        assert_eq!(fixture.borrow().approvals.checks, vec!["remove James's iPad".to_string()], "the owner's check");
        let other = fixture.borrow().apps().into_iter().find(|a| !a.current).expect("another app").id;
        v.update(cx, |v, cx| {
            v.account_activate(&format!("{SIGN_OUT_APP}{other}"), cx);
        });
        assert!(fixture.borrow().apps().iter().all(|a| a.id != other), "signed out at once");
        v.update(cx, |v, cx| {
            v.account_activate(PAIR, cx);
            assert!(v.data.account.pairing, "the sheet's up");
            v.pair_done(cx);
            v.account_activate(SIGN_OUT, cx);
            assert_eq!(v.data.account.asking, Some(Ask::SignOut));
            v.account_confirm(cx);
        });
        assert!(fixture.borrow().signed_out(), "signed out of this Mac");
        assert_eq!(fixture.borrow().account.pairings_made, 1);
    }
}
