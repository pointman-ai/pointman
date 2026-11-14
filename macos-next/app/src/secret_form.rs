//! dd-files (VEL-102): the store form for a secret, as the Mac app's SecretSheet (Secrets.swift:252), from a secret
//! ask's Add it: a sheet titled "For @asker" with the name the agent asked for, its value in a field that draws dots,
//! and who else may use it; then Cancel and Store (Return in the value stores it). Store seals it on this Mac to each
//! machine core names (the board's `store_secret`, Swift's VaultWrite) and waits for core: once it's in, the sheet goes
//! and the status says "Stored NAME vN in the vault"; turned down, it stays with core's words. Only sealed copies
//! leave this Mac, and the value is never kept in a draft.
//!
//! A child module of root.rs, so it reaches the window's own fields.

use gpui::{Context, Window};
use next_board::vault::{SecretDraft, handles};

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
        });
        cx.notify();
    }

    /// The form over the window, the keys in its value.
    pub(crate) fn open_secret_form(&mut self, asked: Asked, window: &mut Window, cx: &mut Context<Self>) {
        if !self.open_sheet(Kind::Secret, window, cx) {
            return;
        }
        if let Some(s) = self.sheet.as_mut() {
            s.secret = Some(asked);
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
        // VEL-105: only the answers to this window's own stores; Settings' New Secret… takes its own (mcp_form.rs)
        let done = {
            let mut b = self.board.borrow_mut();
            self.secrets_storing.iter().find_map(|n| b.take_secret_stored_named(n))
        };
        let Some(done) = done else { return };
        if let Some(at) = self.secrets_storing.iter().position(|n| *n == done.name) {
            self.secrets_storing.remove(at);
        }
        let ours = self.sheet.as_ref().is_some_and(|s| s.kind == Kind::Secret && s.secret.as_ref().is_some_and(|a| a.name == done.name && a.busy));
        match done.result {
            Ok(made) => {
                if ours {
                    // the value goes with the form
                    if let Some(f) = self.sheet.as_ref().and_then(|s| s.fields.first().cloned()) {
                        f.update(cx, |f, cx| f.set_text("", cx));
                    }
                    self.close_sheet(window, cx);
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
