//! The keys-smoke for Pointman Next (VEL-49): each scenario of the SwiftUI app's keys-smoke
//! (macos/Tools/keys-smoke) as a GPUI test that presses real keystrokes into the app's `Root`, over the fixture board,
//! with the key monitor installed as main.rs installs it.
//!
//! A scenario whose screen or action isn't in Next yet is `#[ignore = "needs <screen>"]`, so `cargo test` counts
//! what's missing: `cargo test -p next-keys-smoke -- --include-ignored` runs those too, and they fail with what's
//! missing. `SCENARIOS.md` lists every scenario: its key, where the focus starts, what must happen.
//!
//! The app is a binary crate: its window and the modules it uses are compiled in here from app/src by path, so these
//! tests drive the app's own code. A module the window starts to use goes on this list too.

#![allow(dead_code)]

#[path = "../../../app/src/menus.rs"]
mod menus;
#[path = "../../../app/src/root.rs"]
mod root;
#[path = "../../../app/src/sidebar.rs"]
mod sidebar;
#[path = "../../../app/src/thread.rs"]
mod thread;

#[cfg(test)]
mod harness;
#[cfg(test)]
mod scenarios;
