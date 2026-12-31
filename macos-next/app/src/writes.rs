//! Board writes from the window (VEL-46), as the Mac app does them: ⇧P pins the selected post (post.pin), ⌥⇧P pins a
//! side thread's first post with its side thread (post.pin_side), and again unpins either (PostPins.swift's
//! `PinKeys.press`); F follows the selected post's side thread, or stops (post.follow; ThreadView.swift's
//! `toggleFollow`), as does the Follow in a side thread's header; Unpin in Pinned; the banner's Stop.
//!
//! Each shows at once and goes to core after (next_board::writes). A pin or an unpin offers Undo for 5 s in a toast
//! over the window's foot (Swift's MoveToast, `pins-undo`). Every poll the window takes the writes core turned down,
//! each put back already, and says the newest in its status line, in core's words ("Couldn't pin it: …"); a Stop
//! turned down says so on the banner too, as Swift's does under its words, and Traces kept for or one of your settings
//! turned down ("Couldn't save that: …") says so in Settings too, under its page.
//!
//! A child module of root.rs, so it reaches the window's own fields.

use std::time::{Duration, Instant};

use gpui::{AnyElement, Context, div, prelude::*, rems};
use next_theme::palette;
use next_theme::tokens::{Parts, pt};
use next_ui::accesskit::{Action, Node, NodeId, Role};
use next_ui::{arect, track};

use super::Root;

/// the toast's node ids: 69_000 to 69_099
pub const A_TOAST: u64 = 69_000;
pub const A_TOAST_UNDO: u64 = 69_001;

/// how long Undo is offered (Swift's `undoFor`)
pub const UNDO_FOR: Duration = Duration::from_secs(5);

/// A file's share or deletion, or a request of the Mac from its page, turned down ("Couldn't share it: …", "Couldn't
/// delete it: …", "Couldn't ask the Mac: …"): Files' line.
fn file_line(l: &str) -> bool {
    [next_board::SHARE_REFUSED, next_board::DELETE_REFUSED, next_board::REQUEST_REFUSED]
        .iter()
        .any(|s| l.strip_prefix(s).is_some_and(|r| r.starts_with(':')))
}

/// A workflow's switch or deletion turned down ("Couldn't switch canary off: …", "Couldn't delete canary: …"),
/// not a file's "Couldn't delete it: …", which starts the same way.
fn workflow_line(l: &str) -> bool {
    use next_board::workflow_writes::{DELETE_REFUSED, SWITCH_REFUSED};
    !file_line(l) && (l.starts_with(SWITCH_REFUSED) || l.starts_with(DELETE_REFUSED))
}

/// The pin or unpin Undo would take back.
#[derive(Clone, Debug, PartialEq)]
pub struct PinUndo {
    pub post: String,
    /// as it was: None not pinned, Some(true) with its side thread
    pub was: Option<bool>,
    /// as the write left it
    pub now: Option<bool>,
    pub at: Instant,
}

impl PinUndo {
    /// What the toast says (Swift's `Undo.said`).
    pub fn said(&self) -> &'static str {
        match self.now {
            Some(false) => "Pinned",
            Some(true) => "Pinned with its thread",
            None => "Unpinned",
        }
    }
}

/// What ⇧P or ⌥⇧P asks of a post: pinned this way (Some(side)) or not (None); Err: the words saying why not.
pub fn pin_wanted(id: &str, now: Option<bool>, has_side: bool, side_reply: bool) -> Result<Option<bool>, String> {
    match id {
        "post.pin" => Ok(if now.is_none() { Some(false) } else { None }),
        _ if has_side && !side_reply => Ok(if now == Some(true) { None } else { Some(true) }),
        _ => Err("Only a thread's first post pins with it: ⇧P pins this one".into()),
    }
}

impl Root {
    /// ⇧P or ⌥⇧P on `post` (a side thread's reply when `side_reply`; `has_side`: it has a side thread, or is the root
    /// of the one it's shown in). True: it was one of them.
    pub(super) fn pin_key(&mut self, id: &str, post: &str, has_side: bool, side_reply: bool, cx: &mut Context<Self>) -> bool {
        if !matches!(id, "post.pin" | "post.pin_side") {
            return false;
        }
        let now = self.board.borrow().pinned(post);
        match pin_wanted(id, now, has_side, side_reply) {
            Ok(want) => self.set_pin(post, want, true, cx),
            Err(why) => self.status = why,
        }
        cx.notify();
        true
    }

    /// Pins the post (Some(side)) or unpins it (None) at once; core after. `undo`: offer Undo (false: Undo's own).
    pub(super) fn set_pin(&mut self, post: &str, want: Option<bool>, undo: bool, cx: &mut Context<Self>) {
        let was = self.board.borrow().pinned(post);
        if was == want {
            return;
        }
        let done = match want {
            Some(side) => self.board.borrow_mut().pin_post(post, side),
            None => self.board.borrow_mut().unpin_post(post),
        };
        match done {
            Ok(()) => {
                self.pin_undo = undo.then(|| PinUndo { post: post.to_string(), was, now: want, at: Instant::now() });
                self.status.clear();
                self.reload_pinned(cx);
            }
            Err(why) => self.status = why,
        }
        cx.notify();
    }

    /// Undo in the toast: back as it was, core told after the act's own call.
    pub(super) fn undo_pin(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(u) = self.pin_undo.take() else { return false };
        self.set_pin(&u.post, u.was, false, cx);
        true
    }

    /// An emoji tapped on a post (its quick reactions on hover, or a reaction under it), VEL-74: yours on if it wasn't,
    /// off if it was, drawn at once and core told after. Refused here (a thread Next may not write in) or by core
    /// later (`sync_writes`), the status line says why, in core's words; nothing goes quietly.
    pub(crate) fn react(&mut self, post: &str, emoji: &str, cx: &mut Context<Self>) {
        let done = self.board.borrow_mut().react(post, emoji);
        match done {
            Ok(_) => self.posts_stale = true,
            Err(why) => self.status = why,
        }
        cx.notify();
    }

    /// MB-1056: a sign-in card's Ask for a new link: `text` (it @mentions the agent that asked) as a reply in `post`'s
    /// thread, in `thread`.
    pub(crate) fn ask_new_link(&mut self, thread: Option<String>, post: &str, text: &str, cx: &mut Context<Self>) {
        let Some(thread) = thread else { return };
        let root = self.board.borrow().post_in_thread(post).unwrap_or_else(|| post.to_string());
        let out = next_board::Outgoing { text: text.into(), in_thread: Some(root), ..Default::default() };
        let sent = self.board.borrow_mut().send(&thread, out);
        match sent {
            Ok(_) => {
                self.posts_stale = true;
                self.status = "Asked for a new link".into();
            }
            Err(why) => self.status = why.0,
        }
        cx.notify();
    }

    /// The Pinned panels read the board again, and the posts draw their pins again.
    fn reload_pinned(&mut self, cx: &mut Context<Self>) {
        for p in self.panels.held.values() {
            if let super::panels::Panel::Pinned(v) = p {
                v.update(cx, |v, cx| v.reload(cx));
            }
        }
        self.posts_stale = true;
    }

    /// F (post.follow), or Follow in a side thread's header: follows `root`'s side thread, or stops.
    pub(super) fn toggle_follow(&mut self, root: &str, cx: &mut Context<Self>) -> bool {
        let Some(on) = self.board.borrow().following(root) else {
            self.status = "Your follows haven't loaded yet".into();
            cx.notify();
            return true;
        };
        let done = self.board.borrow_mut().follow(root, !on);
        self.status = match done {
            Ok(()) if on => "Stopped following its thread".into(),
            Ok(()) => "Following its thread: replies come to your inbox".into(),
            Err(why) => why,
        };
        cx.notify();
        true
    }

    /// The banner's Stop: the grant ends at once (the banner goes), core after.
    pub(super) fn stop_banner(&mut self, pane: &str, cx: &mut Context<Self>) {
        self.banner_problem = None;
        if let Err(why) = self.board.borrow_mut().stop_control(pane) {
            self.banner_problem = Some(format!("Couldn't stop it: {why}"));
        }
        self.sync_banner(cx);
        cx.notify();
    }

    /// Every poll: the writes core turned down (each put back already), the newest said; Undo once its time is up.
    pub(super) fn sync_writes(&mut self, cx: &mut Context<Self>) {
        let refused = self.board.borrow_mut().take_refused();
        if let Some(last) = refused.last() {
            if let Some(stop) = refused.iter().rev().find(|l| l.starts_with("Couldn't stop it")) {
                // the grant's back: so is the banner, saying why
                self.banner_problem = Some(stop.clone());
                self.sync_banner(cx);
            }
            self.status = last.clone();
            // dd-calls (VEL-109): a start turned down says why in Start a Call…'s picker, which stays up (calls.rs)
            if let Some(line) = refused.iter().rev().find(|l| l.starts_with(super::calls::START_REFUSED)) {
                self.call_start_refused(line);
            }
            // a task's move or a plan's end put back: Projects says why where its Undo was, and reads it again
            if let (Some(p), Some(line)) = (self.projects.clone(), refused.iter().rev().find(|l| l.starts_with("Couldn't move ") || l.starts_with("Couldn't undo "))) {
                p.update(cx, |v, cx| v.refused(line, cx));
            }
            // Traces kept for or one of your settings put back: Settings says why too, as Swift's says under its row
            if let Some(w) = self.settings_window.and_then(|w| w.downcast::<next_settings::SettingsView>()) {
                for line in refused.iter().filter(|l| l.starts_with(next_board::TRACES_REFUSED) || l.starts_with(next_board::CONFIG_REFUSED)) {
                    let _ = w.update(cx, |v, _, cx| v.refused(line.clone(), cx));
                }
            }
            // a workflow's switch or delete put back: Workflows says why at its foot, its rows as they are again
            if let Some(line) = refused.iter().rev().find(|l| workflow_line(l)) {
                for w in self.workflows_views() {
                    w.update(cx, |v, cx| v.refused(line.clone(), cx));
                }
            }
            // a file's share or deletion put back: Files says why and reads its list and the file again
            if let Some(f) = self.files.clone() {
                for line in refused.iter().filter(|l| file_line(l)) {
                    f.update(cx, |v, cx| v.refused(line.clone(), cx));
                }
            }
            // a pin put back: Undo would undo what's no longer there
            if refused.iter().any(|l| l.starts_with("Couldn't pin") || l.starts_with("Couldn't unpin")) {
                self.pin_undo = None;
            }
            self.reload_pinned(cx);
            cx.notify();
        }
        if self.pin_undo.as_ref().is_some_and(|u| u.at.elapsed() >= UNDO_FOR) {
            self.pin_undo = None;
            cx.notify();
        }
    }

    /// The toast while Undo is offered: what was done, and Undo.
    pub(super) fn toast_element(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let u = self.pin_undo.as_ref()?;
        let p = palette(cx).clone();
        let undo = div()
            .id("pins-undo")
            .relative()
            .px_2()
            .rounded_md()
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .text_color(p.accent)
            .cursor_pointer()
            .child(track(&self.rects, A_TOAST_UNDO))
            .child("Undo")
            .on_click(cx.listener(|r, _, _, cx| {
                r.undo_pin(cx);
            }));
        Some(
            div()
                .absolute()
                .bottom(rems(1.0))
                // clear of the keyboard hints
                .when(self.look.hints, |d| d.mb(pt(Parts::PANEL_STRIP)))
                .left_0()
                .right_0()
                .flex()
                .justify_center()
                .child(
                    div()
                        .relative()
                        .flex()
                        .items_center()
                        .gap_3()
                        .px_3()
                        .py_1()
                        .rounded_full()
                        .bg(p.surface)
                        .border_1()
                        .border_color(p.warm)
                        .shadow_md()
                        .child(track(&self.rects, A_TOAST))
                        .child(div().text_color(p.warm).child("📌"))
                        .child(u.said())
                        .child(undo),
                )
                .into_any_element(),
        )
    }

    /// The toast's nodes: a status with Undo in it.
    pub(super) fn toast_nodes(&self, nodes: &mut Vec<(NodeId, Node)>) -> Option<NodeId> {
        let u = self.pin_undo.as_ref()?;
        let rects = self.rects.borrow();
        let mut undo = Node::new(Role::Button);
        undo.set_label("Undo");
        undo.set_author_id("pins-undo");
        // pressable from outside the window, as Swift's Undo button is (the tree's press reaches `act`)
        undo.add_action(Action::Click);
        if let Some(b) = rects.get(&A_TOAST_UNDO) {
            undo.set_bounds(arect(*b));
        }
        nodes.push((NodeId(A_TOAST_UNDO), undo));
        let mut toast = Node::new(Role::Status);
        toast.set_label(u.said());
        toast.set_children(vec![NodeId(A_TOAST_UNDO)]);
        if let Some(b) = rects.get(&A_TOAST) {
            toast.set_bounds(arect(*b));
        }
        nodes.push((NodeId(A_TOAST), toast));
        Some(NodeId(A_TOAST))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_files_refused_line_goes_to_files_and_a_workflows_to_workflows() {
        let file = "Couldn't delete it: only its uploader or an admin can delete it";
        assert!(file_line(file) && !workflow_line(file));
        assert!(file_line("Couldn't share it: no such thread") && !workflow_line("Couldn't share it: no such thread"));
        let asked = "Couldn't ask the Mac: no machine can publish";
        assert!(file_line(asked) && !workflow_line(asked), "a request from a file's page: Files'");
        // a workflow whose name starts with "it" is still a workflow's
        for wf in ["Couldn't delete Canary fired: canary isn't archived: archive it first", "Couldn't delete items sync: archive it first", "Couldn't switch canary off: changed since"] {
            assert!(workflow_line(wf) && !file_line(wf), "{wf}");
        }
    }

    #[test]
    fn shift_p_pins_or_unpins_and_opt_shift_p_only_a_side_threads_first_post() {
        // ⇧P: pins one that isn't, unpins one that is (either way)
        assert_eq!(pin_wanted("post.pin", None, false, false), Ok(Some(false)));
        assert_eq!(pin_wanted("post.pin", Some(true), true, false), Ok(None));
        // ⌥⇧P: a side thread's root pins with it, and again unpins; one pinned alone moves to with its side thread
        assert_eq!(pin_wanted("post.pin_side", None, true, false), Ok(Some(true)));
        assert_eq!(pin_wanted("post.pin_side", Some(true), true, false), Ok(None));
        assert_eq!(pin_wanted("post.pin_side", Some(false), true, false), Ok(Some(true)));
        // on a post with no side thread, or a reply in one: says what to press
        let why = pin_wanted("post.pin_side", None, false, false).unwrap_err();
        assert!(why.starts_with("Only a thread's first post pins with it"), "{why}");
        assert!(pin_wanted("post.pin_side", None, true, true).is_err(), "a reply isn't a root");
    }
}
