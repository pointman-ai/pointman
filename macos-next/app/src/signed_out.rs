//! "Signed out: sign in again" (VEL-87). Core refused the board's token and the Keychain had no other
//! (`Board::signed_out`, pointman-client's auth.rs): a bar under the toolbar says so for as long as it is, rather than
//! the board going quiet. On `[board] url` its Sign In opens the pairing sheet (sheets.rs); once that's kept a new
//! token the board takes it (`Board::sign_in_again`) and carries on, with no relaunch.
//!
//! A child module of root.rs, so it reaches the window's own fields.

use std::sync::Arc;

use gpui::{AnyElement, Context, Window, div, prelude::*};
use next_reply::looks;
use next_theme::palette;
use next_theme::tokens::{Radius, Shell, Space, TypeStyle, Typed, pt};
use next_ui::accesskit::{Action as A11yAction, Node, NodeId, Role};
use next_ui::{arect, track};

use super::Root;

/// the bar's rects: 64_100 to 64_109
pub const A_SIGNED_OUT: u64 = 64_100;
pub const A_SIGNED_OUT_SIGN_IN: u64 = 64_101;

pub const WORDS: &str = "Signed out: sign in again";
/// what the status line says once the board has taken the new token
pub const SIGNED_IN_AGAIN: &str = "Signed in again";

impl Root {
    /// The bar while the board is signed out; Sign In on it for `[board] url`.
    pub(super) fn signed_out_element(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.board.borrow().signed_out() {
            return None;
        }
        let p = palette(cx).clone();
        let board = self.sign_in_board();
        let bar = div()
            .id("signed-out")
            .occlude()
            .flex()
            .items_center()
            .gap(pt(Space::S))
            .px(pt(14.))
            .py(pt(Space::S))
            .rounded_full()
            .bg(p.surface)
            .border_1()
            .border_color(p.edge)
            .shadow_md()
            .typed(TypeStyle::Callout, &p)
            .text_color(p.text)
            .child(track(&self.rects, A_SIGNED_OUT))
            .child(WORDS)
            .when_some(board, |d, url| {
                d.child(
                    div()
                        .id("signed-out-sign-in")
                        .relative()
                        .px(pt(10.))
                        .py(pt(3.))
                        .rounded(pt(Radius::CHIP))
                        .bg(looks::control_fill(&p))
                        .cursor_pointer()
                        .child(track(&self.rects, A_SIGNED_OUT_SIGN_IN))
                        .child("Sign In")
                        .on_click(cx.listener(move |r, _, window, cx| {
                            r.open_sign_in(url.clone(), Arc::new(next_live::sign_in::ThisMac), window, cx);
                            cx.notify();
                        })),
                )
            });
        Some(
            div()
                .absolute()
                .top(pt(Shell::TOOLBAR + Space::S))
                .left_0()
                .right_0()
                .flex()
                .justify_center()
                .child(bar)
                .into_any_element(),
        )
    }

    /// `[board] url`, when Sign In can open its pairing sheet.
    fn sign_in_board(&self) -> Option<String> {
        self.settings.board_url.clone().filter(|u| !u.trim().is_empty())
    }

    /// The bar's nodes while it shows: a status with its words, and Sign In as a button that presses.
    pub(super) fn signed_out_nodes(&self, nodes: &mut Vec<(NodeId, Node)>) -> Option<NodeId> {
        if !self.board.borrow().signed_out() {
            return None;
        }
        let rects = self.rects.borrow();
        let mut kids = vec![];
        if self.sign_in_board().is_some() {
            let mut b = Node::new(Role::Button);
            b.set_label("Sign In");
            b.set_author_id("signed-out-sign-in");
            b.add_action(A11yAction::Click);
            if let Some(r) = rects.get(&A_SIGNED_OUT_SIGN_IN) {
                b.set_bounds(arect(*r));
            }
            nodes.push((NodeId(A_SIGNED_OUT_SIGN_IN), b));
            kids.push(NodeId(A_SIGNED_OUT_SIGN_IN));
        }
        let mut bar = Node::new(Role::Status);
        bar.set_label(WORDS);
        bar.set_author_id("signed-out");
        if let Some(r) = rects.get(&A_SIGNED_OUT) {
            bar.set_bounds(arect(*r));
        }
        bar.set_children(kids);
        nodes.push((NodeId(A_SIGNED_OUT), bar));
        Some(NodeId(A_SIGNED_OUT))
    }

    /// Sign In pressed from the tree: its sheet opens on the next draw, where there's a window.
    pub(super) fn signed_out_press(&mut self) -> bool {
        let pressable = self.board.borrow().signed_out() && self.sign_in_board().is_some();
        if pressable {
            self.deferred = Some(A_SIGNED_OUT_SIGN_IN);
        }
        pressable
    }

    /// A press waiting for the draw: Sign In's sheet. False: not this bar's.
    pub(super) fn signed_out_act(&mut self, node: u64, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if node != A_SIGNED_OUT_SIGN_IN {
            return false;
        }
        if let Some(url) = self.sign_in_board() {
            self.open_sign_in(url, Arc::new(next_live::sign_in::ThisMac), window, cx);
        }
        true
    }

    /// Signed in from the sheet: a signed-out board takes the token kept just now. True when it did (no relaunch).
    pub(super) fn signed_in_again(&mut self) -> bool {
        let signed_out = self.board.borrow().signed_out();
        signed_out && self.board.borrow_mut().sign_in_again()
    }
}
