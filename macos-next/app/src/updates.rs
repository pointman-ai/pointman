//! Checking for a newer Pointman Next (next-updates), as the Mac app's MacUpdater and UpdatePrompt do, but checking and
//! prompting only: a check a minute after launch and every four hours (ten minutes after one that failed) while
//! `app.mac.updates` is on, and whenever Check for Updates… (⌃⌘U) asks. A newer build is offered once, quietly: the
//! prompt waits until no key has been pressed for 30 s, no reply is half typed and no other sheet is up. Asked, the
//! prompt shows at once with each step and how it ended. ↩ (OK) or Esc closes it; for a build that's out, they wait
//! 1.2 s after it shows, so a key meant for something else doesn't answer it.
//!
//! A child module of root.rs, so it reaches the window's own fields.

use std::time::{Duration, Instant};

use gpui::{AnyElement, Context, Focusable, FontWeight, Window, div, prelude::*, rems};
use next_reply::looks;
use next_theme::tokens::{Radius, TypeStyle, pt};
use next_theme::palette;
use next_ui::accesskit::{Action as A11yAction, Node, NodeId, Role};
use next_ui::track;
use next_updates::{Button, State, Updater};

use super::Root;

/// the prompt's node ids: 63_000 to 63_099
pub const A_UPDATE: u64 = 63_000;
pub const A_UPDATE_OK: u64 = 63_001;

/// how often a build that's out looks for a quiet moment (MacUpdater's offerWhenQuiet)
const QUIET_POLL: Duration = Duration::from_secs(2);

impl Root {
    /// The checks by themselves from now on: a minute after launch, then every four hours (ten minutes after one that
    /// failed), while `app.mac.updates` is on and this build has a number. main.rs starts it.
    pub fn start_updates(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(next_updates::FIRST).await;
            loop {
                let Ok(feed) = this.update_in(cx, |r, _, cx| {
                    let feed = r.updater.begin_by_itself(jiff::Timestamp::now());
                    r.publish_updates(cx);
                    feed
                }) else {
                    return;
                };
                if let Some(feed) = feed {
                    let read = cx.background_executor().spawn(async move { feed.read() }).await;
                    if this.update_in(cx, |r, window, cx| r.updates_read(read, window, cx)).is_err() {
                        return;
                    }
                }
                let Ok(wait) = this.update_in(cx, |r, _, _| Updater::wait_after(&r.updater.state)) else { return };
                cx.background_executor().timer(wait).await;
            }
        })
        .detach();
    }

    /// Check for Updates… (⌃⌘U): the prompt at once, over any other sheet, with the check's steps and its end.
    pub(super) fn check_updates(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.keymap = false;
        self.jump = None;
        self.refs = None;
        let feed = self.updater.begin(true, jiff::Timestamp::now());
        self.update_shown = Some(Instant::now());
        self.redraw_when_armed(window, cx);
        window.focus(&self.focus);
        self.publish_updates(cx);
        if let Some(feed) = feed {
            cx.spawn_in(window, async move |this, cx| {
                let read = cx.background_executor().spawn(async move { feed.read() }).await;
                let _ = this.update_in(cx, |r, window, cx| r.updates_read(read, window, cx));
            })
            .detach();
        }
        true
    }

    /// A check's end: the state, Settings' rows, and a build that's out offered once it's quiet.
    pub fn updates_read(&mut self, read: Result<Vec<u8>, String>, window: &mut Window, cx: &mut Context<Self>) {
        let offer = self.updater.finish(read);
        self.publish_updates(cx);
        cx.notify();
        if offer {
            self.offer_when_quiet(window, cx);
        }
    }

    /// The prompt, once it's quiet; looked at every 2 s until then, while the build is still out and not shown.
    fn offer_when_quiet(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.offer_if_quiet(window, cx) {
            return;
        }
        cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(QUIET_POLL).await;
                let Ok(done) = this.update_in(cx, |r, window, cx| r.offer_if_quiet(window, cx)) else { return };
                if done {
                    return;
                }
            }
        })
        .detach();
    }

    /// Shows the prompt if it's quiet now. True when there's nothing more to wait for: shown, no longer out, or seen.
    pub fn offer_if_quiet(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.updater.waiting() {
            return true;
        }
        if !next_updates::quiet(self.last_key.elapsed(), self.typing(window, cx), self.sheet_up()) {
            return false;
        }
        self.updater.offer();
        self.update_shown = Some(Instant::now());
        self.redraw_when_armed(window, cx);
        window.focus(&self.focus);
        cx.notify();
        true
    }

    /// Whether something's half typed where the keys are: the reply box with words in it, a field in Today, a
    /// layout's name.
    fn typing(&self, window: &Window, cx: &gpui::App) -> bool {
        let reply = self.reply.read(cx);
        (reply.focus_handle(cx).contains_focused(window, cx) && !reply.text(cx).is_empty())
            || self.today.read(cx).typing(window, cx)
            || self.panels.naming.as_ref().is_some_and(|f| f.focus_handle(cx).is_focused(window))
    }

    /// Whether another sheet or menu is over the window.
    fn sheet_up(&self) -> bool {
        self.keymap || self.jump.is_some() || self.refs.is_some() || self.panels.layout_menu.is_some()
    }

    /// `app.mac.updates` as the board has it now, and Settings' rows (next-settings' `Updates`) as the updater has them.
    pub(super) fn publish_updates(&mut self, cx: &mut Context<Self>) {
        self.updater.automatic = self.board.borrow().mac_updates();
        let u = &self.updater;
        let now = next_settings::rows::Updates { automatic: u.automatic, this_build: u.this_build(), status: u.status(), footer: u.footer() };
        if cx.try_global::<next_settings::rows::Updates>() != Some(&now) {
            cx.set_global(now);
        }
    }

    /// The prompt drawn again once its wait is over, so OK shows it answers without a key or the pointer moving first.
    fn redraw_when_armed(&self, window: &mut Window, cx: &mut Context<Self>) {
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(next_updates::ARM_AFTER).await;
            let _ = this.update_in(cx, |_, _, cx| cx.notify());
        })
        .detach();
    }

    /// Whether ↩ and Esc answer the prompt yet: a build that's out waits 1.2 s after it shows; the rest answer at once.
    fn update_armed(&self) -> bool {
        !matches!(self.updater.state, State::Out(_)) || self.update_shown.is_some_and(|t| t.elapsed() >= next_updates::ARM_AFTER)
    }

    /// The prompt closes: OK, Hide or Esc.
    fn close_update(&mut self, cx: &mut Context<Self>) {
        self.updater.close();
        self.update_shown = None;
        self.publish_updates(cx);
    }

    /// A key while the prompt is up: ↩ (OK) and Esc close it once it's armed; ⌘ keys go on to the window; the rest stop
    /// here.
    pub(super) fn update_key(&mut self, ks: &gpui::Keystroke, cx: &mut Context<Self>) -> bool {
        let plain = ks.modifiers.number_of_modifiers() == 0;
        match ks.key.as_str() {
            "escape" if plain => {
                if self.update_armed() {
                    self.close_update(cx);
                }
            }
            "enter" if plain => {
                if self.update_armed() && self.updater.button() == Button::Ok {
                    self.close_update(cx);
                }
            }
            _ if ks.modifiers.platform => return false,
            _ => return true,
        }
        cx.notify();
        true
    }

    /// The prompt over the window, while it's up (UpdatePrompt).
    pub(super) fn update_element(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.updater.prompting {
            return None;
        }
        let p = palette(cx).clone();
        let label = match self.updater.button() {
            Button::Ok => "OK",
            Button::Hide => "Hide",
        };
        let armed = self.update_armed();
        // OK: the default button, filled as Tokens.swift's inkButton once its keys answer; Hide: a plain one
        let primary = matches!(self.updater.button(), Button::Ok);
        let button = div()
            .id("update-ok")
            .relative()
            .px(pt(10.))
            .py(pt(3.))
            .rounded(pt(Radius::CHIP))
            .text_size(TypeStyle::Body.rems())
            .when(primary && armed, |d| d.bg(p.highlight).text_color(p.top))
            .when(!primary || !armed, |d| d.bg(looks::quaternary(&p)))
            .when(armed, |d| d.cursor_pointer())
            .when(!armed, |d| d.text_color(p.dim))
            .child(track(&self.rects, A_UPDATE_OK))
            .child(label)
            .on_click(cx.listener(|r, _, _, cx| {
                if r.update_armed() {
                    r.close_update(cx);
                    cx.notify();
                }
            }));
        let sheet = div()
            .id("update-prompt")
            .relative()
            .w(pt(460.))
            .mt(rems(2.))
            .p(pt(22.))
            .flex()
            .flex_col()
            .gap(pt(18.))
            .rounded_lg()
            .border_1()
            .border_color(p.edge)
            .bg(p.top)
            .shadow_lg()
            .child(track(&self.rects, A_UPDATE))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(pt(8.))
                    .child(div().text_size(TypeStyle::Headline.rems()).font_weight(FontWeight::SEMIBOLD).child(self.updater.title()))
                    .child(div().text_size(TypeStyle::Body.rems()).text_color(p.dim).child(self.updater.detail())),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .child(div().flex_1().text_size(TypeStyle::Caption.rems()).font_weight(FontWeight::MEDIUM).text_color(p.dim).when(self.updater.busy(), |d| d.child("Checking…")))
                    .child(button),
            );
        // its own height, at the top: not stretched to the window's foot
        Some(div().absolute().top_0().left_0().size_full().flex().justify_center().items_start().child(sheet).into_any_element())
    }

    /// The prompt's nodes, while it's up: a dialog with its title and words, and its button.
    pub(super) fn update_nodes(&self, nodes: &mut Vec<(NodeId, Node)>) -> Option<NodeId> {
        if !self.updater.prompting {
            return None;
        }
        let rects = self.rects.borrow();
        let mut kids = vec![];
        if let Some(b) = rects.get(&A_UPDATE_OK) {
            let mut n = Node::new(Role::Button);
            n.set_label(match self.updater.button() {
                Button::Ok => "OK",
                Button::Hide => "Hide",
            });
            n.set_author_id("update-ok");
            n.add_action(A11yAction::Click);
            if !self.update_armed() {
                n.set_disabled();
            }
            n.set_bounds(next_ui::arect(*b));
            nodes.push((NodeId(A_UPDATE_OK), n));
            kids.push(NodeId(A_UPDATE_OK));
        }
        let mut dialog = Node::new(Role::Dialog);
        dialog.set_label(self.updater.title());
        dialog.set_description(self.updater.detail());
        dialog.set_author_id("update-prompt");
        if let Some(b) = rects.get(&A_UPDATE) {
            dialog.set_bounds(next_ui::arect(*b));
        }
        dialog.set_children(kids);
        nodes.push((NodeId(A_UPDATE), dialog));
        Some(NodeId(A_UPDATE))
    }

    /// OK from the accessibility tree.
    pub(super) fn update_click(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.updater.prompting || !self.update_armed() {
            return false;
        }
        self.close_update(cx);
        true
    }
}
