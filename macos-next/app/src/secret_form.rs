//! dd-files (VEL-102): the store form for a secret, as the Mac app's SecretSheet (Secrets.swift:252), from a secret
//! ask's Add it: a sheet titled "For @asker" with the name the agent asked for, its value in a field that draws dots,
//! and who else may use it; then Cancel and Store (Return in the value stores it). Store seals it on this Mac to each
//! machine core names (the board's `store_secret`, Swift's VaultWrite) and waits for core: once it's in, the sheet goes
//! and the status says "Stored NAME vN in the vault"; turned down, it stays with core's words. Only sealed copies
//! leave this Mac, and the value is never kept in a draft.
//!
//! VEL-103: the same form for an extension's credential (a pane's credential block, and Machines' Fix later), as
//! Swift's form mode of SecretSheet: Add a <form>, how to get the value, a label when its item has one, the value
//! checked against the form's pattern, what it's stored as, and who else may use it. Once it's in, the pane that asked
//! hears `tap "added"`.
//!
//! A child module of root.rs, so it reaches the window's own fields.

use gpui::{AppContext, Context, Focusable, WeakEntity, Window};
use next_board::ext_forms::ExtensionForm;
use next_board::vault::{SecretDraft, handles};
use next_ui::text_input::TextInput;

use super::Root;
use super::sheets::Kind;

/// The secret the form stores: its name, the ask it answers (its post) and who asked, the thread it came from, and
/// whether it's waiting for core.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Asked {
    pub name: String,
    pub post: Option<String>,
    pub by: Option<String>,
    pub thread: Option<String>,
    pub busy: bool,
    /// VEL-103: an extension's form, whose label and value the sheet asks for (`Kind::Credential`)
    pub form: Option<ExtensionForm>,
    /// the label a pane's credential block gave, filled in
    pub label: Option<String>,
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

/// Its footnote under the value (SecretSheet's), naming who asked.
pub fn footnote(by: Option<&str>) -> String {
    match by {
        Some(b) => format!("Sealed on this device for the machines that may open it. @{b} may use it once it's in, and is told. It's never posted, and nobody gets the value back, you included."),
        None => "Sealed on this device for the machines that may open it. It's never posted, and nobody gets the value back, you included.".into(),
    }
}

impl Root {
    /// A secret ask's Add it (from a thread's posts): the form opens in the next frame, which has the window.
    pub(crate) fn want_secret_form(&mut self, post: &str, name: &str, by: &str, thread: Option<String>, cx: &mut Context<Self>) {
        self.secret_wanted = Some(Asked {
            name: name.to_string(),
            post: Some(post.to_string()),
            by: Some(by.to_string()).filter(|b| !b.is_empty()),
            thread: thread.or_else(|| self.current_thread()),
            busy: false,
            ..Default::default()
        });
        cx.notify();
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

    /// The form over the window, the keys in its value (a credential's: in its label while it has none).
    pub(crate) fn open_secret_form(&mut self, asked: Asked, window: &mut Window, cx: &mut Context<Self>) {
        let kind = if asked.form.is_some() { Kind::Credential } else { Kind::Secret };
        if !self.open_sheet(kind, window, cx) {
            return;
        }
        // a credential's fields as its form wants them: a label only when its item has one, the value under its
        // placeholder, then who else may use it
        let fields = asked.form.as_ref().map(|f| {
            let mut out = vec![];
            if f.form.asks_label() {
                let l = cx.new(|cx| TextInput::new(cx, "Label, like work").plain().prompt(next_reply::looks::prompt));
                if let Some(label) = &asked.label {
                    l.update(cx, |t, cx| t.set_text(label, cx));
                }
                out.push(l);
            }
            let placeholder = f.form.placeholder.clone().unwrap_or_else(|| "Value".into());
            out.push(cx.new(|cx| TextInput::new(cx, &placeholder).plain().prompt(next_reply::looks::prompt).masked()));
            out.push(cx.new(|cx| TextInput::new(cx, "@handles, e.g. @boardsmith").plain().prompt(next_reply::looks::prompt)));
            let at = if f.form.asks_label() && asked.label.is_none() { 0 } else { credential_fields(f).1 };
            (out, at)
        });
        if let Some(s) = self.sheet.as_mut() {
            if let Some((out, at)) = fields {
                window.focus(&out[at].focus_handle(cx));
                s.fields = out;
                s.at = at;
            }
            s.secret = Some(asked);
        }
        cx.notify();
    }

    /// A credential sheet's Add will do: not waiting, a label its form takes, and a value that fits its pattern.
    pub(crate) fn credential_ready(&self, v: &[String]) -> bool {
        let Some(a) = self.sheet.as_ref().and_then(|s| s.secret.as_ref()) else { return false };
        let Some(f) = a.form.as_ref() else { return false };
        let (label_ix, value_ix, _) = credential_fields(f);
        let label = label_ix.and_then(|i| v.get(i)).map(|l| l.trim().to_lowercase()).or_else(|| a.label.clone()).unwrap_or_default();
        let value = v.get(value_ix).map(String::as_str).unwrap_or_default();
        !a.busy && f.form.label_ok(&label) && f.form.accepts(value)
    }

    /// Add: the credential's draft (its vault name from the label), sealed here and sent; the form waits for core's
    /// answer (`follow_secrets`). A label or value that won't do says why and sends nothing.
    pub(crate) fn credential_go(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let v = self.sheet_values(cx);
        let Some(a) = self.sheet.as_ref().and_then(|s| s.secret.clone()) else { return };
        let Some(f) = a.form.clone() else { return };
        if a.busy {
            return;
        }
        let (label_ix, value_ix, who_ix) = credential_fields(&f);
        let label = label_ix.and_then(|i| v.get(i)).map(|l| l.trim().to_lowercase()).or_else(|| a.label.clone()).unwrap_or_default();
        let value = v.get(value_ix).cloned().unwrap_or_default();
        let access = handles(v.get(who_ix).map(String::as_str).unwrap_or_default());
        let draft = match f.draft(&label, &value, access, a.thread.clone()) {
            Ok(d) => d,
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

    /// Store: sealed here and sent; the form waits for core's answer (`follow_secrets`).
    pub(crate) fn secret_go(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let v = self.sheet_values(cx);
        let Some(a) = self.sheet.as_ref().and_then(|s| s.secret.clone()) else { return };
        if a.busy || v.first().is_none_or(|x| x.is_empty()) {
            return;
        }
        let draft = SecretDraft {
            name: a.name.clone(),
            value: v[0].clone(),
            request: a.post.clone(),
            thread: a.thread.clone(),
            access: handles(v.get(1).map(String::as_str).unwrap_or_default()),
        };
        let started = self.board.borrow_mut().store_secret(draft);
        if let Some(s) = self.sheet.as_mut() {
            match started {
                Ok(()) => {
                    s.error = None;
                    if let Some(a) = s.secret.as_mut() {
                        a.busy = true;
                    }
                    self.status = format!("Storing {} in the vault…", a.name);
                    self.secrets_storing.push(a.name.clone());
                }
                Err(why) => s.error = Some(why),
            }
        }
        cx.notify();
    }

    /// Each frame (asset_links.rs): the form an Add it asked for, and what a store came to.
    pub(crate) fn follow_secrets(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(a) = self.secret_wanted.take() {
            self.open_secret_form(a, window, cx);
        }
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
        let ours = self
            .sheet
            .as_ref()
            .is_some_and(|s| matches!(s.kind, Kind::Secret | Kind::Credential) && s.secret.as_ref().is_some_and(|a| a.name == done.name && a.busy));
        let credential = ours && self.sheet.as_ref().is_some_and(|s| s.kind == Kind::Credential);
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
                if credential && let Some((view, pane, block)) = self.credential_for.take() {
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
    use crate::root::sheets::{A_SHEET_ERROR, A_SHEET_FIELD0};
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
            next_ui::a11y::attach_untethered(window, cx, "Pointman Next");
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

    fn add_it(root: &Entity<Root>, cx: &mut VisualTestContext) {
        root.update(cx, |r, cx| r.want_secret_form("post_70007", "linear.work", "patchbay", Some("thr_30003".into()), cx));
        draw(cx);
    }

    /// Every block's ask for linear.work: Add it opens the form for @patchbay, the value drawn and said as dots; Return
    /// stores it (core never hears the value), the form goes, and the status says it's in.
    #[gpui::test]
    fn add_it_opens_the_form_and_return_stores_the_secret(cx: &mut TestAppContext) {
        let (root, cx, fixture) = window(cx);
        add_it(&root, cx);
        assert_eq!(root.read_with(cx, |r, _| (r.sheet.as_ref().map(|s| s.kind), r.sheet_title())), (Some(Kind::Secret), "For @patchbay".to_string()));
        cx.simulate_input("lin_123");
        draw(cx);
        let (role, label, value) = node(cx, A_SHEET_FIELD0).expect("the value's field");
        assert_eq!((role, label.as_str()), (next_ui::accesskit::Role::PasswordInput, "Value"));
        assert_eq!(value, "•••••••", "said as dots, never its words");
        cx.simulate_keystrokes("tab");
        cx.simulate_input("@boardsmith");
        cx.simulate_keystrokes("shift-tab enter");
        draw(cx);
        let acts = fixture.borrow().acts().to_vec();
        assert_eq!(acts.last().map(String::as_str), Some("StoreSecret linear.work for post_70007 access boardsmith"));
        assert!(!acts.iter().any(|a| a.contains("lin_123")), "core never hears the value");
        assert!(root.read_with(cx, |r, _| r.sheet.is_none()), "the form goes");
        assert_eq!(root.read_with(cx, |r, _| r.status.clone()), "Stored linear.work v1 in the vault");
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

    /// Core turning it down: the form stays, with core's words, and Store can go again.
    #[gpui::test]
    fn a_refused_store_keeps_the_form_with_cores_words(cx: &mut TestAppContext) {
        let (root, cx, fixture) = window(cx);
        fixture.borrow_mut().refuse_writes(Some("No machine may open it"));
        add_it(&root, cx);
        cx.simulate_input("lin_123");
        cx.simulate_keystrokes("enter");
        draw(cx);
        assert_eq!(root.read_with(cx, |r, _| r.sheet.as_ref().and_then(|s| s.error.clone())).as_deref(), Some("No machine may open it"));
        assert!(node(cx, A_SHEET_ERROR).is_some(), "said in the tree");
        assert!(root.read_with(cx, |r, cx| r.sheet_can_go(cx)), "Store can go again");
    }
}
