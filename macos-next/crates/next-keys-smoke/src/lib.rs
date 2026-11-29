//! The keys-smoke for Pointman Next (VEL-49): each scenario of the SwiftUI app's keys-smoke
//! (macos/Tools/keys-smoke) as a GPUI test that presses real keystrokes into the app's `Root`, over the fixture board,
//! with the key monitor installed as main.rs installs it.
//!
//! A scenario whose screen or action isn't in Next yet is `#[ignore = "needs <screen>"]`, so `cargo test` counts
//! what's missing: `cargo test -p next-keys-smoke -- --include-ignored` runs those too, and they fail with what's
//! missing. `SCENARIOS.md` lists every scenario: its key, where the focus starts, what must happen.
//!
//! The app's window is the app's library (`pointman_next`, app/src/lib.rs): its modules are re-exported here so the
//! scenarios name them as the app does (`crate::root`, `crate::sidebar`).

pub use pointman_next::{menus, root, sidebar, thread};

#[cfg(test)]
mod harness;
#[cfg(test)]
mod scenarios;
#[cfg(test)]
mod signed_out;
