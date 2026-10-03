//! What can go wrong talking to herdr.

use std::path::PathBuf;
use std::time::Duration;

use serde::{Deserialize, Serialize};

/// herdr's error body: `{"id": "...", "error": {"code": "...", "message": "..."}}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ErrorBody {
    pub code: String,
    pub message: String,
}

/// Errors from the client. `Unavailable` and `Disconnected` mean herdr isn't there (stopped,
/// restarting or handing off): reconnect and reread `session.snapshot`.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// No home folder to find herdr's config folder in.
    #[error("no home folder: set HOME or XDG_CONFIG_HOME")]
    NoHome,

    /// A session name herdr would refuse.
    #[error("invalid herdr session name {0:?}: use ASCII letters, digits, '.', '_' and '-', and not . or ..")]
    InvalidSession(String),

    /// Couldn't connect: no server is listening on the socket (not started, stopped, or between
    /// servers during a restart).
    #[error("herdr isn't running at {path}: {source}")]
    Unavailable {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },

    /// The connection closed before herdr answered: the server stopped, restarted or handed off
    /// mid-request. The request may or may not have taken effect.
    #[error("herdr closed the connection before answering {method}")]
    Disconnected { method: String },

    /// A read or write on the socket failed.
    #[error("herdr socket: {0}")]
    Io(#[from] std::io::Error),

    /// No answer in time (the client's own deadline, not herdr's `timeout_ms`).
    #[error("herdr didn't answer {method} within {after:?}")]
    Timeout { method: String, after: Duration },

    /// herdr answered with an error (`not_found`, `pane_not_found`, `agent_not_ready`, `timeout`, ...).
    #[error("herdr {method}: {code}: {message}")]
    Server { method: String, code: String, message: String },

    /// The server speaks a protocol or version we don't.
    #[error("herdr {version} speaks protocol {protocol}; this client needs protocol {needed} and version {min_version} or newer")]
    Incompatible { version: String, protocol: u32, needed: u32, min_version: String },

    /// herdr sent something that isn't what the protocol says: bad JSON, a response for another
    /// request, an unexpected result type.
    #[error("herdr protocol: {0}")]
    Protocol(String),

    /// A line longer than the frame limit.
    #[error("herdr sent a frame over {limit} bytes")]
    FrameTooLong { limit: usize },

    /// A request we couldn't encode, or a result we couldn't decode.
    #[error("herdr json: {0}")]
    Json(#[from] serde_json::Error),
}

impl Error {
    /// herdr's error code, for `Server` errors.
    pub fn code(&self) -> Option<&str> {
        match self {
            Error::Server { code, .. } => Some(code),
            _ => None,
        }
    }

    /// True when herdr isn't reachable or went away mid-request: the caller should reconnect
    /// (and reread `session.snapshot`) rather than treat it as a failed operation.
    pub fn is_disconnect(&self) -> bool {
        matches!(self, Error::Unavailable { .. } | Error::Disconnected { .. } | Error::Io(_))
    }

    /// True for herdr's own `timeout` error (a wait that ran out) and the client's deadline.
    pub fn is_timeout(&self) -> bool {
        matches!(self, Error::Timeout { .. }) || self.code() == Some("timeout")
    }
}

pub type Result<T, E = Error> = std::result::Result<T, E>;
