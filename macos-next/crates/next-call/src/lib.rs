//! Calls in Pointman Next (VEL-109; docs/dev/calls.md), as the Swift Mac app has them. Everything here draws from the
//! Board (`calls()`, the acts, `call_feed`): the store and the words are next-board's (calls.rs, call_room.rs), the
//! sound and the paths are next-call-media's. A file a part:
//!
//! - `start`: Start a Call…'s agent picker (CallStart.swift), from the thread's Call button, the Thread menu and ⇧⌘H
//! - `bar`: the call bar in the sidebar's foot, and the toolbar's pill while the sidebar is hidden (CallCard.swift's
//!   CallBar)
//! - `pane`: a call's panel beside its thread (PaneCallView.swift): its status, faces, captions, what's shown, the
//!   controls and the call.* keys, the invite picker

pub mod bar;
pub mod pane;
pub mod start;
