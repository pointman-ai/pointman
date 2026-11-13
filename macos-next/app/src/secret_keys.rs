//! dd-chips (VEL-102): secrets' chips in posts (next-posts' secret.rs, the board's `reveal_secret`), as the Mac's
//! SecretChip and ThreadView's cardKey:
//!
//!   - V on the selected post that has secrets reveals each of its chips, or hides the ones shown
//!   - C on it copies the value shown, marked concealed so clipboard managers leave it out of their history
//!     (SecretCopy)
//!   - a click on a chip reveals it; its Copy copies, its eye hides it
//!
//! V and C are checked before keys.toml's lookup, as A and N on a permission card are (`card_key`), so on such a post
//! C is the chip's. On every other post C is still keys.toml's `post.show_in_call`. (The Mac's keys.toml lookup runs
//! first, so its C there is always Show in Call, and its chip's C is never reached: this is where Next differs.)
//!
//! A child module of root.rs, so it reaches the window's own fields.

use gpui::Context;
use next_board::secrets;
use next_posts::ctx::SecretAct;

use super::Root;

/// What the status line says once a value's copied.
pub const COPIED: &str = "Copied the secret";
/// C with no value shown.
pub const NONE_SHOWN: &str = "Reveal it first: V";

impl Root {
    /// V or C, plain, on the selected post in the open thread when it has secrets. False: another key, or no such post.
    pub(super) fn secret_key(&mut self, ks: &gpui::Keystroke, cx: &mut Context<Self>) -> bool {
        if ks.modifiers.number_of_modifiers() != 0 || !matches!(ks.key.as_str(), "v" | "c") {
            return false;
        }
        let Some(thread) = self.current_thread() else { return false };
        let Some(ix) = self.post_ix else { return false };
        let Some(p) = self.board.borrow().posts(&thread).get(ix).cloned() else { return false };
        let names = secrets::names(&next_board::post_text(&p));
        if names.is_empty() {
            return false;
        }
        if ks.key == "v" {
            self.toggle_secrets(&p.id, &names);
        } else {
            let first_shown = names.iter().find(|n| matches!(self.board.borrow().secret_chip(&p.id, n).phase, secrets::Phase::Shown { .. })).cloned();
            match first_shown {
                Some(name) => self.copy_secret(&p.id, &name, cx),
                None => self.status = NONE_SHOWN.into(),
            }
        }
        self.redraw_posts(cx);
        true
    }

    /// V: each chip of the post shown is hidden, and each other asks (SecretChip's `.secretKey`).
    fn toggle_secrets(&mut self, post: &str, names: &[String]) {
        let b = self.board.borrow();
        for name in names {
            match b.secret_chip(post, name).phase {
                secrets::Phase::Shown { .. } => b.hide_secret(post, Some(name)),
                phase if phase.can_ask() => b.reveal_secret(post, name),
                _ => {}
            }
        }
    }

    /// A chip pressed (a click, VoiceOver's press): its reveal, Copy or Hide.
    pub(crate) fn secret_event(&mut self, post: &str, name: &str, act: SecretAct, cx: &mut Context<Self>) {
        match act {
            SecretAct::Reveal => self.board.borrow().reveal_secret(post, name),
            SecretAct::Hide => self.board.borrow().hide_secret(post, Some(name)),
            SecretAct::Copy => self.copy_secret(post, name, cx),
        }
        self.redraw_posts(cx);
    }

    fn copy_secret(&mut self, post: &str, name: &str, cx: &mut Context<Self>) {
        let value = self.board.borrow().copy_secret(post, name);
        match value {
            Some(v) => {
                copy_concealed(&v, cx);
                self.status = COPIED.into();
            }
            None => self.status = NONE_SHOWN.into(),
        }
    }

    /// Every posts view here drawn again (the thread's, its panels', side threads'): a chip changed.
    fn redraw_posts(&mut self, cx: &mut Context<Self>) {
        let held = self.panels.held.values().filter_map(|h| match h {
            super::panels::Panel::Thread(Some(s)) => s.posts_view.clone(),
            super::panels::Panel::Side(s) => Some(s.posts.clone()),
            _ => None,
        });
        let inside: Vec<_> = self.panels.inside.values().map(|s| s.posts.clone()).collect();
        let views: Vec<_> = self.posts_view.clone().into_iter().chain(held).chain(inside).collect();
        for v in views {
            v.update(cx, |_, cx| cx.notify());
        }
        cx.notify();
    }
}

/// The value on the clipboard, marked concealed (org.nspasteboard.ConcealedType), as SecretCopy does on the Mac; a
/// test's window keeps its own clipboard.
fn copy_concealed(value: &str, cx: &mut gpui::App) {
    #[cfg(all(target_os = "macos", not(test)))]
    {
        use objc2_app_kit::{NSPasteboard, NSPasteboardTypeString};
        use objc2_foundation::{NSArray, NSString};
        let board = NSPasteboard::generalPasteboard();
        let concealed = NSString::from_str("org.nspasteboard.ConcealedType");
        let text = unsafe { NSPasteboardTypeString };
        board.clearContents();
        unsafe { board.declareTypes_owner(&NSArray::from_slice(&[text, &*concealed]), None) };
        board.setString_forType(&NSString::from_str(value), text);
        board.setString_forType(&NSString::from_str(""), &concealed);
        let _ = cx;
    }
    #[cfg(any(not(target_os = "macos"), test))]
    cx.write_to_clipboard(gpui::ClipboardItem::new_string(value.to_string()));
}

#[cfg(test)]
mod tests {
    use gpui::{TestAppContext, VisualTestContext};
    use next_board::Board as _;
    use next_board::secrets::Phase;

    use super::*;
    use crate::root::post_writes::tests::{Fixture, draw, emit, select, status, window};

    fn key(root: &gpui::Entity<Root>, cx: &mut VisualTestContext, k: &str) -> bool {
        let done = cx.update(|window, cx| root.update(cx, |r, cx| r.on_key(&gpui::Keystroke::parse(k).unwrap(), window, cx)));
        draw(cx);
        done
    }

    /// A post in the open thread naming two secrets.
    fn secret_post(root: &gpui::Entity<Root>, cx: &mut VisualTestContext, fixture: &Fixture, thread: &str) -> String {
        let id = fixture.borrow_mut().reply(thread, "Grafana: pointman://secret/GRAFANA_API_KEY, Linear: `pointman://secret/LINEAR_KEY`.").unwrap().id;
        root.update(cx, |r, cx| r.sync_board(cx));
        draw(cx);
        id
    }

    fn phase(fixture: &Fixture, post: &str, name: &str) -> Phase {
        fixture.borrow().secret_chip(post, name).phase
    }

    /// V and C on a selected post with secrets are the chip's, before keys.toml: V reveals each, C copies the first
    /// shown, V again hides them. On a post with none they're not the chip's (C stays Show in Call).
    #[gpui::test]
    fn v_and_c_on_a_selected_post_with_secrets_are_its_chips(cx: &mut TestAppContext) {
        let (root, cx, fixture, thread, decision) = window(cx);
        let post = secret_post(&root, cx, &fixture, &thread);
        select(&root, cx, &fixture, &thread, &decision);
        for k in ["v", "c"] {
            root.update(cx, |r, cx| assert!(!r.secret_key(&gpui::Keystroke::parse(k).unwrap(), cx), "{k} on a post with no secret: keys.toml's"));
        }
        select(&root, cx, &fixture, &thread, &post);
        for k in ["cmd-c", "shift-v", "x"] {
            root.update(cx, |r, cx| assert!(!r.secret_key(&gpui::Keystroke::parse(k).unwrap(), cx), "{k} isn't the chip's"));
        }
        assert!(key(&root, cx, "c"), "C with nothing shown: still the chip's");
        assert_eq!(status(&root, cx), NONE_SHOWN);
        assert!(key(&root, cx, "v"), "V: the chip's");
        let Phase::Shown { value, .. } = phase(&fixture, &post, "GRAFANA_API_KEY") else { panic!("revealed") };
        assert_eq!(value, "stand-in value of GRAFANA_API_KEY");
        assert!(matches!(phase(&fixture, &post, "LINEAR_KEY"), Phase::Shown { .. }), "each of its chips");
        assert!(key(&root, cx, "c"));
        assert_eq!(status(&root, cx), COPIED);
        assert_eq!(cx.update(|_, cx| cx.read_from_clipboard().and_then(|c| c.text())).as_deref(), Some("stand-in value of GRAFANA_API_KEY"), "the first one shown");
        assert!(fixture.borrow().secret_chip(&post, "GRAFANA_API_KEY").copied, "its Copy says Copied");
        assert!(key(&root, cx, "v"), "V again");
        assert_eq!((phase(&fixture, &post, "GRAFANA_API_KEY"), phase(&fixture, &post, "LINEAR_KEY")), (Phase::Hidden, Phase::Hidden), "hidden");
    }

    /// VEL-130: `/secrets list`'s rows copy through this same Copy: C on the picked row puts its value on the
    /// clipboard (asked for, never drawn), the status line says so, and the row's value is let go again.
    #[gpui::test]
    fn a_vault_rows_c_is_a_chips_copy(cx: &mut TestAppContext) {
        let (root, cx, fixture, thread, _) = window(cx);
        let reply = root.read_with(cx, |r, _| r.reply.clone());
        reply.update(cx, |b, cx| {
            b.set_drafts(next_reply::drafts::Drafts::in_memory()); // not your drafts file
            b.open(next_reply::Target::thread(&thread), cx);
            b.focus(cx);
        });
        draw(cx);
        cx.simulate_input("/secrets list");
        // Return runs it (no list is open: an Esc would give the keys back to the posts), Tab gives the rows the keys
        cx.simulate_keystrokes("enter tab c");
        draw(cx);
        assert_eq!(status(&root, cx), COPIED);
        assert_eq!(cx.update(|_, cx| cx.read_from_clipboard().and_then(|c| c.text())).as_deref(), Some("stand-in value of GRAFANA_API_KEY"));
        assert_eq!(phase(&fixture, next_reply::vault::VAULT, "GRAFANA_API_KEY"), Phase::Hidden, "never shown, let go");
    }

    /// A chip's own presses: a click reveals it, Copy copies it, the eye hides it; leaving the thread hides it too.
    #[gpui::test]
    fn a_chips_click_copy_and_hide(cx: &mut TestAppContext) {
        let (root, cx, fixture, thread, _) = window(cx);
        let post = secret_post(&root, cx, &fixture, &thread);
        let ev = |act| next_posts::PostEvent::Secret { post: post.clone(), name: "LINEAR_KEY".into(), act };
        emit(&root, cx, ev(SecretAct::Copy));
        assert_eq!(status(&root, cx), NONE_SHOWN, "nothing shown to copy");
        emit(&root, cx, ev(SecretAct::Reveal));
        assert!(matches!(phase(&fixture, &post, "LINEAR_KEY"), Phase::Shown { .. }));
        assert_eq!(phase(&fixture, &post, "GRAFANA_API_KEY"), Phase::Hidden, "only that chip");
        emit(&root, cx, ev(SecretAct::Copy));
        assert_eq!(cx.update(|_, cx| cx.read_from_clipboard().and_then(|c| c.text())).as_deref(), Some("stand-in value of LINEAR_KEY"));
        emit(&root, cx, ev(SecretAct::Hide));
        assert_eq!(phase(&fixture, &post, "LINEAR_KEY"), Phase::Hidden);
        emit(&root, cx, ev(SecretAct::Reveal));
        let other = root.read_with(cx, |r, _| r.items.iter().position(|i| i.thread.as_deref().is_some_and(|t| t != thread))).expect("another thread");
        root.update(cx, |r, _| r.open_item(other));
        draw(cx);
        assert_eq!(phase(&fixture, &post, "LINEAR_KEY"), Phase::Hidden, "left the thread: hidden");
    }
}
