//! VEL-103: the store form for an extension's credential (a pane's credential block, and Machines' Fix), as the Mac
//! app's SecretSheet in form mode (Secrets.swift:252): Add a <form>, how to get the value, a label when its item has
//! one, the value in a field that draws dots, checked against the form's pattern, what it's stored as, and who else may
//! use it; then Cancel and Add. It's sealed on this Mac to each machine core names (the board's `store_secret`, Swift's
//! VaultWrite) and waits for core: once it's in, the sheet goes, the status says "Stored NAME vN in the vault" and the
//! pane that asked hears `tap "added"`; turned down, it stays with core's words. Only sealed copies leave this Mac, and
//! the value is never kept in a draft. An agent's ask for a secret is a form in a panel (VEL-181, form_panel.rs).
//!
//! A child module of root.rs, so it reaches the window's own fields.

use std::time::Duration;

use gpui::{AppContext, Context, Entity, Focusable, WeakEntity, Window};
use next_board::agents_writes::{self as aw, FormSignIn, SAVE, start_page};
use next_board::ext_forms::{ExtensionForm, OpenRows};
use next_board::vault::SecretDraft;
use next_ui::text_input::TextInput;

use super::Root;
use super::sheets::Kind;

/// What the sheet stores: its name, the thread it came from, and whether it's waiting for core.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Asked {
    pub name: String,
    pub thread: Option<String>,
    pub busy: bool,
    /// VEL-103: an extension's form, whose label and value the sheet asks for (`Kind::Credential`)
    pub form: Option<ExtensionForm>,
    /// the label a pane's credential block gave, filled in
    pub label: Option<String>,
    /// EXT-197: an open form's rows (MB-926): their names and whether each is shown; the values stay in the fields
    pub rows: Option<OpenRows>,
    /// an open form that signs in: Sign in yourself's side shown (else Enter values'), which it opens on
    pub yourself: bool,
    /// VEL-231: who else may use it, picked from the @ list
    pub who: next_reply::access::Access,
    /// MB-1190: the command's card it was opened for (`/gdrive add aurelio`'s): passed on as it signs in or stores, and
    /// cancelled when the form is given up
    pub post: Option<String>,
}

/// EXT-197: Sign in yourself under way (EXT-156): the form and label it signs in, the thread it came from, and whether
/// its pane has opened beside it.
pub struct Signing {
    pub form: ExtensionForm,
    pub label: String,
    pub thread: Option<String>,
    pub tile: Option<next_panes::tiles::TileId>,
    pub opened: bool,
    /// MB-1052: a form that signs in by itself (gdrive's): the page its sign-in opened in your browser
    pub link: Option<String>,
}

/// MB-1052: a form's own sign-in that core says has ended (or isn't yours): Sign in again makes a new one
pub const ENDED: &str = "This sign-in ended. Sign in again.";

/// MB-1052: what a form that signs in by itself says under its label, as Swift's SignInSection: where it's got to, or
/// what Return does. `site`: the extension's own name.
pub fn browser_line(f: &ExtensionForm, site: &str, now: Option<&FormSignIn>) -> String {
    match now.map(|s| (s.state.as_str(), s.code.as_deref())) {
        Some(("starting" | "", _)) => format!("Asking {} for a sign-in link\u{2026}", f.machine),
        Some(("waiting", Some(code))) => format!("Enter {code} on {site}'s page. {}", aw::IN_BROWSER),
        Some(("code" | "waiting", _)) => aw::IN_BROWSER.into(),
        Some(("storing" | "done", _)) => format!("{} is storing it in the vault\u{2026}", f.machine),
        _ => format!("Sign in opens {site}'s page in your browser. The key goes straight into the vault: nobody sees it, you included."),
    }
}

/// What Sign in yourself says under its button, as Swift's SignInSection: where it's got to, or what it does.
pub fn sign_in_line(f: &ExtensionForm, now: Option<&FormSignIn>) -> String {
    match now.map(|s| s.state.as_str()) {
        Some("starting") | Some("") => format!("Opening a browser on {}\u{2026}", f.machine),
        Some("code") if now.is_some_and(FormSignIn::in_pane) => "Sign in on the page beside this form, codes and emailed links too, then \u{2318}S saves it.".into(),
        Some("storing") | Some("done") => format!("{} is storing it in the vault\u{2026}", f.machine),
        _ => "You sign in in a browser beside this; Save keeps the session.".into(),
    }
}

impl Asked {
    /// The fields shown, in the order they're drawn (Tab's): the label, then Sign in yourself's page or the values (an
    /// open form's rows, a name then its value), then who else may use it.
    pub fn shown(&self) -> Vec<usize> {
        let Some((label, first, who)) = self.fields() else { return vec![] };
        // MB-1052: one that signs in by itself has only its label
        if self.browser() {
            return label.into_iter().collect();
        }
        let middle: Vec<usize> = match self.page() {
            Some(page) if self.yourself => vec![page],
            _ => (first..who).collect(),
        };
        label.into_iter().chain(middle).chain([who]).collect()
    }

    /// MB-1052: a form that signs in by itself and isn't open (gdrive's): Sign in, in your browser, and no value to paste.
    pub fn browser(&self) -> bool {
        self.form.as_ref().is_some_and(|f| f.form.sign_in && !f.form.open)
    }

    /// Sign in yourself's page field (EXT-156), after who else may use it: an open form that signs in has one.
    pub fn page(&self) -> Option<usize> {
        self.form.as_ref().filter(|f| f.form.open && f.form.sign_in)?;
        self.fields().map(|(_, _, who)| who + 1)
    }

    /// Which of its fields is which: the label's, the value's (an open form's first row's name), and who else may use
    /// it. An open form has a name and a value for each row between them.
    pub fn fields(&self) -> Option<(Option<usize>, usize, usize)> {
        let f = self.form.as_ref()?;
        let Some(rows) = &self.rows else { return Some(credential_fields(f)) };
        let first = usize::from(f.form.asks_label());
        Some((f.form.asks_label().then_some(0), first, first + 2 * rows.rows.len()))
    }

    /// The label typed (`v`: the sheet's values), else the one it came with.
    pub fn label(&self, v: &[String]) -> String {
        let typed = self.fields().and_then(|(l, _, _)| l).and_then(|i| v.get(i)).map(|l| l.trim().to_lowercase());
        typed.or_else(|| self.label.clone()).unwrap_or_default()
    }

    /// An open form's rows with what's typed in them, to check and store.
    pub fn typed(&self, v: &[String]) -> Option<OpenRows> {
        let (rows, (_, first, _)) = (self.rows.as_ref()?, self.fields()?);
        let at = |i: usize| v.get(i).cloned().unwrap_or_default();
        Some(rows.typed(&(0..rows.rows.len()).map(|r| (at(first + 2 * r), at(first + 2 * r + 1))).collect::<Vec<_>>()))
    }

    /// The row field `at` is in, and whether it's the value.
    pub fn row_of(&self, at: usize) -> Option<(usize, bool)> {
        let (rows, (_, first, _)) = (self.rows.as_ref()?, self.fields()?);
        (at >= first && at < first + 2 * rows.rows.len()).then(|| ((at - first) / 2, (at - first) % 2 == 1))
    }
}

/// Which of a credential sheet's fields is which: the label's (when its item asks for one), the value's, and who else
/// may use it.
pub fn credential_fields(f: &ExtensionForm) -> (Option<usize>, usize, usize) {
    if f.form.asks_label() { (Some(0), 1, 2) } else { (None, 0, 1) }
}

/// The vault item a credential sheet stores, with the label typed so far (Swift's `item(f)`).
pub fn credential_item(f: &ExtensionForm, label: &str) -> String {
    if label.is_empty() { f.form.item.clone() } else { f.form.name(label) }
}

/// Its footnote under the value, naming what it's stored as and the extension it's for.
pub fn credential_footnote(f: &ExtensionForm, label: &str) -> String {
    format!(
        "Stored as {} for {}, sealed on this device for the machines that may open it. It's never posted, and nobody gets it back, you included.",
        credential_item(f, label),
        f.ext
    )
}

/// An open form's row's fields (EXT-197): its name, and its value, drawn as dots unless it's shown.
fn open_row(r: &next_board::ext_forms::OpenRow, cx: &mut Context<Root>) -> [Entity<TextInput>; 2] {
    let name = cx.new(|cx| TextInput::new(cx, "Name, like URL").plain().prompt(next_reply::looks::prompt));
    name.update(cx, |t, cx| t.set_text(&r.name, cx));
    let placeholder = r.title.clone().unwrap_or_else(|| "Value".into());
    let value = cx.new(|cx| {
        let t = TextInput::new(cx, &placeholder).plain().prompt(next_reply::looks::prompt);
        if r.plain { t } else { t.masked() }
    });
    [name, value]
}

impl Root {
    /// ⌥⌘A (form.add_value, EXT-197): a new value at the end of an open form, hidden, the keys in its name.
    pub(crate) fn add_value(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let a = self.sheet.as_ref().and_then(|s| s.secret.as_ref()).filter(|a| !a.busy);
        let Some((_, _, who)) = a.filter(|a| a.rows.as_ref().is_some_and(OpenRows::can_add)).and_then(Asked::fields) else { return };
        let row = open_row(&Default::default(), cx);
        let Some(s) = self.sheet.as_mut() else { return };
        if let Some(rows) = s.secret.as_mut().and_then(|a| a.rows.as_mut()) {
            rows.add();
        }
        s.fields.splice(who..who, row);
        self.sheet_field(who, window, cx);
    }

    /// ⇧⌘. (form.show_value): the value with the keys shown as it's typed, so agents may see it, or hidden again.
    pub(crate) fn toggle_value(&mut self, cx: &mut Context<Self>) {
        let Some(s) = self.sheet.as_mut() else { return };
        let at = s.at;
        let Some(a) = s.secret.as_mut() else { return };
        let (Some((r, _)), Some((_, first, _))) = (a.row_of(at), a.fields()) else { return };
        let Some(rows) = a.rows.as_mut() else { return };
        rows.toggle(r);
        let hidden = !rows.rows[r].plain;
        if let Some(f) = s.fields.get(first + 2 * r + 1) {
            f.update(cx, |t, cx| t.set_masked(hidden, cx));
        }
        cx.notify();
    }

    /// ⇧⌘⌫ (form.remove_value): the value with the keys taken away, its words with it, unless it's a required one or the
    /// last; the keys go on to the next.
    pub(crate) fn remove_value(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(s) = self.sheet.as_mut() else { return };
        let at = s.at;
        let Some(a) = s.secret.as_mut().filter(|a| !a.busy) else { return };
        let (Some((r, _)), Some((_, first, _))) = (a.row_of(at), a.fields()) else { return };
        let Some(rows) = a.rows.as_mut().filter(|rows| rows.rows.len() > 1) else { return };
        if !rows.remove(r) {
            return;
        }
        let gone: Vec<_> = s.fields.drain(first + 2 * r..first + 2 * r + 2).collect();
        for f in gone {
            f.update(cx, |t, cx| t.set_text("", cx));
        }
        self.sheet_field(first + 2 * r, window, cx);
    }

    /// Sign in yourself (EXT-156, Swift's SignInSection): the form's extension opens the Sign-in page in a browser of its
    /// own on the form's machine; its pane opens beside the thread once core says which (`follow_signing`), and ⌘S saves.
    pub(crate) fn sign_in_yourself(&mut self, cx: &mut Context<Self>) {
        let v = self.sheet_values(cx);
        let Some(a) = self.sheet.as_ref().and_then(|s| s.secret.clone()) else { return };
        let (Some(f), Some(page)) = (a.form.clone(), a.page()) else { return };
        let going = self.signing.is_some() && self.board.borrow().form_sign_in().is_some_and(|s| s.is_ok_and(|s| !s.finished()));
        if a.busy || going {
            return;
        }
        let start = start_page(v.get(page).map(String::as_str).unwrap_or_default());
        // (a label that won't do is said first)
        if start.is_none() && f.form.label_ok(&a.label(&v)) {
            if let Some(s) = self.sheet.as_mut() {
                s.error = Some("The sign-in page is an https:// link.".into());
            }
            return cx.notify();
        }
        self.start_signing(a, f, start, cx);
    }

    /// MB-1052: Sign in on a form that signs in by itself (gdrive's), as Swift's SignInSection: core's start for the
    /// form, its go link opened in your browser with OpenSignIn's key (`follow_signing`), then GetSignIn each second
    /// until it's done or failed. Return again after a failure starts again.
    pub(crate) fn sign_in_browser(&mut self, cx: &mut Context<Self>) {
        let Some(a) = self.sheet.as_ref().and_then(|s| s.secret.clone()).filter(Asked::browser) else { return };
        let Some(f) = a.form.clone() else { return };
        let going = self.signing.is_some() && self.board.borrow().form_sign_in().is_some_and(|s| s.is_ok_and(|s| !s.finished()));
        if a.busy || going || self.sheet.as_ref().is_some_and(|s| s.saved.is_some()) {
            return;
        }
        self.start_signing(a, f, None, cx);
    }

    /// Either way's start: the label checked, then CreateSignIn, followed each second.
    fn start_signing(&mut self, a: Asked, f: ExtensionForm, start: Option<String>, cx: &mut Context<Self>) {
        let label = a.label(&self.sheet_values(cx));
        let started = if !f.form.label_ok(&label) {
            Err(if label.is_empty() { "It needs a label, like work.".to_string() } else { f.form.label_rule().into() })
        } else {
            self.board.borrow_mut().start_form_sign_in(&f.ext, &f.machine, &f.form.id, &label, start.as_deref(), a.post.as_deref())
        };
        match started {
            Ok(()) => {
                if let Some(s) = self.sheet.as_mut() {
                    s.error = None;
                }
                self.signing = Some(Signing { form: f, label, thread: a.thread, tile: None, opened: false, link: None });
                self.poll_signing(cx);
            }
            Err(why) => {
                if let Some(s) = self.sheet.as_mut() {
                    s.error = Some(why);
                }
            }
        }
        cx.notify();
    }

    /// Core's state for the sign-in each second, until it's done or failed (Swift's `follow`).
    fn poll_signing(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let going = this.update(cx, |r, cx| {
                    let now = r.signing.as_ref().and_then(|_| r.board.borrow().form_sign_in());
                    if let Some(Ok(s)) = now.filter(|s| s.as_ref().is_ok_and(|s| !s.finished() && !s.id.is_empty())) {
                        r.board.borrow_mut().follow_form_sign_in(&s.id);
                        cx.notify();
                    }
                    r.signing.is_some()
                });
                if !matches!(going, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
    }

    /// ⌘1 and ⌘2, or a click on the choice: Sign in yourself's side, or Enter values', the keys in its first field.
    pub(crate) fn credential_side(&mut self, yourself: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(a) = self.sheet.as_mut().and_then(|s| s.secret.as_mut()).filter(|a| a.page().is_some() && !a.busy) else { return };
        a.yourself = yourself;
        let shown = a.shown();
        // past the label, which both sides have
        let at = shown.get(usize::from(a.fields().is_some_and(|f| f.0.is_some()))).copied().unwrap_or_default();
        self.sheet_field(at, window, cx);
    }

    /// Esc, or the pane's bar's Cancel, while you sign in there: the pane goes and the form comes back as it was.
    pub(crate) fn cancel_sign_in(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(sg) = self.signing.take() else { return };
        if sg.tile.is_some() {
            self.close_panel(sg.tile, window, cx);
        }
        self.status.clear();
        if let Some(s) = self.sheet.as_mut() {
            s.aside = false;
            let at = s.at;
            self.sheet_field(at, window, cx);
        }
        cx.notify();
    }

    /// The bar over Sign in yourself's pane (its panel `tile`), while you sign in there: what's happening, Save (⌘S) and
    /// Cancel (Esc).
    pub(crate) fn sign_in_bar(&self, tile: next_panes::tiles::TileId, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        use gpui::{div, prelude::*};
        use next_theme::tokens::{Radius, Space, TypeStyle, pt};
        let sg = self.signing.as_ref().filter(|g| g.tile == Some(tile))?;
        let p = next_theme::palette(cx).clone();
        let what = format!("Signing in for the {} {}", sg.label, sg.form.form.title.to_lowercase());
        let button = |id: &'static str, words: &'static str, key: &'static str, primary: bool| {
            div()
                .id(id)
                .flex()
                .gap(pt(Space::XS))
                .px(pt(10.))
                .py(pt(3.))
                .rounded(pt(Radius::CHIP))
                .cursor_pointer()
                .text_size(TypeStyle::Callout.rems())
                .when(primary, |d| d.bg(p.highlight).text_color(p.top))
                .when(!primary, |d| d.bg(next_reply::looks::control_fill(&p)).text_color(p.text))
                .child(words)
                .child(div().opacity(0.7).child(key))
        };
        let bar = div()
            .flex()
            .items_center()
            .gap(pt(Space::S))
            .px(pt(Space::M))
            .py(pt(Space::S))
            .bg(next_reply::looks::sheet_fill(&p))
            .child(div().flex_1().min_w_0().truncate().text_size(TypeStyle::Callout.rems()).child(what))
            .child(button("sign-in-cancel", "Cancel", "esc", false).on_click(cx.listener(|r, _, window, cx| r.cancel_sign_in(window, cx))))
            .child(button("sign-in-save", "Save", "\u{2318}S", true).on_click(cx.listener(|r, _, _, cx| {
                r.save_sign_in(cx);
            })));
        Some(bar.into_any_element())
    }

    /// ⌘S (form.save_sign_in): once you've signed in on the page beside the form, that session kept as the login. False:
    /// no sign-in waits for it, and the key goes on.
    pub(crate) fn save_sign_in(&mut self, cx: &mut Context<Self>) -> bool {
        let now = self.board.borrow().form_sign_in();
        let Some(Ok(now)) = now.filter(|s| s.as_ref().is_ok_and(FormSignIn::in_pane)) else { return false };
        self.status = match self.board.borrow_mut().answer_form_sign_in(&now.id, SAVE) {
            Ok(()) => "Saving the sign-in\u{2026}".into(),
            Err(why) => why,
        };
        cx.notify();
        true
    }

    /// Each frame: where Sign in yourself has got to. Its pane opens beside the thread (the form steps aside, so you can
    /// sign in there); done, the pane goes and the status says what's in the vault; turned down or failed, it says why.
    fn follow_signing(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(sg) = self.signing.as_ref() else { return };
        let Some(now) = self.board.borrow().form_sign_in() else { return };
        let (form, thread, item, label, linked) = (sg.form.clone(), sg.thread.clone(), sg.form.form.name(&sg.label), sg.label.clone(), sg.link.clone());
        let now = match now {
            Ok(now) => now,
            Err(why) => {
                self.signing = None;
                match self.sheet.as_mut() {
                    Some(s) => s.error = Some(why),
                    None => self.status = why,
                }
                return cx.notify();
            }
        };
        if now.in_pane() && !sg.opened {
            // EXT-219: on this Mac's own node, the extension may open a visible window to sign in, not video
            let here = self.board.borrow().this_machine().is_some_and(|m| m == form.machine);
            if let Some(spec) = now.pane_spec(&form.ext, &form.machine, here) {
                // the form steps aside, kept as it is for Cancel; the keys go to the window, and so to the pane
                if let Some(s) = self.sheet.as_mut() {
                    s.aside = true;
                }
                let tile = self.open_pane_panel(&spec, thread.as_deref(), window, cx);
                window.focus(&self.focus);
                if let Some(sg) = self.signing.as_mut() {
                    (sg.tile, sg.opened) = (tile, true);
                }
                self.status = format!("Sign in on the page beside, then \u{2318}S saves it as {item}");
                cx.notify();
            }
        }
        // MB-1052: a form that signs in by itself: its page, once, in your browser (a go link with OpenSignIn's key)
        if let Some(url) = now.url.clone().filter(|u| now.pane.is_none() && matches!(now.state.as_str(), "code" | "waiting") && linked.as_ref() != Some(u)) {
            if let Some(sg) = self.signing.as_mut() {
                sg.link = Some(url.clone());
            }
            self.open_sign_in_page(&url, true, cx);
        }
        if let Some(why) = now.problem.clone().filter(|p| *p != self.status) {
            self.status = why;
            cx.notify();
        }
        if !now.finished() {
            return;
        }
        let tile = self.signing.take().and_then(|sg| sg.tile);
        if tile.is_some() {
            self.close_panel(tile, window, cx);
        }
        // the form comes back: saved (its typed values go, the session's kept in their place), or saying why not
        let said = if now.state == "done" {
            // MB-1052: one that signs in by itself says it in the person's words, not the vault's item name
            if form.form.open {
                let v = now.version.map(|v| format!(" v{v}")).unwrap_or_default();
                let note = now.note.map(|n| format!(". {n}")).unwrap_or_default();
                Ok(format!("Signed in: {}{v} is in the vault{note}", now.item.unwrap_or(item)))
            } else {
                let note = now.note.map(|n| format!(" {n}")).unwrap_or_default();
                Ok(format!("Signed in to {} as {label}.{note}", self.ext_name(&form.ext)))
            }
        } else {
            Err(now.error.unwrap_or_else(|| "The sign-in didn't finish.".into()))
        };
        if let Ok(done) = &said {
            self.status = done.clone();
        }
        // what was typed goes; a form that signs in by itself had only its label, which stays beside Signed in
        if said.is_ok() && form.form.open {
            let fields = self.sheet.as_ref().map(|s| s.fields.clone()).unwrap_or_default();
            for f in fields {
                f.update(cx, |f, cx| f.set_text("", cx));
            }
        }
        match self.sheet.as_mut() {
            Some(s) => {
                s.aside = false;
                match said {
                    Ok(done) => (s.saved, s.error) = (Some(done), None),
                    Err(why) => s.error = Some(why),
                }
                let at = s.at;
                self.sheet_field(at, window, cx);
            }
            None => {
                if let Err(why) = said {
                    self.status = why;
                }
            }
        }
        cx.notify();
    }

    /// MB-1052: a sign-in's page opened in your browser: this board's go link through OpenSignIn, whose one-time key lets
    /// core finish it there (never the bare go link, which would come back to `pointman://finish-sign-in`), any other
    /// as it is. `form`: a form's, whose sheet says how it went; else a post link's, on the status line.
    pub(crate) fn open_sign_in_page(&mut self, url: &str, form: bool, cx: &mut Context<Self>) {
        let board = self.board.borrow().connection().board;
        match aw::go_hash(url, &board) {
            Some(hash) => {
                self.board.borrow_mut().open_sign_in(&hash);
                self.sign_in_opening = Some((hash, form));
                if !form {
                    self.status = "Opening the sign-in in your browser\u{2026}".into();
                }
            }
            None => cx.open_url(url),
        }
        cx.notify();
    }

    /// Each frame: OpenSignIn's answer for the sign-in being opened: its link in your browser, once, or why not (a
    /// form's sign-in is followed no more then: Return starts again).
    fn follow_opening(&mut self, cx: &mut Context<Self>) {
        let Some((hash, form)) = self.sign_in_opening.clone() else { return };
        let Some((h, got)) = self.board.borrow().opening_sign_in() else { return };
        if h != hash || got == aw::Opening::Asking {
            return;
        }
        self.sign_in_opening = None;
        let why = match got {
            aw::Opening::Open(url) => {
                cx.open_url(&url);
                if !form {
                    self.status = aw::IN_BROWSER.into();
                }
                return cx.notify();
            }
            // a form's: Return makes a new link, so there's none to ask for
            aw::Opening::NotYours if form => ENDED.to_string(),
            aw::Opening::NotYours => aw::NOT_YOURS.to_string(),
            other => other.refused().map(|w| if form { w } else { format!("{w}. Open its link again to retry.") }).unwrap_or_default(),
        };
        match self.sheet.as_mut().filter(|_| form) {
            Some(s) => {
                s.error = Some(why);
                self.signing = None;
            }
            None => self.status = why,
        }
        cx.notify();
    }

    /// An extension by its own name ("Google Drive"), as its manifest has it, else its id.
    pub(crate) fn ext_name(&self, ext: &str) -> String {
        self.board.borrow().extensions().into_iter().find(|e| e.id == ext).map(|e| e.name).filter(|n| !n.is_empty()).unwrap_or_else(|| ext.to_string())
    }

    /// VEL-103: an extension's credential form (a pane's credential block's Add, or Machines' Fix): the sheet opens in
    /// the next frame; once it's stored, the pane that asked, if one did (`pane`: its view, the pane's id and the
    /// block's), sends its extension `tap "added"`.
    pub(crate) fn want_credential_form(
        &mut self,
        form: ExtensionForm,
        label: Option<String>,
        pane: Option<(WeakEntity<next_panes::PanesView>, String, String)>,
        cx: &mut Context<Self>,
    ) {
        self.secret_wanted = Some(Asked { name: form.form.item.clone(), thread: self.current_thread(), form: Some(form), label, ..Default::default() });
        self.credential_for = pane;
        cx.notify();
    }

    /// MB-1190: a command's card's Cancel (CancelCommand: core moves it), or Try again: the same form, with the same
    /// label, for the same card, which moves back to In progress once it signs in or stores again.
    pub(crate) fn command_act(&mut self, post: &str, act: next_posts::ctx::CommandAct, thread: Option<String>, cx: &mut Context<Self>) {
        use next_posts::ctx::CommandAct;
        match act {
            CommandAct::Cancel => {
                if let Err(why) = self.board.borrow_mut().cancel_command(post) {
                    self.status = why;
                }
            }
            CommandAct::TryAgain { ext, form, label, machine } => {
                let forms = self.board.borrow().extension_forms();
                let found = forms.iter().find(|f| f.ext == ext && f.form.id == form && f.machine == machine).or_else(|| forms.iter().find(|f| f.ext == ext && f.form.id == form));
                match found.cloned() {
                    Some(f) => {
                        let thread = thread.or_else(|| self.current_thread());
                        self.secret_wanted = Some(Asked { name: f.form.item.clone(), thread, form: Some(f), label, post: Some(post.to_string()), ..Default::default() });
                    }
                    None => self.status = format!("No machine has {}'s form now, so it can't open here.", self.ext_name(&ext)),
                }
            }
        }
        cx.notify();
    }

    /// The sheet over the window, the keys in its value (in its label while it has none).
    pub(crate) fn open_secret_form(&mut self, asked: Asked, window: &mut Window, cx: &mut Context<Self>) {
        // (its fields are the form's: without one there's nothing to fill in)
        if asked.form.is_none() || !self.open_sheet(Kind::Credential, window, cx) {
            return;
        }
        // a credential's fields as its form wants them: a label only when its item has one, the value under its
        // placeholder, then who else may use it
        let mut asked = asked;
        // EXT-197: an open form starts from its rows (MB-926), one to name when it has none
        if let Some(f) = asked.form.as_ref().filter(|f| f.form.open) {
            asked.rows = Some(OpenRows::new(&f.form.fields));
            // it opens on Sign in yourself: that way works for codes, SSO and passwords alike
            asked.yourself = f.form.sign_in;
        }
        let fields = asked.form.as_ref().map(|f| {
            let mut out = vec![];
            if f.form.asks_label() {
                let l = cx.new(|cx| TextInput::new(cx, "Label, like work").plain().prompt(next_reply::looks::prompt));
                if let Some(label) = &asked.label {
                    l.update(cx, |t, cx| t.set_text(label, cx));
                }
                out.push(l);
            }
            match &asked.rows {
                Some(rows) => {
                    for r in &rows.rows {
                        out.extend(open_row(r, cx));
                    }
                }
                None => {
                    let placeholder = f.form.placeholder.clone().unwrap_or_else(|| "Value".into());
                    out.push(cx.new(|cx| TextInput::new(cx, &placeholder).plain().prompt(next_reply::looks::prompt).masked()));
                }
            }
            out.push(cx.new(|cx| TextInput::new(cx, "@handles, e.g. @boardsmith").plain().prompt(next_reply::looks::prompt)));
            if asked.page().is_some() {
                out.push(cx.new(|cx| TextInput::new(cx, "https://\u{2026}").plain().prompt(next_reply::looks::prompt)));
            }
            let first = asked.fields().map(|(_, v, _)| v).unwrap_or_default();
            // a required first row's name is set: on to its value; signing in yourself, on to its page
            let named = asked.rows.as_ref().and_then(|r| r.rows.first()).is_some_and(|r| r.fixed);
            let at = match asked.page().filter(|_| asked.yourself) {
                _ if f.form.asks_label() && (asked.label.is_none() || asked.browser()) => 0,
                Some(page) => page,
                None => first + usize::from(named),
            };
            (out, at)
        });
        asked.who.load(&*self.board.borrow());
        // VEL-231: what's typed in who else may use it narrows its list
        if let Some(who) = asked.fields().and_then(|(_, _, w)| fields.as_ref()?.0.get(w).cloned()) {
            cx.subscribe(&who, |r: &mut Root, f, _: &next_ui::text_input::Changed, cx| {
                let typed = f.read(cx).value().to_string();
                if let Some(a) = r.sheet.as_mut().and_then(|s| s.secret.as_mut()) {
                    a.who.typed(&typed);
                }
            })
            .detach();
        }
        if let Some(s) = self.sheet.as_mut() {
            if let Some((out, at)) = fields {
                window.focus(&out[at].focus_handle(cx));
                s.fields = out;
                s.at = at;
            }
            s.secret = Some(asked);
        }
        // MB-1190: what it opened with, so Esc can tell whether anything's been typed since
        let opened = self.sheet_hash(cx);
        if let Some(s) = self.sheet.as_mut() {
            s.opened_with = Some(opened);
        }
        cx.notify();
    }

    /// VEL-231: a key in who else may use it while its list or chips are there: ↑↓ highlight, Tab or Return picks, Esc
    /// closes the list, ⌫ in an empty field takes the last chip off. False: the sheet's as ever.
    pub(crate) fn access_key(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
        let Some(s) = self.sheet.as_mut() else { return false };
        let Some((_, _, w)) = s.secret.as_ref().filter(|a| !a.browser()).and_then(Asked::fields).filter(|f| f.2 == s.at) else { return false };
        let field = s.fields[w].clone();
        let typed = field.read(cx).value().to_string();
        let Some(a) = s.secret.as_mut().filter(|_| !field.read(cx).is_composing()) else { return false };
        let done = match key {
            "up" | "down" => a.who.step(if key == "up" { -1 } else { 1 }, &typed),
            "tab" | "enter" => a.who.accept(&typed),
            "escape" => a.who.cancel(&typed),
            "backspace" => typed.is_empty() && a.who.pop(),
            _ => false,
        };
        if done && matches!(key, "tab" | "enter") {
            field.update(cx, |f, cx| f.set_text("", cx));
        }
        if done {
            cx.notify();
        }
        done
    }

    /// VEL-231: a click on a row of the list: picked, the field emptied, the keys still there.
    pub(crate) fn pick_access(&mut self, ix: usize, cx: &mut Context<Self>) {
        let Some(s) = self.sheet.as_mut() else { return };
        let Some((_, _, w)) = s.secret.as_ref().and_then(Asked::fields) else { return };
        let field = s.fields[w].clone();
        let typed = field.read(cx).value().to_string();
        let Some(a) = s.secret.as_mut() else { return };
        let Some(pick) = a.who.shown(&typed).get(ix).cloned() else { return };
        a.who.pick(&pick);
        field.update(cx, |f, cx| f.set_text("", cx));
        cx.notify();
    }

    /// VEL-231: a chip's ×: that one comes off.
    pub(crate) fn remove_access(&mut self, ix: usize, cx: &mut Context<Self>) {
        if let Some(a) = self.sheet.as_mut().and_then(|s| s.secret.as_mut()).filter(|a| ix < a.who.picks.len()) {
            a.who.picks.remove(ix);
        }
        cx.notify();
    }

    /// A credential sheet's Add will do: not waiting, a label its form takes, and a value that fits its pattern (an
    /// open form's rows ready to store).
    pub(crate) fn credential_ready(&self, v: &[String]) -> bool {
        // signed in already: Done
        if self.sheet.as_ref().is_some_and(|s| s.saved.is_some()) {
            return true;
        }
        let Some(a) = self.sheet.as_ref().and_then(|s| s.secret.as_ref()) else { return false };
        // MB-1052: Sign in: a label it takes, and no sign-in under way
        if a.browser() {
            let going = self.signing.is_some() && self.board.borrow().form_sign_in().is_some_and(|s| s.is_ok_and(|s| !s.finished()));
            return !going && a.form.as_ref().is_some_and(|f| f.form.label_ok(&a.label(v)));
        }
        // Sign in yourself's side: a label it takes and an https page, and no sign-in under way
        if let Some(page) = a.page().filter(|_| a.yourself) {
            let going = self.signing.is_some() && self.board.borrow().form_sign_in().is_some_and(|s| s.is_ok_and(|s| !s.finished()));
            let label_ok = a.form.as_ref().is_some_and(|f| f.form.label_ok(&a.label(v)));
            return !going && label_ok && start_page(v.get(page).map(String::as_str).unwrap_or_default()).is_some();
        }
        let Some(f) = a.form.as_ref() else { return false };
        let filled = match a.typed(v) {
            Some(rows) => rows.ready(),
            None => f.form.accepts(v.get(credential_fields(f).1).map(String::as_str).unwrap_or_default()),
        };
        !a.busy && f.form.label_ok(&a.label(v)) && filled
    }

    /// Add: the credential's draft (its vault name from the label), sealed here and sent; the form waits for core's
    /// answer (`follow_secrets`). A label or value that won't do says why and sends nothing.
    pub(crate) fn credential_go(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.sheet.as_ref().is_some_and(|s| s.saved.is_some()) {
            return self.close_sheet(window, cx);
        }
        if self.sheet.as_ref().and_then(|s| s.secret.as_ref()).is_some_and(|a| a.yourself && a.page().is_some()) {
            return self.sign_in_yourself(cx);
        }
        if self.sheet.as_ref().and_then(|s| s.secret.as_ref()).is_some_and(Asked::browser) {
            return self.sign_in_browser(cx);
        }
        let v = self.sheet_values(cx);
        let Some(a) = self.sheet.as_ref().and_then(|s| s.secret.clone()) else { return };
        let Some(f) = a.form.clone() else { return };
        if a.busy {
            return;
        }
        let Some((_, value_ix, who_ix)) = a.fields() else { return };
        let label = a.label(&v);
        // VEL-231: member ids only; a handle typed that's no one's is said under the field, and nothing goes
        let typed = v.get(who_ix).cloned().unwrap_or_default();
        // its Retry (Return, ⌘R): who's here read again; not in yet, the add waits for them (follow_secrets)
        let board = self.board.clone();
        if let Some(w) = self.sheet.as_mut().and_then(|s| s.secret.as_mut()).map(|a| &mut a.who).filter(|w| w.unchecked()) {
            if !w.again(&*board.borrow()) {
                return cx.notify();
            }
        }
        let Some(Ok(access)) = self.sheet.as_mut().and_then(|s| s.secret.as_mut()).map(|a| a.who.ids(&typed)) else { return cx.notify() };
        let draft = match a.typed(&v) {
            Some(rows) => f.open_draft(&label, &rows, access, a.thread.clone()),
            None => f.draft(&label, v.get(value_ix).map(String::as_str).unwrap_or_default(), access, a.thread.clone()),
        };
        let draft = match draft {
            Ok(d) => SecretDraft { post: a.post.clone(), ..d },
            Err(why) => {
                if let Some(s) = self.sheet.as_mut() {
                    s.error = Some(why);
                }
                cx.notify();
                return;
            }
        };
        let name = draft.name.clone();
        let started = self.board.borrow_mut().store_secret(draft);
        if let Some(s) = self.sheet.as_mut() {
            match started {
                Ok(()) => {
                    s.error = None;
                    if let Some(a) = s.secret.as_mut() {
                        a.busy = true;
                        a.name = name.clone();
                    }
                    self.status = format!("Storing {name} in the vault…");
                    // VEL-105: this window takes only its own stores' answers (follow_secrets)
                    self.secrets_storing.push(name.clone());
                }
                Err(why) => s.error = Some(why),
            }
        }
        cx.notify();
    }

    /// Each frame (asset_links.rs): the sheet or the agent's form (form_panel.rs) asked for, and what a store came to.
    pub(crate) fn follow_secrets(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // VEL-231: who's here, once the board has them; a Retry that waited for them adds now
        let board = self.board.clone();
        if self.sheet.as_mut().and_then(|s| s.secret.as_mut()).is_some_and(|a| a.who.board_moved(&*board.borrow())) {
            self.credential_go(window, cx);
        }
        // VEL-205: `/secrets add NAME [value]` in a reply box (the thread's, or a side thread's): the store form for NAME,
        // a value typed after it straight into its masked field, kept nowhere else
        // (every box: the thread's, a side thread's beside it or in its own panel, and another thread panel's)
        let boxes: Vec<_> = std::iter::once(self.reply.clone())
            .chain(self.panels.inside.values().map(|s| s.reply.clone()))
            .chain(self.panels.held.values().filter_map(|p| match p {
                super::panels::Panel::Side(s) => Some(s.reply.clone()),
                super::panels::Panel::Thread(Some(slot)) => Some(slot.reply.clone()),
                _ => None,
            }))
            .collect();
        if let Some((name, value, thread)) = boxes.iter().find_map(|b| b.update(cx, |r, _| r.take_secret_wanted())) {
            let form = next_board::ext_forms::plain(&name);
            let at = credential_fields(&form).1;
            // in the thread the box it was typed in is in (sheepgpt [80870])
            let thread = Some(thread).filter(|t| !t.is_empty()).or_else(|| self.current_thread());
            self.open_secret_form(Asked { name, thread, form: Some(form), ..Default::default() }, window, cx);
            if let (Some(v), Some(field)) = (value, self.sheet.as_ref().and_then(|s| s.fields.get(at).cloned())) {
                field.update(cx, |t, cx| t.set_text(&v, cx));
            }
        }
        // EXT-197: a form's verb (`/browser add spacesheep`): its extension's form, the label typed after it filled in
        if let Some((form, label, thread, post)) = boxes.iter().find_map(|b| b.update(cx, |r, _| r.take_form_wanted())) {
            let thread = Some(thread).filter(|t| !t.is_empty()).or_else(|| self.current_thread());
            self.open_secret_form(Asked { name: form.form.item.clone(), thread, form: Some(form), label, post, ..Default::default() }, window, cx);
        }
        if let Some(a) = self.secret_wanted.take() {
            self.open_secret_form(a, window, cx);
        }
        self.follow_forms(window, cx);
        self.follow_signing(window, cx);
        self.follow_opening(cx);
        self.follow_picks(window, cx);
        // VEL-105: only the answers to this window's own stores (a secret's and a credential's); Settings' New Secret…
        // takes its own (mcp_form.rs)
        let done = {
            let mut b = self.board.borrow_mut();
            self.secrets_storing.iter().find_map(|n| b.take_secret_stored_named(n))
        };
        let Some(done) = done else { return };
        if let Some(at) = self.secrets_storing.iter().position(|n| *n == done.name) {
            self.secrets_storing.remove(at);
        }
        if self.form_stored(&done, window, cx) {
            return cx.notify();
        }
        let ours = self
            .sheet
            .as_ref()
            .is_some_and(|s| s.kind == Kind::Credential && s.secret.as_ref().is_some_and(|a| a.name == done.name && a.busy));
        match done.result {
            Ok(made) => {
                if ours {
                    // the value goes with the form (a credential's every field: its value isn't always the first)
                    let fields = self.sheet.as_ref().map(|s| s.fields.clone()).unwrap_or_default();
                    for f in fields {
                        f.update(cx, |f, cx| f.set_text("", cx));
                    }
                    self.close_sheet(window, cx);
                }
                // VEL-103: the pane that asked hears it's in, as Swift's onStored
                if ours && let Some((view, pane, block)) = self.credential_for.take() {
                    let _ = view.update(cx, |v, cx| v.credential_added(&pane, &block, cx));
                }
                self.status = made.said();
            }
            Err(why) => match self.sheet.as_mut().filter(|_| ours) {
                Some(s) => {
                    s.error = Some(why);
                    if let Some(a) = s.secret.as_mut() {
                        a.busy = false;
                    }
                    self.status.clear();
                }
                None => self.status = format!("Couldn't store {}: {why}", done.name),
            },
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::root::sheets::A_SHEET_FIELD0;
    use gpui::{Entity, TestAppContext, VisualTestContext};
    use next_theme::settings::Settings;

    type Fixture = std::rc::Rc<std::cell::RefCell<next_board::FixtureBoard>>;

    fn window(cx: &mut TestAppContext) -> (Entity<Root>, &mut VisualTestContext, Fixture) {
        cx.update(|cx| {
            next_theme::install(cx, "night");
            next_ui::text_input::bind_keys(cx);
        });
        let fixture: Fixture = std::rc::Rc::new(std::cell::RefCell::new(next_board::FixtureBoard::new()));
        let board: next_board::SharedBoard = fixture.clone();
        let (root, cx) = cx.add_window_view(|window, cx| {
            next_ui::a11y::attach_untethered(window, cx, next_ui::APP_NAME);
            Root::new(board, Settings::default(), window, cx)
        });
        cx.update(|window, cx| {
            next_ui::a11y::add_screen(cx, &root);
            window.focus(&root.read(cx).focus);
            crate::monitor_keys(root.clone(), window.window_handle().window_id(), cx).detach();
        });
        draw(cx);
        (root, cx, fixture)
    }

    fn draw(cx: &mut VisualTestContext) {
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear());
        cx.run_until_parked();
    }

    /// The tree's node `id`: its role, label and value.
    fn node(cx: &mut VisualTestContext, id: u64) -> Option<(next_ui::accesskit::Role, String, String)> {
        cx.update(|window, cx| {
            next_ui::a11y::nodes(cx, window.window_handle().window_id())
                .into_iter()
                .find(|(n, _)| n.0 == id)
                .map(|(_, n)| (n.role(), n.label().unwrap_or_default().to_string(), n.value().unwrap_or_default().to_string()))
        })
    }

    /// VEL-103: a pane's credential Add: the sheet on rota's form, Add a Claude account; its label first (Return goes on
    /// to the value), the value drawn as dots; one that isn't a token keeps Add waiting; a token is stored as rota.work
    /// (core never hears it), the sheet goes, and the pane that asked is told.
    #[gpui::test]
    fn a_credential_form_asks_its_label_checks_its_value_and_stores_it(cx: &mut TestAppContext) {
        let (root, cx, fixture) = window(cx);
        let board: next_board::SharedBoard = fixture.clone();
        let panes = cx.update(|_, cx| next_panes::view(board, cx));
        let form = next_board::ext_forms::fixture().remove(0);
        root.update(cx, |r, cx| r.want_credential_form(form, None, Some((panes.downgrade(), "pane_1".into(), "token".into())), cx));
        draw(cx);
        assert_eq!(root.read_with(cx, |r, _| (r.sheet.as_ref().map(|s| s.kind), r.sheet_title())), (Some(Kind::Credential), "Add a Claude account".to_string()));
        assert_eq!(root.read_with(cx, |r, _| r.sheet.as_ref().map(|s| (s.fields.len(), s.at))), Some((3, 0)), "label, value, who else; the keys in the label");
        cx.simulate_input("work");
        cx.simulate_keystrokes("enter");
        cx.simulate_input("nope");
        draw(cx);
        let ready = |root: &Entity<Root>, cx: &mut VisualTestContext| root.read_with(cx, |r, cx| r.credential_ready(&r.sheet_values(cx)));
        assert!(!ready(&root, cx), "not a token: Add waits");
        let (role, label, value) = node(cx, A_SHEET_FIELD0 + 1).expect("the value's field");
        assert_eq!((role, label.as_str(), value.as_str()), (next_ui::accesskit::Role::PasswordInput, "Value", "••••"), "said as dots");
        cx.simulate_keystrokes("backspace backspace backspace backspace");
        cx.simulate_input("sk-ant-abc123");
        draw(cx);
        assert!(ready(&root, cx));
        cx.simulate_keystrokes("enter");
        draw(cx);
        let acts = fixture.borrow().acts().to_vec();
        assert_eq!(acts.last().map(String::as_str), Some("StoreSecret rota.work"));
        assert!(!acts.iter().any(|a| a.contains("sk-ant-abc123")), "core never hears the value");
        assert!(root.read_with(cx, |r, _| r.sheet.is_none()), "the sheet goes");
        assert_eq!(root.read_with(cx, |r, _| r.status.clone()), "Stored rota.work v1 in the vault");
        assert!(root.read_with(cx, |r, _| r.credential_for.is_none()), "the pane that asked was told");
    }

    /// MB-1190: `text` sent from the first thread's reply box, as Return there would (lib.rs's `slash_at_launch`): the
    /// thread it went to.
    fn send_from_box(root: &Entity<Root>, cx: &mut VisualTestContext, text: &str) -> String {
        let thread = root.update_in(cx, |r, window, cx| {
            assert!(crate::slash_at_launch(r, text, window, cx), "{text}");
            r.current_thread().expect("a thread")
        });
        draw(cx);
        thread
    }

    /// The command's card in `thread`: its post and its answer, as the fixture has it now.
    fn card_of(fixture: &Fixture, thread: &str, post: &str) -> next_board::pb::ExtensionAnswer {
        let posts = next_board::Board::posts(&*fixture.borrow(), thread);
        let p = posts.iter().find(|p| p.id == post).expect("the card's post");
        next_posts::command_card::answer_of(p).expect("its answer").clone()
    }

    /// MB-1190: Return on a form's verb runs it on core first, in the thread it was typed in: its card shows there, in
    /// progress, the form opens for that card, and Esc gives it up (twice, with something typed): the card is cancelled.
    #[gpui::test]
    fn a_forms_verb_leaves_its_card_and_esc_cancels_it(cx: &mut TestAppContext) {
        let (root, cx, fixture) = window(cx);
        let thread = send_from_box(&root, cx, "/browser add spacesheep");
        assert_eq!(fixture.borrow().runs.last().cloned(), Some(("browser".to_string(), "add spacesheep".to_string(), Some(thread.clone()))));
        let post = root.read_with(cx, |r, _| r.sheet.as_ref().and_then(|s| s.secret.as_ref()).and_then(|a| a.post.clone())).expect("the form has its card");
        let a = card_of(&fixture, &thread, &post);
        assert_eq!((a.state.as_known(), a.label.as_deref(), a.form.as_deref(), a.text.as_deref()),
                   (Some(next_board::pb::extension_answer::State::STATE_RUNNING), Some("spacesheep"), Some("login"), Some("/browser add spacesheep")));
        // something typed: the first Esc keeps it and says a second discards it; typing puts the hint back
        cx.simulate_input("x");
        cx.simulate_keystrokes("escape");
        draw(cx);
        let hint = |root: &Entity<Root>, cx: &mut VisualTestContext| root.read_with(cx, |r, cx| (r.sheet.is_some(), r.discard_armed(cx)));
        assert_eq!(hint(&root, cx), (true, true), "kept, Esc again to discard");
        cx.simulate_input("y");
        draw(cx);
        assert_eq!(hint(&root, cx), (true, false), "typing: the hint goes back");
        cx.simulate_keystrokes("escape");
        draw(cx);
        assert!(fixture.borrow().cancelled.is_empty(), "nothing cancelled yet");
        cx.simulate_keystrokes("escape");
        draw(cx);
        assert!(root.read_with(cx, |r, _| r.sheet.is_none()));
        assert_eq!(fixture.borrow().cancelled, [post.clone()], "Esc again: CancelCommand on its card");
        assert_eq!(card_of(&fixture, &thread, &post).cancelled, Some(true));
    }

    /// MB-1190: with nothing typed since it opened, one Esc closes a command's form and cancels its card.
    #[gpui::test]
    fn one_esc_closes_an_untouched_forms_card(cx: &mut TestAppContext) {
        let (root, cx, fixture) = window(cx);
        send_from_box(&root, cx, "/browser add spacesheep");
        let post = root.read_with(cx, |r, _| r.sheet.as_ref().and_then(|s| s.secret.as_ref()).and_then(|a| a.post.clone())).expect("its card");
        cx.simulate_keystrokes("escape");
        draw(cx);
        assert!(root.read_with(cx, |r, _| r.sheet.is_none()));
        assert_eq!(fixture.borrow().cancelled, [post]);
    }

    /// MB-1190: refused (or offline) before there's a card: no form, and the line stays in the box with why.
    #[gpui::test]
    fn a_refused_forms_verb_keeps_its_line(cx: &mut TestAppContext) {
        let (root, cx, fixture) = window(cx);
        fixture.borrow_mut().refuse_command = Some("You're offline.".into());
        send_from_box(&root, cx, "/browser add spacesheep");
        assert!(root.read_with(cx, |r, _| r.sheet.is_none()), "no form without its card");
        let (text, error) = root.read_with(cx, |r, cx| (r.reply.read(cx).text(cx), r.reply.read(cx).error().map(str::to_string)));
        assert_eq!((text.as_str(), error.as_deref()), ("/browser add spacesheep", Some("You're offline.")));
        assert!(fixture.borrow().cancelled.is_empty());
    }

    /// MB-1190: a form's verb with more than its label after it (the key, likely) is never posted nor run: it stays in
    /// the box, which says it back without the rest.
    #[gpui::test]
    fn a_key_typed_on_a_forms_line_stays_in_the_box(cx: &mut TestAppContext) {
        let (root, cx, fixture) = window(cx);
        let before = fixture.borrow().runs.len();
        let thread = send_from_box(&root, cx, "/browser add work sk-ant-abc123");
        let posts = next_board::Board::posts(&*fixture.borrow(), &thread);
        assert!(!posts.iter().any(|p| next_board::post_text(p).contains("sk-ant")), "never posted");
        assert_eq!(fixture.borrow().runs.len(), before, "nor run");
        assert!(root.read_with(cx, |r, _| r.sheet.is_none()));
        let (text, error) = root.read_with(cx, |r, cx| (r.reply.read(cx).text(cx), r.reply.read(cx).error().map(str::to_string)));
        assert_eq!(text, "/browser add work sk-ant-abc123", "kept in the box to fix");
        assert_eq!(error.as_deref(), Some("Put the key in the form, not here: /browser add work"));
    }

    /// MB-1190: an older core turns the verb down as only the app's to open: the form opens as before, with no card.
    #[gpui::test]
    fn an_older_core_still_opens_the_form(cx: &mut TestAppContext) {
        let (root, cx, fixture) = window(cx);
        fixture.borrow_mut().refuse_command = Some("Open /browser add in the app to fill in its Test login".into());
        send_from_box(&root, cx, "/browser add spacesheep");
        assert_eq!(root.read_with(cx, |r, _| r.sheet.as_ref().and_then(|s| s.secret.as_ref()).map(|a| a.post.clone())), Some(None));
    }

    /// MB-1190: Try again on a form's card opens the same form for the same card, and the key typed there is stored
    /// for it (CreateSecretVersion's `post`); Done after it doesn't cancel anything.
    #[gpui::test]
    fn try_again_opens_the_form_for_the_same_card(cx: &mut TestAppContext) {
        let (root, cx, fixture) = window(cx);
        let act = next_posts::ctx::CommandAct::TryAgain { ext: "rota".into(), form: "account".into(), label: Some("work".into()), machine: "mac-m4".into() };
        root.update(cx, |r, cx| r.command_act("post_73004", act, None, cx));
        draw(cx);
        let asked = root.read_with(cx, |r, _| r.sheet.as_ref().and_then(|s| s.secret.as_ref()).map(|a| (a.post.clone(), a.label.clone())));
        assert_eq!(asked, Some((Some("post_73004".to_string()), Some("work".to_string()))));
        // the label's filled in: the keys are in the value
        cx.simulate_input("sk-ant-abc123");
        cx.simulate_keystrokes("enter");
        draw(cx);
        assert_eq!(fixture.borrow().acts().last().map(String::as_str), Some("StoreSecret rota.work card post_73004"));
        assert!(fixture.borrow().cancelled.is_empty(), "stored, not cancelled");
    }

    /// MB-1190: a card's Cancel is CancelCommand on its post.
    #[gpui::test]
    fn a_cards_cancel_goes_to_core(cx: &mut TestAppContext) {
        let (root, cx, fixture) = window(cx);
        root.update(cx, |r, cx| r.command_act("post_73001", next_posts::ctx::CommandAct::Cancel, None, cx));
        assert_eq!(fixture.borrow().cancelled, ["post_73001".to_string()]);
    }

    /// gdrive's account form: it signs in by itself, and isn't open.
    fn gdrive() -> ExtensionForm {
        ExtensionForm {
            ext: "gdrive".into(),
            machine: "mac-m4".into(),
            form: next_board::ext_forms::CredentialForm {
                id: "account".into(),
                title: "Google account".into(),
                item: "gdrive.{label}".into(),
                value: Some("(shared:)?1//[A-Za-z0-9_-]{20,512}".into()),
                placeholder: Some("1//0g\u{2026}".into()),
                sign_in: true,
                needed: 1,
                ..Default::default()
            },
        }
    }

    /// MB-1052: `/gdrive add example`: no value to paste, Sign in (Return) starts the form's sign-in, its go link opens in
    /// the browser with OpenSignIn's key (never bare), the sheet says to finish there, and once core says done it says
    /// so; Return then closes it.
    #[gpui::test]
    fn a_form_that_signs_in_by_itself_opens_your_browser_and_says_when_its_done(cx: &mut TestAppContext) {
        let (root, cx, fixture) = window(cx);
        root.update(cx, |r, cx| r.want_credential_form(gdrive(), Some("example".into()), None, cx));
        draw(cx);
        assert_eq!(root.read_with(cx, |r, _| r.sheet.as_ref().and_then(|s| s.secret.as_ref()).map(Asked::shown)), Some(vec![0]), "its label alone");
        assert!(root.read_with(cx, |r, cx| r.credential_ready(&r.sheet_values(cx))));
        cx.simulate_keystrokes("enter");
        draw(cx);
        let hash = next_board::agents_writes::FIXTURE_HASH;
        let acts = fixture.borrow().agents.form_acts.clone();
        assert_eq!(acts, [format!("CreateSignIn gdrive/account example on mac-m4"), format!("OpenSignIn {hash}")]);
        assert_eq!(cx.opened_url(), Some(format!("https://pointman.ai/oauth/go/{hash}?k=key1")), "the keyed link, not the bare one");
        let now = fixture.borrow().agents.form_sign_in.clone().and_then(Result::ok);
        assert_eq!(browser_line(&gdrive(), "Google Drive", now.as_ref()), "Finish in your browser\u{2026}");
        // core finished it in the browser: GetSignIn says done
        if let Some(Ok(s)) = fixture.borrow_mut().agents.form_sign_in.as_mut() {
            (s.state, s.version) = ("done".into(), Some(1));
        }
        draw(cx);
        assert_eq!(root.read_with(cx, |r, _| r.sheet.as_ref().and_then(|s| s.saved.clone())).as_deref(), Some("Signed in to gdrive as example."));
        assert!(root.read_with(cx, |r, _| r.signing.is_none()));
        assert_eq!(root.read_with(cx, |r, _| (r.sheet_go_label(), r.sheet_cancel_label())), (Some("Done  \u{21a9}"), None), "Done alone");
        cx.simulate_keystrokes("enter");
        draw(cx);
        assert!(root.read_with(cx, |r, _| r.sheet.is_none()), "Done");
        assert_eq!(fixture.borrow().agents.form_acts.len(), 2, "nothing more sent");
    }

    /// MB-1052: core's 404 (not your own waiting sign-in) says so in the sheet and opens nothing; Return starts again.
    #[gpui::test]
    fn a_sign_in_that_isnt_yours_says_so_and_return_starts_again(cx: &mut TestAppContext) {
        let (root, cx, fixture) = window(cx);
        root.update(cx, |r, cx| r.want_credential_form(gdrive(), Some("example".into()), None, cx));
        draw(cx);
        fixture.borrow_mut().agents.open_as = Some(next_board::agents_writes::Opening::NotYours);
        cx.simulate_keystrokes("enter");
        draw(cx);
        assert_eq!(cx.opened_url(), None);
        assert_eq!(root.read_with(cx, |r, _| r.sheet.as_ref().and_then(|s| s.error.clone())).as_deref(), Some(ENDED));
        assert!(root.read_with(cx, |r, _| r.signing.is_none()));
        assert_eq!(root.read_with(cx, |r, _| r.sheet_go_label()), Some("Sign in again  \u{21a9}"));
        cx.simulate_keystrokes("enter");
        draw(cx);
        assert_eq!(fixture.borrow().agents.form_acts.iter().filter(|a| a.starts_with("CreateSignIn")).count(), 2, "Sign in again");
        assert!(cx.opened_url().is_some_and(|u| u.ends_with("?k=key1")));
    }

    /// MB-1052: a sign-in's go link in a post opens your browser with OpenSignIn's key; another board's opens as any web
    /// link; a refusal is said on the status line.
    #[gpui::test]
    fn a_go_link_in_a_post_opens_with_its_key(cx: &mut TestAppContext) {
        let (root, cx, fixture) = window(cx);
        let hash = next_board::agents_writes::FIXTURE_HASH;
        let go = format!("https://pointman.ai/oauth/go/{hash}");
        root.update(cx, |r, cx| r.open_link(&go, cx));
        draw(cx);
        assert_eq!(fixture.borrow().agents.form_acts, [format!("OpenSignIn {hash}")]);
        assert_eq!(cx.opened_url(), Some(format!("{go}?k=key1")));
        assert_eq!(root.read_with(cx, |r, _| r.status.clone()), "Finish in your browser\u{2026}");
        fixture.borrow_mut().agents.open_as = Some(next_board::agents_writes::Opening::Failed("offline".into()));
        root.update(cx, |r, cx| r.open_link(&go, cx));
        draw(cx);
        assert_eq!(root.read_with(cx, |r, _| r.status.clone()), "Couldn't open the sign-in: offline. Open its link again to retry.");
        let other = format!("https://other.example/oauth/go/{hash}");
        root.update(cx, |r, cx| r.open_link(&other, cx));
        draw(cx);
        assert_eq!(fixture.borrow().agents.form_acts.len(), 2, "another board's asks nothing");
    }

    /// VEL-231: who else may use it: typing lists the board's members, Return picks one as a chip, Esc closes the list
    /// (not the form); Add sends member ids only, a handle typed in full counting, and one that's no one's stops it.
    #[gpui::test]
    fn who_else_is_picked_from_the_at_list_and_sent_by_id(cx: &mut TestAppContext) {
        let (root, cx, fixture) = window(cx);
        root.update(cx, |r, cx| r.want_credential_form(next_board::ext_forms::fixture().remove(1), None, None, cx));
        draw(cx);
        cx.simulate_input("xai-1");
        cx.simulate_keystrokes("tab");
        cx.simulate_input("vel29-r");
        cx.simulate_keystrokes("enter");
        draw(cx);
        let who = |root: &Entity<Root>, cx: &mut VisualTestContext| root.read_with(cx, |r, _| r.sheet.as_ref().and_then(|s| s.secret.as_ref()).map(|a| (a.who.picks.clone(), a.who.problem.clone())));
        assert_eq!(who(&root, cx), Some((vec![("mem_21026".into(), "vel29-reply".into())], None)), "Return picked it; nothing sent");
        cx.simulate_input("zzz");
        cx.simulate_keystrokes("enter");
        draw(cx);
        assert_eq!(who(&root, cx).and_then(|w| w.1).as_deref(), Some("No one here is @zzz"));
        assert!(!fixture.borrow().acts().iter().any(|a| a.starts_with("StoreSecret")), "nothing sent");
        cx.simulate_keystrokes("backspace backspace backspace");
        cx.simulate_input("velocity");
        cx.simulate_keystrokes("escape");
        draw(cx);
        assert!(root.read_with(cx, |r, _| r.sheet.is_some()), "Esc closed the list, not the form");
        cx.simulate_keystrokes("enter");
        draw(cx);
        assert_eq!(fixture.borrow().acts().last().map(String::as_str), Some("StoreSecret grok.key access mem_21026,mem_20805"));
    }

    /// VEL-231: who's here not read (core out of reach): Add says "Couldn't check who's here." with Retry, never "No one
    /// here", and sends nothing; ⌘R with them in adds.
    #[gpui::test]
    fn who_else_unchecked_offline_then_cmd_r_adds(cx: &mut TestAppContext) {
        let (root, cx, fixture) = window(cx);
        let kept = fixture.borrow_mut().swap_members(vec![]);
        root.update(cx, |r, cx| r.want_credential_form(next_board::ext_forms::fixture().remove(1), None, None, cx));
        draw(cx);
        cx.simulate_input("xai-1");
        cx.simulate_keystrokes("tab");
        cx.simulate_input("velocity");
        cx.simulate_keystrokes("enter");
        draw(cx);
        let problem = root.read_with(cx, |r, _| r.sheet.as_ref().and_then(|s| s.secret.as_ref()).and_then(|a| a.who.problem.clone()));
        assert_eq!(problem.as_deref(), Some(next_reply::access::UNCHECKED));
        assert!(!fixture.borrow().acts().iter().any(|a| a.starts_with("StoreSecret")), "nothing sent");
        fixture.borrow_mut().swap_members(kept);
        cx.simulate_keystrokes("cmd-r");
        draw(cx);
        assert_eq!(fixture.borrow().acts().last().map(String::as_str), Some("StoreSecret grok.key access mem_20805"));
    }

    /// A fixed item's form (grok's key) asks no label: the value, then who else may use it.
    #[gpui::test]
    fn a_fixed_items_form_asks_no_label(cx: &mut TestAppContext) {
        let (root, cx, fixture) = window(cx);
        let board: next_board::SharedBoard = fixture.clone();
        let panes = cx.update(|_, cx| next_panes::view(board, cx));
        let form = next_board::ext_forms::fixture().remove(1);
        root.update(cx, |r, cx| r.want_credential_form(form, None, Some((panes.downgrade(), "pane_1".into(), "key".into())), cx));
        draw(cx);
        assert_eq!(root.read_with(cx, |r, _| r.sheet.as_ref().map(|s| (s.fields.len(), s.at))), Some((2, 0)), "the value, then who else");
        cx.simulate_input("xai-1");
        cx.simulate_keystrokes("enter");
        draw(cx);
        assert_eq!(fixture.borrow().acts().last().map(String::as_str), Some("StoreSecret grok.key"));
    }
}
