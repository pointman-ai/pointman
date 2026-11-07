//! Pointman Next's window as a library: the window (root.rs), the sidebar's rows (sidebar.rs), the menu bar (menus.rs),
//! the terminals (terminals.rs) and the thread-and-terminal layout (layout.rs), and the key monitor. main.rs opens it;
//! next-keys-smoke drives it over the fixture board.

/// the latency bench (`--features bench`): main.rs runs it
#[cfg(feature = "bench")]
pub mod bench;
pub mod columns;
pub mod kept;
pub mod layout;
pub mod links;
pub mod menus;
pub mod root;
pub mod sidebar;
pub mod terminals;
pub mod warm;
pub mod thread;

#[cfg(test)]
mod esc_rule;

use gpui::{App, Entity, Subscription, WindowId};

use crate::root::Root;

/// Every key pressed in the main window goes to its key monitor (`Root::on_key`) first, before the window's own
/// actions. Only the main window's keys: another window (Settings) has keys of its own, and j there is its, not the
/// sidebar's.
pub fn monitor_keys(root: Entity<Root>, window: WindowId, cx: &mut App) -> Subscription {
    cx.intercept_keystrokes(move |ev, w, cx| {
        if w.window_handle().window_id() != window {
            return;
        }
        let ks = ev.keystroke.clone();
        if root.update(cx, |r, cx| r.on_key(&ks, w, cx)) {
            cx.stop_propagation();
        }
    })
}
