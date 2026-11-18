//! termkeep.rs on Windows (MB-359; Windows nodes, MB-358): terminal keepers hold a PTY and a Unix socket, so there
//! are none on Windows yet, and the terminals and resident sessions that need one say so. The same names as
//! termkeep.rs's, for its callers; a keeper can't be started or connected to, so a `Reader` or `Writer` never exists.
//! Terminals over ConPTY come later (MB-358, "Later").

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::compat::not_yet;

/// How long a keeper with no node keeps its terminal (termkeep.rs's).
pub const ALONE: Duration = Duration::from_secs(120);

/// What a keeper is started with (termkeep.rs's).
#[derive(Debug, Clone)]
pub struct Spec {
    pub dir: PathBuf,
    pub id: String,
    pub shell: Option<PathBuf>,
    pub command: Option<String>,
    pub folder: PathBuf,
    pub cols: u16,
    pub rows: u16,
    pub alone: Duration,
    pub node_exe: PathBuf,
}

/// The path the node was started as (termkeep.rs's).
pub fn node_exe() -> PathBuf {
    static PATH: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    PATH.get_or_init(|| std::env::current_exe().unwrap_or_default()).clone()
}

/// No keepers, so nothing outlives an update.
pub fn outlives_updates() -> bool {
    false
}

/// What a keeper holds for its terminal (termkeep.rs's).
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Held {
    pub id: String,
    pub kind: String,
    pub handle: Option<String>,
    pub target: String,
    pub key: String,
    pub epoch: u32,
    pub signer: Option<String>,
    pub plain_keys: bool,
    pub keys: bool,
    pub opened: u64,
}

/// The keeper's socket (termkeep.rs's), which nothing makes on Windows.
pub fn socket_path(dir: &Path, id: &str) -> PathBuf {
    dir.join(format!("{id}.sock"))
}

/// `pointman term-keep`: not on Windows yet.
pub fn keep(spec: Spec) -> i32 {
    eprintln!("pointman term-keep {}: {}", spec.id, not_yet("terminals"));
    1
}

/// `pointman term-keep --any-peer` (tests): not on Windows yet.
pub fn keep_for_any_peer(spec: Spec) -> i32 {
    keep(spec)
}

/// A session of its own: nothing to do on Windows (a detached process is started detached).
pub fn own_session() {}

/// A keeper for `spec`: not on Windows yet.
pub async fn start(_exe: &Path, spec: &Spec) -> Result<(), String> {
    Err(not_yet(&format!("terminal {}", spec.id)).to_string())
}

/// What a keeper says (termkeep.rs's).
#[derive(PartialEq, Eq)]
pub enum FromKeeper {
    Held(Held),
    Output { at: u64, bytes: Vec<u8> },
    Epoch(u32),
    Exited(String),
}

impl std::fmt::Debug for FromKeeper {
    /// Never the key.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            FromKeeper::Held(h) => write!(f, "Held({} {}, epoch {}, keys {})", h.kind, h.id, h.epoch, h.keys),
            FromKeeper::Output { at, bytes } => write!(f, "Output {{ at: {at}, {} bytes }}", bytes.len()),
            FromKeeper::Epoch(n) => write!(f, "Epoch({n})"),
            FromKeeper::Exited(why) => write!(f, "Exited({why:?})"),
        }
    }
}

/// No value of it: a keeper that can't be reached.
enum Never {}

/// The node's side of a keeper's socket, which can't be opened on Windows.
pub struct Reader(Never);
pub struct Writer(Never);

/// Connects to a keeper: not on Windows yet.
pub async fn connect(dir: &Path, id: &str) -> std::io::Result<(Reader, Writer)> {
    Err(not_yet(&format!("terminal {id}'s keeper in {}", dir.display())))
}

/// Connects to a keeper an older node left: not on Windows yet.
pub async fn connect_to_adopt(dir: &Path, id: &str) -> std::io::Result<(Reader, Writer)> {
    connect(dir, id).await
}

impl Reader {
    pub async fn recv(&mut self) -> Option<FromKeeper> {
        match self.0 {}
    }
}

impl Writer {
    pub async fn keys(&mut self, _bytes: &[u8]) -> std::io::Result<()> {
        match self.0 {}
    }
    pub async fn resize(&mut self, _cols: u16, _rows: u16) -> std::io::Result<()> {
        match self.0 {}
    }
    pub async fn hangup(&mut self) -> std::io::Result<()> {
        match self.0 {}
    }
    pub async fn setup(&mut self, _held: &Held) -> std::io::Result<()> {
        match self.0 {}
    }
    pub async fn next_epoch(&mut self) -> std::io::Result<()> {
        match self.0 {}
    }
    pub async fn keys_on(&mut self, _on: bool) -> std::io::Result<()> {
        match self.0 {}
    }
    pub async fn ack(&mut self, _to: u64) -> std::io::Result<()> {
        match self.0 {}
    }
}

/// The terminals whose keepers answer: none on Windows.
pub async fn found(_dir: &Path) -> Vec<String> {
    Vec::new()
}
