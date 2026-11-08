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

/// Settings › Advanced's Test board row from how the test board went at launch (next-live's test_board): which, where
/// its token was found, why it isn't open. None: none is set.
pub fn test_board_row(facts: Option<&next_live::test_board::Facts>) -> Option<next_settings::rows::TestBoard> {
    facts.map(|f| next_settings::rows::TestBoard {
        host: f.host.clone(),
        token: f.token.map(|t| t.words().to_string()),
        problem: f.problem.clone(),
    })
}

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

#[cfg(test)]
mod test_board_tests {
    use next_live::test_board::{Facts, Source};

    #[test]
    fn settings_row_says_where_the_token_is_never_the_token() {
        assert_eq!(super::test_board_row(None), None, "none set: Off");
        let open = Facts { host: "test.pointman.network".into(), token: Some(Source::Keychain), problem: None };
        assert_eq!(
            super::test_board_row(Some(&open)),
            Some(next_settings::rows::TestBoard { host: "test.pointman.network".into(), token: Some("Token in the Keychain".into()), problem: None })
        );
        let refused = Facts { host: "james.pointman.network".into(), token: None, problem: Some("james.pointman.network is James's real board: a test board can never be it".into()) };
        let row = super::test_board_row(Some(&refused)).unwrap();
        assert_eq!((row.token, row.problem.as_deref()), (None, refused.problem.as_deref()));
    }
}
