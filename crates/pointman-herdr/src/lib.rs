//! pointman-herdr: the Message Board node's client for herdr's socket API (herdr 0.9, protocol 22).
//!
//! herdr is a server that owns terminals: workspaces, tabs and panes, with coding agents
//! recognised in them. The node keeps every agent session in a herdr pane so sessions outlive
//! the node (docs/dev/arch-prd.md, step 3, "Sessions that persist").
//!
//! - [`socket`]: where a session's socket is (`~/.config/herdr/sessions/<name>/herdr.sock`).
//! - [`frame`]: the wire: newline-delimited JSON, one request per connection.
//! - [`Client`]: typed calls ([`Client::call`] for anything else), many in flight at once.
//! - [`events`]: subscriptions, and [`Watch`], one that reconnects after a restart or handoff.
//! - [`server`]: starting a session's headless server with a clean environment.
//!
//! ```no_run
//! # async fn demo() -> pointman_herdr::Result<()> {
//! use pointman_herdr::{Client, SocketTarget, WorkspaceCreate};
//! let herdr = Client::connect(SocketTarget::session("mb-james")?).await?;
//! let ws = herdr.workspace_create(&WorkspaceCreate { label: Some("general".into()), ..Default::default() }).await?;
//! herdr.pane_run(&ws.root_pane.pane_id, "echo hello").await?;
//! # Ok(()) }
//! ```

pub mod client;
pub mod error;
pub mod events;
pub mod frame;
pub mod server;
pub mod socket;
pub mod types;

pub use client::{new_enough, Client, ClientOptions, MIN_VERSION, PROTOCOL};
pub use error::{Error, ErrorBody, Result};
pub use events::{Disconnect, Event, EventStream, Notice, Subscription, Watch};
pub use frame::{EventFrame, Frame};
pub use socket::SocketTarget;
pub use types::*;
