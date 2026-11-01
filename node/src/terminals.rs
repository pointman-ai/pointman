//! Terminals from the apps (MB-259): `terminal.open` for an agent's resident session (its terminal, which the
//! node runs: sessions.rs) or a shell (a PTY with the person's login shell), and the sealed frames both ways.
//!
//! - **Opening:** both kinds, on every node (James, thread 649 [12181]); what needs a device's signature is
//!   node-allow.toml's `require_signed`. `sealed_key` is a fresh 32-byte key sealed to this machine's
//!   vault key in a domain of its own (pointman-vault's `seal_terminal_key`: HKDF info `pointman terminal
//!   v1`, this machine's name and the kind as associated data), so no vault job can open or reseal
//!   it (shipwright's review, B1), and a key sealed for a session can't open a shell. A key the node
//!   has used before is refused, so a core that replays an old open and its frames can't type them
//!   into a new shell. A shell's `command` (EXT-16: `nvim .`) is the one line it runs instead of a prompt
//!   (`-zsh -i -c LINE`), only from a signed open whose payload has exactly that line, never from one unsigned.
//! - **Frames:** `{"t": "term", "id", "seq", "data"}`, `data` base64 of ChaCha20-Poly1305 under the
//!   key, no associated data. The nonce is a big-endian u32 direction (0 app → node, 1 node → app)
//!   and the big-endian u64 seq. Each side counts from 0, one by one, whichever path a frame takes. The
//!   app's are taken in order: the one due at once, a later one held until the gap fills (for [`HOLD`] at
//!   most, then the node carries on past it), one at or below the last dropped. One that doesn't open
//!   closes the terminal. An empty one is the app saying it's still there.
//! - **Direct paths** (docs/dev/terminals.md; direct.rs has the listener and the attach): the node sends
//!   on the path the app attached last, else through core, and takes the app's frames from any path and
//!   from core. It acks the app's frames on its paths (`term_ack`, the last seq taken in order, every
//!   [`ACK_EVERY`] while they come) and keeps its own sent direct until the app acks them: when that path
//!   drops, or another attaches, they go again on the next one (core or the new path) before anything
//!   new (and when a path attaches, what went through core a moment ago goes on it first, in case it's
//!   still queued there). Output waits while half of that is unacked; a path whose acks haven't moved for
//!   [`STALL`] while frames wait, that has more than 1,024 frames or 1 MiB unacked, or that hears nothing at
//!   all for [`SILENT`], counts as dead and is dropped, as is the oldest one not in use when a ninth
//!   attaches. A terminal that closes sends what's unacked again through core first. Core hears `term_ctl direct {on}` when the first path
//!   attaches and when the last one goes, and `closed` carries the bytes that went direct.
//! - **Control:** `term_ctl` ops `resize {cols, rows}`, `keys {on}` and `close {reason}` come in;
//!   `opened {cols, rows}` and `closed {reason}` go out.
//! - **A session** opens read-only: the node sends its screen as the node keeps it (repainted: the whole screen
//!   first, then the rows that changed), and types what comes in only after `keys on`. **A shell** takes keys from the start (`keys` true) and resizes.
//! - **Closing:** a session after 15 minutes without a frame from the app that opens (output and anything
//!   unsealed don't count) or after 8 hours whatever happens; either, when the app or core closes it, or when
//!   the shell or session ends. A shell's whole session is hung up, every job it started included. Logs say
//!   which terminal, its kind, size and bytes, never what's in it.
//! - **Coming back to a shell** (James, thread 6653 [7831]): a shell is kept while no app looks, for as long
//!   as it's open. Its app comes back with `term_ctl reattach` (through core): the shell goes into its next
//!   epoch, as on resume, the app hears `resumed {epoch, screen: true}`, and the node draws the screen again
//!   whole from its vt100 model, scrollback first ([`redraw`]).
//! - **Resume** (docs/dev/terminals.md; James, thread 1018 [6661]): each terminal has a keeper of its own
//!   (termkeep.rs), which outlives the node: a shell's holds its PTY, and every one holds the terminal's key
//!   and epoch, in its memory only, and talks only to the node's binary. With a core that takes terminals
//!   back (its welcome's `term_resume`), a terminal waits when the stream drops: its output held, its direct
//!   paths dropped, no frame from the app taken, and at once in its next epoch (the keeper's count plus one,
//!   [`epoch_key`]; the counts from 0 each way). When the stream's back, the node claims it (`term_ctl {op:
//!   "resume", terminals: [{id, epoch}]}`). A node started next adopts the keepers it finds, in their next
//!   epoch, once the device that opened it is still trusted.
//!   With any other core, the stream dropping closes them all.
//! - **An agent driving a shell** (Panel Control, thread 7347 [7363], [7365]): the person lets one agent type
//!   in a shell or only read it (`mode` `type` or `read`, [7374]), by the signed open (`driver`,
//!   `driver_until`, `driver_mode`, all in the signature) or a sealed control (`{op: "driver", handle, until,
//!   mode}`; `handle` null takes it back), never by anything core could write. The node keeps who, how and
//!   until when (an hour unless they say, at most 8), renewed as the agent keeps using it, and tells the app
//!   (`term_ctl driver`) when it's set, taken back or runs out. `terminal.drive` reads the shell's screen (a
//!   vt100 model with [`SCROLLBACK`] lines of scrollback), waits for a pattern on it, or (`type` only) types
//!   into it, only for that agent while its time lasts. What it types and reads goes through core in
//!   the clear, as the job's params and result.
//! - **Program status** (OSC 7501, osc7501.rs; boardsmith, #board-eng [7940]): what a program in a shell says
//!   about itself (`ESC ] 7501 ; state=blocked:kind=permission:… ST`) is read off the shell's output as it
//!   comes, kept as the spec's records, and its blocked, failed and done records raised as "Needs you" records
//!   (`terminals/<term>/root`, `terminals/<term>/id/<id>`; needlink.rs), titled with the program and the
//!   terminal's folder. A new shell prompt (OSC 133 A) or the shell's exit drops working and blocked ones, a
//!   full reset all of them, the terminal closing everything. `OSC 7501 ; ?` is answered into the shell.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::io::Write as _;
use std::net::SocketAddr;
#[cfg(unix)]
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
#[cfg(unix)]
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;

use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use chacha20poly1305::aead::{Aead, KeyInit};
use chacha20poly1305::{ChaCha20Poly1305, Key, Nonce};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use tokio::net::TcpStream;
use tokio::sync::{mpsc, Notify};
use tokio::time::Instant;
use tracing::{debug, info, warn};
use zeroize::Zeroize;

use crate::config;
use crate::direct;
use crate::irohpaths;
use crate::jobparams;
use crate::jobs::Outcome;
use crate::proto::Command;
use crate::secrets::Vault;
use crate::sessions::{self, Sessions, State};
use crate::signed::{self, Here, Nonces};
use crate::stream::Stream;
use crate::termkeep::{self, FromKeeper};
use crate::types::pointman::v1::{
    terminal, terminal_drive_params, TerminalDriveParams, TerminalDriveResult, TerminalRef,
    TerminalOpenParams, TerminalOpenResult,
};
use crate::wakes::{self, Allow};

/// The command kinds this module answers: opening a terminal, and an agent driving one.
pub const KINDS: [&str; 2] = ["terminal.open", "terminal.drive"];

pub fn is_terminal_kind(kind: &str) -> bool {
    KINDS.contains(&kind)
}

/// A terminal with no frame from the app that opens, for this long, is closed. Apps send an empty
/// one every 5 minutes while the terminal's on screen. Not a shell: it's kept while no app looks, for its
/// app to come back to ([`Terminals::reattach`]; James, 6653 [7831]).
pub const IDLE: Duration = Duration::from_secs(15 * 60);
/// A terminal is closed after this long, whatever happens. Not a shell: it stays until it's closed (James's
/// recommended pick in 6653 [7831]).
pub const MAX_LIFE: Duration = Duration::from_secs(8 * 60 * 60);
/// A reattach that hasn't moved the epoch on by then closes its terminal.
const REATTACH_WITHIN: Duration = Duration::from_secs(30);
/// For this long after a reattach, an app's frame sealed under the epoch before is dropped.
const REATTACH_LATE: Duration = Duration::from_secs(10);
/// At most this many terminals open on a node at once.
pub const MAX_OPEN: usize = 8;
/// The most a frame carries, before sealing and base64 (well under the stream's 1 MiB).
pub const CHUNK: usize = 32 * 1024;
/// The most an app's frame may carry.
pub const MAX_INPUT: usize = 64 * 1024;
/// While this much waits to go to core, terminals hold their output back.
pub const BACKLOG: usize = 4 << 20;
/// How often a session's pane is read.
pub const SESSION_POLL: Duration = Duration::from_millis(120);
/// Keys used before, kept so none opens a terminal twice.
const KEPT_KEYS: usize = 10_000;
/// How long an app's frame above the one due waits for the gap to fill before the node carries on past it.
pub const HOLD: Duration = Duration::from_secs(2);
/// App's frames held at most; past that the node carries on past the gap at once.
const MAX_HELD: usize = 1024;
/// How often the node acks the app's frames on a direct path while they come.
pub const ACK_EVERY: Duration = Duration::from_millis(200);
/// A direct path whose oldest frame from the node has waited this long for the app's ack counts as dead
/// (the app acks every 200 ms): Wi-Fi stalls without a word.
pub const STALL: Duration = Duration::from_secs(5);
/// A path that hears nothing at all this long (no frame, ack or ping: the apps ping every 5 s) is dropped.
pub const SILENT: Duration = Duration::from_secs(15);
/// Frames sent through core are kept this long: a path that attaches meanwhile carries them too, in case
/// they're still queued for core.
const VIA_CORE_KEPT: Duration = Duration::from_secs(5);
/// The node's frames sent direct and not yet acked, at most; past either, the path counts as dead.
const MAX_UNACKED_FRAMES: usize = 1024;
const MAX_UNACKED_BYTES: usize = 1 << 20;
/// A terminal waits this much longer than core holds it for the stream to come back, and one a node before
/// this one left waits this long for the first welcome.
const AWAY_GRACE: Duration = Duration::from_secs(30);
const ADOPTED_WAIT: Duration = Duration::from_secs(90);
/// An agent may type in a shell for this long unless the person says otherwise, and its using it moves the
/// end on to this long ahead.
pub const DRIVE_FOR: Duration = Duration::from_secs(60 * 60);
/// The longest a person can let an agent type, from now.
pub const DRIVE_AT_MOST: Duration = Duration::from_secs(8 * 60 * 60);
/// A shell's screen keeps this many lines above it for an agent to read.
pub const SCROLLBACK: usize = 1000;
/// The longest an agent waits for a pattern in one call.
pub const WAIT_AT_MOST: Duration = Duration::from_secs(50);
/// An agent's `send` reads the screen back once the shell's output has been quiet this long after it, and
/// never later than the second (panels, thread 7347 [7422]).
const SEND_QUIET: Duration = Duration::from_millis(50);
const SEND_SETTLES: Duration = Duration::from_millis(300);
/// A renewed `until` is told to the app at most this often.
const DRIVE_TOLD_EVERY: Duration = Duration::from_secs(60);

// ------------------------------------------------------------------------------- frames' sealing

/// App → node.
pub const TO_NODE: u32 = 0;
/// Node → app.
pub const TO_APP: u32 = 1;

/// The nonce of a frame: the direction (big-endian u32), then its seq (big-endian u64).
pub fn nonce(direction: u32, seq: u64) -> [u8; 12] {
    let mut n = [0u8; 12];
    n[..4].copy_from_slice(&direction.to_be_bytes());
    n[4..].copy_from_slice(&seq.to_be_bytes());
    n
}

/// One terminal's key: ChaCha20-Poly1305, no associated data.
pub struct Sealer(ChaCha20Poly1305);

impl Sealer {
    pub fn new(key: &[u8; 32]) -> Self {
        Sealer(ChaCha20Poly1305::new(Key::from_slice(key)))
    }

    /// `data` for a frame: base64 of the ciphertext and its 16-byte tag.
    pub fn seal(&self, direction: u32, seq: u64, plain: &[u8]) -> String {
        let sealed = self.0.encrypt(Nonce::from_slice(&nonce(direction, seq)), plain).expect("sealing never fails");
        B64.encode(sealed)
    }

    /// What a frame's `data` holds, if it opens under this key, direction and seq.
    pub fn open(&self, direction: u32, seq: u64, data: &str) -> Option<Vec<u8>> {
        // base64 of MAX_INPUT and a tag, at most
        if data.len() > (MAX_INPUT + 16).div_ceil(3) * 4 {
            return None;
        }
        let raw = B64.decode(data).ok()?;
        self.0.decrypt(Nonce::from_slice(&nonce(direction, seq)), raw.as_slice()).ok()
    }
}

/// The key frames are sealed with in `epoch` (docs/dev/terminals.md, Resume): epoch 0's is the terminal's
/// key; epoch n's is HKDF-SHA256 of it, no salt, info `pointman-term-epoch-v1` and n as a big-endian u32. A
/// resumed terminal counts from 0 again under a key never used before, so no nonce is used twice.
pub fn epoch_key(key: &[u8; 32], epoch: u32) -> [u8; 32] {
    if epoch == 0 {
        return *key;
    }
    let mut info = b"pointman-term-epoch-v1".to_vec();
    info.extend_from_slice(&epoch.to_be_bytes());
    let mut out = [0u8; 32];
    hkdf::Hkdf::<Sha256>::new(None, key).expand(&info, &mut out).expect("32 bytes is HKDF-SHA256's to give");
    out
}

/// A terminal's keys in one epoch: its frames', and what an app proves it holds to attach a direct path
/// (from the epoch's key).
struct Crypt {
    epoch: u32,
    sealer: Sealer,
    attach: [u8; 32],
}

impl Crypt {
    fn new(key: &[u8; 32], epoch: u32) -> Crypt {
        let k = zeroize::Zeroizing::new(epoch_key(key, epoch));
        Crypt { epoch, sealer: Sealer::new(&k), attach: direct::attach_key(&k) }
    }
}

fn unix_now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

// ------------------------------------------------------------------------------- keys used before

/// The SHA-256 of every key that opened a terminal here, on disk (owner-only), the latest
/// [`KEPT_KEYS`]: a key is good for one terminal, ever.
struct UsedKeys {
    file: PathBuf,
    seen: HashSet<String>,
    order: VecDeque<String>,
}

impl UsedKeys {
    fn load(file: PathBuf) -> UsedKeys {
        let order: VecDeque<String> = std::fs::read_to_string(&file)
            .unwrap_or_default()
            .lines()
            .map(str::trim)
            .filter(|l| l.len() == 64)
            .map(str::to_string)
            .collect();
        UsedKeys { file, seen: order.iter().cloned().collect(), order }
    }

    /// True the first time a key is seen; it's written down before it's used.
    #[cfg(unix)]
    fn first_use(&mut self, key: &[u8; 32]) -> Result<bool, String> {
        let digest: String = Sha256::digest(key).iter().map(|b| format!("{b:02x}")).collect();
        if self.seen.contains(&digest) {
            return Ok(false);
        }
        self.seen.insert(digest.clone());
        self.order.push_back(digest);
        while self.order.len() > KEPT_KEYS {
            if let Some(old) = self.order.pop_front() {
                self.seen.remove(&old);
            }
        }
        if let Some(dir) = self.file.parent() {
            std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        }
        // the whole list to a new file, then a rename: a crash leaves the old list or the new one
        let tmp = self.file.with_extension("new");
        let wrote = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&tmp)
            .and_then(|mut f| {
                let text: String = self.order.iter().map(|d| format!("{d}\n")).collect();
                f.write_all(text.as_bytes())?;
                f.sync_all()
            })
            .and_then(|_| std::fs::rename(&tmp, &self.file));
        wrote.map_err(|e| format!("{}: {e}", self.file.display()))?;
        Ok(true)
    }

    /// Windows: the list is owner-only, which isn't there yet (MB-361), so no key is taken.
    #[cfg(windows)]
    fn first_use(&mut self, _key: &[u8; 32]) -> Result<bool, String> {
        Err(crate::compat::not_yet(&format!("writing {} owner-only", self.file.display())).to_string())
    }
}

// ------------------------------------------------------------------------------- an open's fields

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Session,
    Shell,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Session => "session",
            Kind::Shell => "shell",
        }
    }
}

/// A `terminal.open`, checked field by field.
#[derive(Debug, Clone, PartialEq)]
pub struct Open {
    pub terminal: String,
    pub kind: Kind,
    pub handle: Option<String>,
    pub folder: Option<String>,
    pub cols: u16,
    pub rows: u16,
    pub sealed_key: String,
    /// Keys from the start: a shell's, when core says so (and a signature, when one's required); a
    /// session never.
    pub keys: bool,
    /// The app's own id for this open, which its signature names (MB-269).
    pub open_id: Option<String>,
    /// The pinned device whose signature opened it, if one did.
    pub signer: Option<String>,
    /// Whether a plaintext `keys` from core counts: never for a signed terminal (its keys come sealed),
    /// nor where keys need a signature.
    pub plain_keys: bool,
    /// The agent the person lets read (or type in) it from the start, until when (unix seconds) and how: a
    /// signed open's.
    pub driver: Option<(String, Option<u64>, Mode)>,
    /// A shell's one line it runs instead of a prompt (`nvim .`, EXT-16): only a signed open's, as signed.
    pub command: Option<String>,
}

/// A shell's `command` at most, in characters: one line (core's limit too).
pub const COMMAND_MAX: usize = 1024;

/// A terminal's id as core makes them: `term_` and up to 64 letters, digits, `-` and `_`.
pub fn valid_terminal_id(id: &str) -> bool {
    id.strip_prefix("term_").is_some_and(|rest| {
        !rest.is_empty() && rest.len() <= 64 && rest.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    })
}

/// A `terminal.open`'s params as today's JSON has them: read through its message, then checked field by field.
#[cfg(test)]
pub fn parse_open(p: &Value) -> Result<Open, String> {
    open_of(&jobparams::v1(p)?)
}

/// A `terminal.open`'s message, checked field by field.
pub fn open_of(p: &TerminalOpenParams) -> Result<Open, String> {
    let terminal = p.terminal.as_option().map(|t| t.id.clone()).unwrap_or_default();
    if !valid_terminal_id(&terminal) {
        return Err("terminal: an id like term_…".into());
    }
    let kind = match p.kind.as_known() {
        Some(terminal::Kind::KIND_SESSION) => Kind::Session,
        Some(terminal::Kind::KIND_SHELL) => Kind::Shell,
        _ => return Err("kind: session or shell".into()),
    };
    let dim = |n: Option<u32>, k: &str, default: u16, max: u16| -> Result<u16, String> {
        match n {
            None => Ok(default),
            Some(n) => u16::try_from(n)
                .ok()
                .filter(|n| (1..=max).contains(n))
                .ok_or_else(|| format!("{k}: a number from 1 to {max}")),
        }
    };
    let (cols, rows) = (dim(p.cols, "cols", 80, 1000)?, dim(p.rows, "rows", 24, 500)?);
    let sealed_key = p.sealed_key.clone();
    if sealed_key.is_empty() || sealed_key.len() > 4096 {
        return Err("sealed_key: the terminal's key, sealed to this machine".into());
    }
    let (mut handle, mut folder) = (None, None);
    match kind {
        Kind::Session => {
            // the agent's one session (James, thread 1018 [5655])
            let h = p.agent.name.as_str();
            if !sessions::valid_handle(h) {
                return Err(format!("{h:?} isn't a handle this node runs"));
            }
            handle = Some(h.to_string());
        }
        Kind::Shell => {
            folder = p.folder.clone().filter(|f| !f.trim().is_empty());
        }
    }
    let keys = kind == Kind::Shell && p.keys.unwrap_or(false);
    let open_id = match &p.open_id {
        None => None,
        Some(o)
            if (16..=64).contains(&o.len()) && o.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') =>
        {
            Some(o.clone())
        }
        Some(_) => return Err("open_id: 16 to 64 letters, digits, - and _".into()),
    };
    let driver = match &p.driver {
        None => None,
        Some(h) if kind == Kind::Shell && sessions::valid_handle(h) => {
            let until = match p.driver_until.as_option() {
                None => None,
                Some(t) => Some(u64::try_from(t.seconds).map_err(|_| "driver_until: unix seconds")?),
            };
            let mode = match p.driver_mode.and_then(|m| m.as_known()) {
                Some(terminal::DriverMode::DRIVER_MODE_READ) => Mode::Read,
                _ => Mode::Type,
            };
            Some((h.clone(), until, mode))
        }
        Some(_) => return Err("driver: an agent's handle, for a shell".into()),
    };
    let command = match &p.command {
        None => None,
        Some(c)
            if kind == Kind::Shell
                && !c.trim().is_empty()
                && c.chars().count() <= COMMAND_MAX
                && !c.chars().any(char::is_control) =>
        {
            Some(c.clone())
        }
        Some(_) => return Err(format!("command: a shell's one line, at most {COMMAND_MAX} characters")),
    };
    Ok(Open {
        terminal,
        kind,
        handle,
        folder,
        cols,
        rows,
        sealed_key,
        keys,
        open_id,
        signer: None,
        plain_keys: true,
        driver,
        command,
    })
}

/// What an agent a person lets into a shell may do: read its screen, or type in it too.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Mode {
    Read,
    Type,
}

impl Mode {
    pub fn parse(s: &str) -> Option<Mode> {
        match s {
            "read" => Some(Mode::Read),
            "type" => Some(Mode::Type),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Mode::Read => "read",
            Mode::Type => "type",
        }
    }
}

/// The agent a person lets into a shell, until when (unix seconds), and how.
#[derive(Debug, Clone, PartialEq)]
pub struct Driver {
    pub handle: String,
    pub until: u64,
    pub mode: Mode,
}

/// What a person's `until` comes to: an hour from now when they don't say, never more than 8 hours on.
pub fn driver_until(asked: Option<u64>, now: u64) -> u64 {
    let most = now + DRIVE_AT_MOST.as_secs();
    asked.unwrap_or(now + DRIVE_FOR.as_secs()).min(most)
}

/// What a key's name types, by tmux's names (`Enter`, `C-c`, `M-x`, `Up`, `F5`, `BSpace`…); one character
/// types itself.
pub fn key_bytes(name: &str) -> Result<Vec<u8>, String> {
    let fixed: &[u8] = match name {
        "Enter" | "Return" => b"\r",
        "Tab" => b"\t",
        "BTab" | "S-Tab" => b"\x1b[Z",
        "Escape" | "Esc" => b"\x1b",
        "Space" => b" ",
        "BSpace" | "Backspace" => b"\x7f",
        "Delete" | "DC" => b"\x1b[3~",
        "Insert" | "IC" => b"\x1b[2~",
        "Up" => b"\x1b[A",
        "Down" => b"\x1b[B",
        "Right" => b"\x1b[C",
        "Left" => b"\x1b[D",
        "Home" => b"\x1b[H",
        "End" => b"\x1b[F",
        "PageUp" | "PgUp" | "PPage" => b"\x1b[5~",
        "PageDown" | "PgDn" | "NPage" => b"\x1b[6~",
        "F1" => b"\x1bOP",
        "F2" => b"\x1bOQ",
        "F3" => b"\x1bOR",
        "F4" => b"\x1bOS",
        "F5" => b"\x1b[15~",
        "F6" => b"\x1b[17~",
        "F7" => b"\x1b[18~",
        "F8" => b"\x1b[19~",
        "F9" => b"\x1b[20~",
        "F10" => b"\x1b[21~",
        "F11" => b"\x1b[23~",
        "F12" => b"\x1b[24~",
        _ => b"",
    };
    if !fixed.is_empty() {
        return Ok(fixed.to_vec());
    }
    if let Some(rest) = name.strip_prefix("M-") {
        let mut out = vec![0x1b];
        out.extend(key_bytes(rest)?);
        return Ok(out);
    }
    if let Some(rest) = name.strip_prefix("C-") {
        let mut c = rest.chars();
        if let (Some(ch), None) = (c.next(), c.next()) {
            let b = match ch.to_ascii_lowercase() {
                'a'..='z' => Some(ch.to_ascii_lowercase() as u8 - b'a' + 1),
                '@' | ' ' => Some(0),
                '[' => Some(0x1b),
                '\\' => Some(0x1c),
                ']' => Some(0x1d),
                '^' => Some(0x1e),
                '_' => Some(0x1f),
                '?' => Some(0x7f),
                _ => None,
            };
            if let Some(b) = b {
                return Ok(vec![b]);
            }
        }
        if rest == "Space" {
            return Ok(vec![0]);
        }
    }
    let mut c = name.chars();
    if let (Some(ch), None) = (c.next(), c.next()) {
        return Ok(ch.to_string().into_bytes());
    }
    Err(format!("{name:?} isn't a key (Enter, Tab, Escape, Up, C-c, M-x, F1…, or one character)"))
}

/// A shell's screen as text: the last `lines` lines, the scrollback's then the screen's, each without the
/// spaces at its end, and no empty lines after the last that has something.
pub fn screen_text(parser: &mut vt100::Parser, lines: usize) -> String {
    let rows = parser.screen().size().0 as usize;
    parser.screen_mut().set_scrollback(usize::MAX);
    let above = parser.screen().scrollback().min(lines.saturating_sub(rows));
    let mut out: Vec<String> = Vec::new();
    for back in (1..=above).rev() {
        parser.screen_mut().set_scrollback(back);
        out.extend(parser.screen().rows(0, u16::MAX).take(1));
    }
    parser.screen_mut().set_scrollback(0);
    out.extend(parser.screen().rows(0, u16::MAX));
    let mut out: Vec<String> = out.into_iter().map(|l| l.trim_end().to_string()).collect();
    while out.last().is_some_and(|l| l.is_empty()) {
        out.pop();
    }
    let skip = out.len().saturating_sub(lines);
    out[skip..].join("\n")
}

/// What draws a shell's screen again whole on an app's terminal that has just been reset (a reattach): its
/// scrollback a row at a time, which then goes up past the screen into the app's own, and the screen itself,
/// its colours, cursor and modes. In the alternate screen (a full-screen program's), only that screen.
pub fn redraw(parser: &mut vt100::Parser) -> Vec<u8> {
    let mut out = Vec::new();
    let screen = parser.screen_mut();
    let (rows, cols) = screen.size();
    if screen.alternate_screen() {
        out.extend_from_slice(b"\x1b[?1049h");
    } else {
        screen.set_scrollback(usize::MAX);
        let mut left = screen.scrollback();
        while left > 0 {
            screen.set_scrollback(left);
            let take = left.min(rows as usize);
            for row in screen.rows_formatted(0, cols).take(take) {
                out.extend(row);
                out.extend_from_slice(b"\x1b[m\r\n");
            }
            left -= take;
        }
        screen.set_scrollback(0);
        out.extend(std::iter::repeat_n(b'\n', rows.saturating_sub(1) as usize));
    }
    out.extend(screen.state_formatted());
    out
}

/// A shell's programs' blocked, failed and done records (OSC 7501) as "Needs you" records: the root's
/// `terminals/<term>/root`, the others' `terminals/<term>/id/<id>` (so clearing one never takes the rest), titled
/// with what the program called itself and where the terminal is.
pub fn status_records(term: &str, folder: &str, records: &crate::osc7501::Records) -> Vec<crate::needlink::NeedRecord> {
    let home = config::home().display().to_string();
    let place = match folder.strip_prefix(&home) {
        Some(rest) if rest.is_empty() || rest.starts_with('/') => format!("~{rest}"),
        _ => folder.to_string(),
    };
    records
        .needs()
        .into_iter()
        .map(|(id, r)| {
            let key = if id.is_empty() { format!("terminals/{term}/root") } else { format!("terminals/{term}/id/{id}") };
            let app = records.app_of(id).map(str::to_string);
            let what = r.title.clone().or_else(|| app.clone()).unwrap_or_else(|| "A program".into());
            crate::needlink::NeedRecord {
                key,
                state: r.state.as_str(),
                kind: r.kind.map(|k| k.as_str().to_string()),
                app,
                title: crate::needlink::clean(&format!("{what} in {place}"), 192),
                msg: r.msg.as_deref().map(|m| crate::needlink::clean(m, 2048)),
            }
        })
        .collect()
}

/// A shell's folder: `~`, `~/…` or absolute, and there; home when none is given.
pub fn shell_folder(folder: Option<&str>) -> Result<PathBuf, String> {
    let Some(f) = folder else { return Ok(config::home()) };
    let p = config::expand(Path::new(f));
    if !p.is_absolute() {
        return Err(format!("the folder {f} isn't an absolute path"));
    }
    match p.canonicalize() {
        Ok(real) if real.is_dir() => Ok(real),
        _ => Err(format!("the folder {f} isn't a folder on this machine")),
    }
}

// ------------------------------------------------------------------------------- a session's screen

/// A session's screen as rows (sessions.rs's, with its colours).
pub fn rows_of(screen: &str) -> Vec<String> {
    screen.split('\n').map(|l| l.strip_suffix('\r').unwrap_or(l).to_string()).collect()
}

/// What turns the app's terminal from `before` into `now`: the whole screen the first time, then
/// the rows that changed (and the ones gone cleared). None when nothing did. The cursor is hidden:
/// the agent draws its own.
pub fn repaint(before: Option<&[String]>, now: &[String]) -> Option<String> {
    let mut out = String::new();
    match before {
        None => {
            out.push_str("\x1b[?25l\x1b[0m\x1b[2J");
            for (i, row) in now.iter().enumerate() {
                out.push_str(&format!("\x1b[{};1H{row}\x1b[0m", i + 1));
            }
        }
        Some(before) => {
            for i in 0..now.len().max(before.len()) {
                match (before.get(i), now.get(i)) {
                    (Some(a), Some(b)) if a == b => {}
                    (_, Some(b)) => out.push_str(&format!("\x1b[{};1H\x1b[0m\x1b[2K{b}\x1b[0m", i + 1)),
                    (Some(_), None) => out.push_str(&format!("\x1b[{};1H\x1b[0m\x1b[2K", i + 1)),
                    (None, None) => {}
                }
            }
        }
    }
    (!out.is_empty()).then_some(out)
}

// ------------------------------------------------------------------------------- a shell's PTY

/// `ptsname` keeps its answer in one buffer for the whole process: one caller at a time.
#[cfg(unix)]
static PTSNAME: Mutex<()> = Mutex::new(());

#[cfg(unix)]
fn os_err<T>(r: libc::c_int, ok: T) -> std::io::Result<T> {
    if r < 0 {
        Err(std::io::Error::last_os_error())
    } else {
        Ok(ok)
    }
}

/// A PTY: its master (non-blocking) and its slave, sized. Both are close-on-exec from the moment they
/// open (`/dev/ptmx` and the slave opened with O_CLOEXEC, as posix_openpt does), so no program another
/// thread starts meanwhile inherits either (shipwright's review).
#[cfg(unix)]
pub(crate) fn open_pty(cols: u16, rows: u16) -> std::io::Result<(OwnedFd, OwnedFd)> {
    let flags = libc::O_RDWR | libc::O_NOCTTY | libc::O_CLOEXEC;
    // SAFETY: a path that's a C string, flags as above
    let m = unsafe { libc::open(c"/dev/ptmx".as_ptr(), flags) };
    os_err(m, ())?;
    // SAFETY: just opened, owned here alone
    let master = unsafe { OwnedFd::from_raw_fd(m) };
    // SAFETY: grantpt and unlockpt on the master just opened
    os_err(unsafe { libc::grantpt(master.as_raw_fd()) }, ())?;
    os_err(unsafe { libc::unlockpt(master.as_raw_fd()) }, ())?;
    let name = {
        let _one = PTSNAME.lock().unwrap();
        // SAFETY: ptsname's buffer is copied out before the lock is let go
        let p = unsafe { libc::ptsname(master.as_raw_fd()) };
        if p.is_null() {
            return Err(std::io::Error::last_os_error());
        }
        unsafe { std::ffi::CStr::from_ptr(p) }.to_owned()
    };
    // SAFETY: the slave's path from ptsname, flags as above
    let sl = unsafe { libc::open(name.as_ptr(), flags) };
    os_err(sl, ())?;
    // SAFETY: just opened, owned here alone
    let slave = unsafe { OwnedFd::from_raw_fd(sl) };
    set_size(&master, cols, rows);
    // SAFETY: fcntl on the master this function owns
    unsafe {
        let fl = libc::fcntl(master.as_raw_fd(), libc::F_GETFL);
        libc::fcntl(master.as_raw_fd(), libc::F_SETFL, fl | libc::O_NONBLOCK);
    }
    Ok((master, slave))
}

#[cfg(unix)]
pub(crate) fn set_size(master: &OwnedFd, cols: u16, rows: u16) {
    let size = libc::winsize { ws_row: rows, ws_col: cols, ws_xpixel: 0, ws_ypixel: 0 };
    // SAFETY: TIOCSWINSZ reads one winsize; the kernel tells the shell (SIGWINCH)
    unsafe { libc::ioctl(master.as_raw_fd(), libc::TIOCSWINSZ as _, &size) };
}

/// This account's name and login shell, from the user database (`getpwuid_r`, so no other thread's
/// lookup can change them under it), never from the node's environment.
#[cfg(unix)]
pub fn account() -> (Option<String>, Option<String>) {
    let mut pw: libc::passwd = unsafe { std::mem::zeroed() };
    let mut found: *mut libc::passwd = std::ptr::null_mut();
    let mut buf = vec![0 as libc::c_char; 16 * 1024];
    // SAFETY: getpwuid_r fills `pw` with pointers into `buf`, which outlives every read below
    let r = unsafe { libc::getpwuid_r(libc::getuid(), &mut pw, buf.as_mut_ptr(), buf.len(), &mut found) };
    if r != 0 || found.is_null() {
        return (None, None);
    }
    let text = |p: *const libc::c_char| {
        // SAFETY: a C string in `buf`, or null
        (!p.is_null()).then(|| unsafe { std::ffi::CStr::from_ptr(p) }.to_string_lossy().into_owned())
    };
    (text(pw.pw_name).filter(|n| !n.is_empty()), text(pw.pw_shell).filter(|s| !s.is_empty()))
}

/// Windows: the account's name (USERNAME), and no login shell.
#[cfg(windows)]
pub fn account() -> (Option<String>, Option<String>) {
    (std::env::var("USERNAME").ok().filter(|n| !n.is_empty()), None)
}

/// The person's login shell: their account's, else $SHELL, else /bin/sh.
pub fn login_shell() -> PathBuf {
    account()
        .1
        .or_else(|| std::env::var("SHELL").ok().filter(|s| !s.is_empty()))
        .map(PathBuf::from)
        .filter(|p| p.is_file())
        .unwrap_or_else(|| PathBuf::from("/bin/sh"))
}

/// zsh's start in a node's shell: it gives zsh your own folder back at once (the folder your .zshenv may set),
/// reads your .zshenv, and marks each prompt, so your .zprofile and .zshrc run as they always do.
const ZSHENV: &str = r#"# Pointman's node starts zsh here so each prompt is marked (OSC 133 A, which ends what a program said it was
# blocked on or working at, OSC 7501). Your own folder comes back at once, so your files run as ever.
unset ZDOTDIR
[[ -r "$HOME/.zshenv" ]] && builtin source "$HOME/.zshenv"
if [[ -o interactive ]] && builtin autoload -Uz add-zsh-hook 2>/dev/null; then
  _pointman_prompt_mark() { builtin print -n '\e]133;A\a' }
  add-zsh-hook precmd _pointman_prompt_mark
fi
"#;

/// bash's start in a node's shell: started with this as its --rcfile (not as a login shell, which would read
/// its own files first and never this; bash 3.2, a Mac's, can't take Ghostty's POSIX-mode ENV instead), it reads
/// your startup files as a login bash would, then adds the mark to whatever PROMPT_COMMAND they set (ss-oai,
/// thread 7940 [9361]: one that sets its own replaced a mark put in the environment).
const BASH_ENV: &str = r#"# Pointman's node starts bash with this as its rcfile, so it can read your startup files as a login bash would,
# then mark each prompt (OSC 133 A, which ends what a program said it was blocked on or working at, OSC 7501).
if [[ -n "$POINTMAN_BASH_INJECT" ]]; then
  __pointman_inject=$POINTMAN_BASH_INJECT
  builtin unset POINTMAN_BASH_INJECT
  if [[ "$__pointman_inject" == login ]]; then
    [ -r /etc/profile ] && builtin source /etc/profile
    for __pointman_rc in "$HOME/.bash_profile" "$HOME/.bash_login" "$HOME/.profile"; do
      [ -r "$__pointman_rc" ] && { builtin source "$__pointman_rc"; break; }
    done
  else
    for __pointman_rc in /etc/bash.bashrc /etc/bash/bashrc /etc/bashrc; do
      [ -r "$__pointman_rc" ] && { builtin source "$__pointman_rc"; break; }
    done
    [ -r "$HOME/.bashrc" ] && builtin source "$HOME/.bashrc"
  fi
  builtin unset __pointman_rc __pointman_inject
fi
if [[ "$-" == *i* ]]; then
  _pointman_prompt_mark() { builtin printf '\033]133;A\007'; }
  if [[ "$(builtin declare -p PROMPT_COMMAND 2>/dev/null)" == "declare -a"* ]]; then
    # bash runs each element of an array from 5.1; before that, only the first
    if (( BASH_VERSINFO[0] > 5 || (BASH_VERSINFO[0] == 5 && BASH_VERSINFO[1] >= 1) )); then
      PROMPT_COMMAND+=(_pointman_prompt_mark)
    else
      PROMPT_COMMAND[0]="${PROMPT_COMMAND[0]:+${PROMPT_COMMAND[0]}$'\n'}_pointman_prompt_mark"
    fi
  else
    PROMPT_COMMAND="${PROMPT_COMMAND:+$PROMPT_COMMAND$'\n'}_pointman_prompt_mark"
  fi
fi
"#;

/// A file of the node's for a shell's start, written when it isn't as it should be. False when it can't be.
#[cfg(unix)]
fn start_file(file: &Path, text: &str) -> bool {
    std::fs::read_to_string(file).ok().as_deref() == Some(text)
        || file.parent().is_some_and(|d| std::fs::create_dir_all(d).is_ok()) && std::fs::write(file, text).is_ok()
}

/// A shell's prompts marked (OSC 133 A), at which OSC 7501's working and blocked records end (osc-review, thread
/// 7940 [9347] P2-5): zsh from a folder of the node's in `dir` (ZSHENV), bash from its own --rcfile (BASH_ENV),
/// so the mark is added after your own files. fish marks its own; others don't, and their records end when the
/// program clears them or the shell exits.
#[cfg(unix)]
fn mark_prompts(cmd: &mut tokio::process::Command, name: &str, dir: &Path) {
    match name {
        "zsh" => {
            let zdot = dir.join("zsh");
            if start_file(&zdot.join(".zshenv"), ZSHENV) {
                cmd.env("ZDOTDIR", &zdot);
            }
        }
        "bash" => {
            let file = dir.join("bash").join("pointman.bash");
            if start_file(&file, BASH_ENV) {
                cmd.arg0("bash").arg("--rcfile").arg(&file).env("POINTMAN_BASH_INJECT", "login");
            }
        }
        _ => {}
    }
}

/// The shell, as a login shell (`-zsh`), in its own session with the PTY as its terminal, in
/// `folder`, with a small environment of its own (never the node's), its prompts marked (`dir` holds what
/// that takes). With `command`, it runs that line as an interactive shell would (`-zsh -i -c LINE`) and
/// becomes it, so a program started that way has your environment and no prompt is drawn.
#[cfg(unix)]
pub(crate) fn spawn_shell(
    shell: &Path,
    command: Option<&str>,
    folder: &Path,
    slave: OwnedFd,
    dir: &Path,
) -> std::io::Result<tokio::process::Child> {
    let name = shell.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "sh".into());
    let home = config::home();
    let user = account().0.unwrap_or_default();
    let mut cmd = tokio::process::Command::new(shell);
    cmd.arg0(format!("-{name}"))
        .current_dir(folder)
        .env_clear()
        .env("HOME", &home)
        .env("USER", &user)
        .env("LOGNAME", &user)
        .env("SHELL", shell)
        .env("PATH", wakes::session_path())
        .env("TERM", "xterm-256color")
        // 24-bit colour, which the apps' terminals draw: without it Neovim can't tell, and a colorscheme
        // with only hex colours shows none (James, thread 4841 [6896])
        .env("COLORTERM", "truecolor")
        .env("TERM_PROGRAM", "Pointman")
        .env("LANG", std::env::var("LANG").ok().filter(|l| !l.is_empty()).unwrap_or_else(|| "en_US.UTF-8".into()))
        .stdin(std::process::Stdio::from(slave.try_clone()?))
        .stdout(std::process::Stdio::from(slave.try_clone()?))
        .stderr(std::process::Stdio::from(slave))
        .kill_on_drop(true);
    if let Ok(tmp) = std::env::var("TMPDIR") {
        cmd.env("TMPDIR", tmp);
    }
    match command {
        Some(line) => {
            cmd.arg("-i").arg("-c").arg(line);
        }
        None => mark_prompts(&mut cmd, &name, dir),
    }
    // SAFETY: only async-signal-safe calls between fork and exec
    unsafe {
        cmd.pre_exec(|| {
            if libc::setsid() < 0 {
                return Err(std::io::Error::last_os_error());
            }
            if libc::ioctl(0, libc::TIOCSCTTY as _, 0) < 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    cmd.spawn()
}

/// Every process in a session (the shell's: its id is the shell's pid), whatever process group each is
/// in: the shell, and every job it started. Found by asking each process its session (`getsid`), since
/// a Mac's `pkill` and `ps` can't say. Never session 0 or 1.
#[cfg(unix)]
pub(crate) fn session_members(sid: u32) -> Vec<libc::pid_t> {
    if sid <= 1 {
        return Vec::new();
    }
    all_pids()
        .into_iter()
        // SAFETY: getsid only reads a process's session id
        .filter(|&p| p > 1 && unsafe { libc::getsid(p) } == sid as libc::pid_t)
        .collect()
}

/// Every process's pid: /proc's on Linux (where `ps` may not be on the PATH a keeper has, as on nixos), `ps`'s
/// on a Mac.
#[cfg(unix)]
fn all_pids() -> Vec<libc::pid_t> {
    if cfg!(target_os = "linux") {
        return std::fs::read_dir("/proc")
            .map(|d| d.flatten().filter_map(|e| e.file_name().to_str()?.parse().ok()).collect())
            .unwrap_or_default();
    }
    let Ok(out) =
        std::process::Command::new("ps").args(["-A", "-o", "pid="]).stderr(std::process::Stdio::null()).output()
    else {
        return Vec::new();
    };
    String::from_utf8_lossy(&out.stdout).split_whitespace().filter_map(|p| p.parse().ok()).collect()
}

/// A signal to every process in a session.
#[cfg(unix)]
pub(crate) fn signal_session(sid: u32, signal: libc::c_int) {
    for p in session_members(sid) {
        // SAFETY: a signal to a process in the shell's own session
        unsafe { libc::kill(p, signal) };
    }
}

/// Reads what's there now: Ok(0) at the end (the shell's gone: EIO on a Mac).
#[cfg(unix)]
pub(crate) fn read_master(fd: &OwnedFd, buf: &mut [u8]) -> std::io::Result<usize> {
    // SAFETY: reads into a buffer of its own length
    let n = unsafe { libc::read(fd.as_raw_fd(), buf.as_mut_ptr().cast(), buf.len()) };
    if n >= 0 {
        return Ok(n as usize);
    }
    let e = std::io::Error::last_os_error();
    if e.raw_os_error() == Some(libc::EIO) {
        return Ok(0);
    }
    Err(e)
}

#[cfg(unix)]
pub(crate) fn write_master(fd: &OwnedFd, buf: &[u8]) -> std::io::Result<usize> {
    // SAFETY: writes from a buffer of its own length
    let n = unsafe { libc::write(fd.as_raw_fd(), buf.as_ptr().cast(), buf.len()) };
    if n >= 0 {
        Ok(n as usize)
    } else {
        Err(std::io::Error::last_os_error())
    }
}

/// A keeper told to hang up (a terminal not carried on), and why.
async fn hung_up(to: &mut termkeep::Writer, why: impl Into<String>) -> String {
    let _ = to.hangup().await;
    why.into()
}

// ------------------------------------------------------------------------------- one terminal

/// Returns once a terminal is closed.
async fn shut(closed: &mut tokio::sync::watch::Receiver<bool>) {
    let _ = closed.wait_for(|c| *c).await;
}

enum Input {
    Keys(Vec<u8>),
    Resize(u16, u16),
    /// The keeper moves the epoch on; its answer goes here.
    NextEpoch(tokio::sync::oneshot::Sender<u32>),
    /// The keys the keeper hands a node started next.
    KeysOn(bool),
    /// Draw it again whole, for an app whose terminal has just been reset (a reattach).
    Redraw,
}

/// The app's frames, put in order whichever path they come by: the seq due next, and the ones above it
/// that came first (when, and what they held), until the gap fills or [`HOLD`] passes.
#[derive(Default)]
struct Inbox {
    next: u64,
    held: BTreeMap<u64, (Instant, Vec<u8>)>,
    /// A look at the gap is due.
    sweep: bool,
}

/// A direct path the app attached: what goes to its connection.
struct DirectPath {
    n: u64,
    tx: mpsc::UnboundedSender<Arc<str>>,
    /// Told when the node drops it.
    kill: Arc<Notify>,
}

impl DirectPath {
    fn send(&self, text: &Arc<str>) -> bool {
        self.tx.send(text.clone()).is_ok()
    }
}

/// A frame of the node's, kept until the app acks it (sent direct) or for a moment (through core).
struct Sent {
    seq: u64,
    frame: Arc<str>,
    /// Its sealed bytes.
    sealed: usize,
    /// Counted as gone direct.
    direct: bool,
    at: Instant,
}

/// Where the node's frames go: the next seq, the paths attached (the one attached last is `current`; none,
/// and they go through core), and what went on the current one without the app's ack.
#[derive(Default)]
struct Outbox {
    next: u64,
    paths: Vec<DirectPath>,
    current: Option<u64>,
    /// The last path's number.
    count: u64,
    unacked: VecDeque<Sent>,
    unacked_bytes: usize,
    /// Since the app's acks last moved, while frames wait for one.
    waiting: Option<Instant>,
    /// What went through core in the last [`VIA_CORE_KEPT`].
    via_core: VecDeque<Sent>,
}

impl Outbox {
    fn keep_unacked(&mut self, s: Sent) {
        if self.unacked.is_empty() {
            self.waiting = Some(Instant::now());
        }
        self.unacked_bytes += s.frame.len();
        self.unacked.push_back(s);
    }

    fn take_unacked(&mut self) -> Vec<Sent> {
        self.unacked_bytes = 0;
        self.waiting = None;
        self.unacked.drain(..).collect()
    }
}

struct Term {
    id: String,
    kind: Kind,
    /// What it's open on: `@handle` or the folder (for logs and the job's message).
    target: String,
    /// Its key, from which each epoch's comes.
    key: zeroize::Zeroizing<[u8; 32]>,
    crypt: RwLock<Crypt>,
    /// The epoch before a reattach, and when it moved on: the app's frames sealed under it a moment later
    /// (sent before it heard `resumed`) are dropped, not taken as someone else's.
    before: Mutex<Option<(Crypt, Instant)>>,
    /// While the stream's down (or, adopted, before it's first up): when it gives up waiting.
    away: Mutex<Option<Instant>>,
    keys: AtomicBool,
    /// The agent the person lets type in it, and until when; and when a renewal was last told.
    driver: Mutex<Option<Driver>>,
    driver_told: Mutex<Option<Instant>>,
    /// A shell's screen as a terminal draws it, for that agent to read; and told whenever output comes.
    screen: Option<Mutex<vt100::Parser>>,
    /// A shell's programs' statuses (OSC 7501), and the records they raised.
    status: Option<Mutex<crate::osc7501::Tracker>>,
    raised: Mutex<crate::needlink::NeedSet>,
    drawn: Notify,
    /// Output chunks drawn so far, for an agent's `send` to see when the shell has answered.
    drawn_n: AtomicU64,
    /// The device that signed its open: its frames then start with a tag (0x00 keys, 0x01 a control).
    signer: Option<String>,
    /// Whether core's plaintext `keys` counts.
    plain_keys: bool,
    inbox: Mutex<Inbox>,
    outbox: Mutex<Outbox>,
    activity: Mutex<Instant>,
    /// The last input or output (keep-awake's working mode counts a terminal for a while after it: awake/).
    io: Mutex<Instant>,
    opened: Instant,
    bytes_in: AtomicU64,
    bytes_out: AtomicU64,
    /// Sealed bytes that went on direct paths, app → node and node → app: core didn't see them.
    direct_up: AtomicU64,
    direct_down: AtomicU64,
    input: mpsc::UnboundedSender<Input>,
    /// Set when it's closed: its task stops, and its job ends.
    closed: tokio::sync::watch::Sender<bool>,
    /// Why it closed.
    reason: Mutex<Option<String>>,
}

impl Term {
    fn touch(&self) {
        *self.activity.lock().unwrap() = Instant::now();
    }

    fn is_closed(&self) -> bool {
        *self.closed.borrow()
    }

    fn is_away(&self) -> bool {
        self.away.lock().unwrap().is_some()
    }

    fn epoch(&self) -> u32 {
        self.crypt.read().unwrap().epoch
    }

    /// A shell's output, onto its screen; anyone waiting for something on it looks again.
    fn drew(&self, bytes: &[u8]) {
        if let Some(screen) = &self.screen {
            screen.lock().unwrap().process(bytes);
            self.drawn_n.fetch_add(1, Ordering::Relaxed);
            self.drawn.notify_waiters();
        }
    }

    fn screen_now(&self, lines: usize) -> String {
        self.screen.as_ref().map(|s| screen_text(&mut s.lock().unwrap(), lines)).unwrap_or_default()
    }
}

pub struct Options {
    pub allow_file: PathBuf,
    /// This machine's name, as commands name it.
    pub machine: String,
    /// Where the record of used keys goes.
    pub state_dir: PathBuf,
    /// The shell to open [default: the person's login shell].
    pub shell: Option<PathBuf>,
    pub idle: Duration,
    pub max_life: Duration,
    /// Signed requests' nonces, shared with the questions' answers.
    pub nonces: Arc<Nonces>,
    /// The devices that joined the network, asked of core and checked here (joined.rs).
    pub joined: Arc<crate::joined::Joined>,
    /// The direct listener's port, on every interface (agent.toml's `[terminals] direct_port`); 0: none.
    pub direct_port: u16,
    /// Listen only here instead (tests: `127.0.0.1:0`).
    pub direct_listen: Option<SocketAddr>,
    /// How the iroh endpoint reaches out (agent.toml's `[terminals] iroh`), and its key's file.
    pub iroh: irohpaths::Mode,
    pub iroh_key: PathBuf,
    /// Its home relay's connection, as the health check says it (VOICE-22).
    pub relay: Arc<irohpaths::RelayWatch>,
    /// This program: each shell's keeper is `<keeper> term-keep`.
    pub keeper: PathBuf,
    /// The path the node runs from, which stays its own through an update (termkeep::node_exe): on Linux a
    /// keeper answers whatever file is there when a node connects.
    pub node_exe: PathBuf,
}

/// A grant to control a pane, once checked ([`Terminals::control_grant`]): when it ends (unix seconds), whose device
/// signed it (by handle, empty for a device pinned before handles), and the device's name.
pub(crate) struct ControlGrant {
    pub until: i64,
    pub by: String,
    pub device: String,
}

/// A grant to control a pane lasts at most this long after it was signed.
const CONTROL_SECONDS: i64 = 3600;

pub struct Terminals {
    /// This, for the tasks the listener's changes start.
    me: std::sync::Weak<Terminals>,
    opts: Options,
    stream: Arc<Stream>,
    sessions: Arc<Sessions>,
    vault: Arc<Vault>,
    open: Mutex<HashMap<String, Arc<Term>>>,
    /// Ids being opened: taken before the first await, so two opens of one id, or a ninth
    /// terminal, can't slip in between a check and the open.
    opening: Mutex<HashSet<String>>,
    used: Mutex<UsedKeys>,
    /// The direct listener, and whether it's on every interface (a terminal, video or call pane is open) or on
    /// this machine's loopback only (the local API's, always up: MB-730).
    direct: Mutex<Option<(direct::Listener, bool)>>,
    /// The local API (local.rs), once the node has one: it keeps the listener up.
    local: std::sync::OnceLock<Arc<crate::local::Local>>,
    /// Connections to it now.
    live: Arc<AtomicUsize>,
    /// The iroh endpoint, from the first terminal on (none when it's off or couldn't start).
    iroh: tokio::sync::OnceCell<Option<irohpaths::Iroh>>,
    /// Its streams now: a budget of their own, apart from the listener's.
    iroh_live: Arc<AtomicUsize>,
    /// The node is stopping: its terminals are left for the next one (their keepers, their state).
    stopping: AtomicBool,
    /// Where programs' statuses become records (none until the node has a registry).
    needs: std::sync::OnceLock<Arc<dyn crate::needlink::NeedSink>>,
    /// Other protocols on the iroh endpoint: moves' offered conversations (moveoffer.rs), deliveries' files
    /// (fileoffer.rs).
    also: std::sync::Mutex<Vec<irohpaths::Also>>,
    /// Video panes open here (video.rs): their frames take the same listener and iroh endpoint.
    videos: Arc<crate::video::Videos>,
    /// Call panes open here (call.rs): their sound does too.
    calls: Arc<crate::call::Calls>,
}

/// An id being opened; let go when the open's done, whichever way.
struct Opening<'a>(&'a Terminals, String);

impl Drop for Opening<'_> {
    fn drop(&mut self) {
        self.0.opening.lock().unwrap().remove(&self.1);
        // an open that failed leaves no listener up for nothing
        self.0.stop_listening_if_idle();
    }
}

impl Terminals {
    pub fn new(opts: Options, stream: Arc<Stream>, sessions: Arc<Sessions>, vault: Arc<Vault>) -> Arc<Self> {
        let used = UsedKeys::load(opts.state_dir.join("terminal-keys"));
        Arc::new_cyclic(|me| Terminals {
            me: me.clone(),
            opts,
            stream,
            sessions,
            vault,
            open: Mutex::default(),
            opening: Mutex::default(),
            used: Mutex::new(used),
            direct: Mutex::default(),
            local: std::sync::OnceLock::new(),
            live: Arc::default(),
            iroh: tokio::sync::OnceCell::new(),
            iroh_live: Arc::default(),
            stopping: AtomicBool::new(false),
            needs: std::sync::OnceLock::new(),
            also: std::sync::Mutex::default(),
            videos: Arc::default(),
            calls: Arc::default(),
        })
    }

    /// Where shells' programs' statuses become records.
    /// How long ago each terminal open here had input or output (keep-awake's working mode counts one for
    /// `linger` after: awake/).
    pub fn io_ages(&self) -> Vec<Duration> {
        self.open.lock().unwrap().values().map(|t| t.io.lock().unwrap().elapsed()).collect()
    }

    pub fn set_needs(&self, sink: Arc<dyn crate::needlink::NeedSink>) {
        let _ = self.needs.set(sink);
    }

    /// Another protocol the iroh endpoint serves, added before it starts.
    pub fn add_also(&self, also: irohpaths::Also) {
        self.also.lock().unwrap().push(also);
    }

    /// The iroh endpoint, started if it isn't yet; none when it's off or couldn't start (moves carry a
    /// conversation over it, moveoffer.rs).
    pub async fn iroh_endpoint(self: &Arc<Self>) -> Option<iroh::Endpoint> {
        self.iroh().await.map(|i| i.endpoint.clone())
    }

    /// A shell's output at `at` in its stream, read for OSC 7501: its records kept, and raised; the replies to
    /// write back to it. What it read is kept with the shell's state when it changed something or was answered,
    /// so a node after this one carries on from there (osc-review, thread 7940 [9347]).
    fn program_status(&self, term: &Term, at: u64, bytes: &[u8]) -> Vec<Vec<u8>> {
        let Some(status) = &term.status else { return Vec::new() };
        let (fed, kept) = {
            let mut t = status.lock().unwrap();
            let was_midway = t.midway();
            let fed = t.feed_at(at, bytes);
            // kept, before the output's acked, when it changed something, was answered, or is (or was) partway
            // into a sequence the next node must carry on
            let keep = fed.changed || !fed.replies.is_empty() || was_midway || t.midway();
            (fed, keep.then(|| t.kept()))
        };
        for why in &fed.ignored {
            debug!("terminal {}: a program's status not taken ({why})", term.id);
        }
        if let Some(k) = kept {
            self.keep_status(&term.id, &k);
        }
        if fed.changed {
            self.raise_status(term);
        }
        fed.replies
    }

    /// Where a shell's program status is kept between nodes, beside its keeper's socket.
    fn status_file(&self, id: &str) -> PathBuf {
        self.terms_dir().join(format!("{id}.needs.json"))
    }

    #[cfg(unix)]
    fn keep_status(&self, id: &str, k: &crate::osc7501::Kept) {
        let file = self.status_file(id);
        let tmp = file.with_extension("json.tmp");
        let wrote = serde_json::to_vec(k).map_err(|e| e.to_string()).and_then(|bytes| {
            std::fs::OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(true)
                .mode(0o600)
                .open(&tmp)
                .and_then(|mut f| f.write_all(&bytes))
                .and_then(|()| std::fs::rename(&tmp, &file))
                .map_err(|e| e.to_string())
        });
        if let Err(e) = wrote {
            warn!("terminal {id}: keeping its programs' status: {e}");
        }
    }

    /// Windows: the status file is owner-only, which isn't there yet (MB-361), so it isn't kept.
    #[cfg(windows)]
    fn keep_status(&self, id: &str, _k: &crate::osc7501::Kept) {
        warn!("terminal {id}: keeping its programs' status: {}", crate::compat::not_yet("owner-only files"));
    }

    /// What a node before this one kept of a shell's program status, if anything.
    fn kept_status(&self, id: &str) -> Option<crate::osc7501::Kept> {
        std::fs::read(self.status_file(id)).ok().and_then(|b| serde_json::from_slice(&b).ok())
    }

    /// What a shell's programs need of a person now, as records: blocked, failed and done.
    fn raise_status(&self, term: &Term) {
        let (Some(sink), Some(status)) = (self.needs.get(), &term.status) else { return };
        let now = status_records(&term.id, &term.target, &status.lock().unwrap().records);
        term.raised.lock().unwrap().sync(sink.as_ref(), now);
    }

    /// Takes the stream's terminal frames; carries on with what a node before this one left; holds the
    /// terminals while the stream's down and claims them when it's back (or closes them, for a core that
    /// doesn't take them back); closes idle ones, and ones that waited too long.
    pub fn start(self: &Arc<Self>) {
        let (tx, mut rx) = mpsc::unbounded_channel();
        self.stream.take_terminal_frames(tx);
        // a node that takes terminals has iroh up from the start, so its terminals' `opened` can say where it is
        if self.stream.takes("terminal.open") {
            let me = self.clone();
            tokio::spawn(async move {
                let _ = me.iroh().await;
            });
        }
        let me = self.clone();
        tokio::spawn(async move {
            while let Some(frame) = rx.recv().await {
                me.on_frame(&frame);
            }
        });
        if !termkeep::outlives_updates() {
            info!(
                "this node is signed ad hoc, so a keeper won't know its next version: its terminals close when it \
                 stops or loses core, as they did before resume"
            );
        }
        let me = self.clone();
        tokio::spawn(async move {
            me.adopt().await;
            // the registry's first set can go now, with what the adopted shells' programs said
            if let Some(sink) = me.needs.get() {
                sink.adopted();
            }
            let mut up = me.stream.watch_up();
            loop {
                if up.wait_for(|u| *u).await.is_err() {
                    return;
                }
                me.back();
                if up.wait_for(|u| !*u).await.is_err() {
                    return;
                }
                me.away().await;
            }
        });
        let me = self.clone();
        tokio::spawn(async move {
            let every = (me.opts.idle / 4).clamp(Duration::from_millis(50), Duration::from_secs(5));
            loop {
                tokio::time::sleep(every).await;
                let due: Vec<(String, &str, bool)> = me
                    .terms()
                    .iter()
                    .filter_map(|t| {
                        if t.away.lock().unwrap().is_some_and(|until| Instant::now() >= until) {
                            Some((t.id.clone(), "the node lost its connection to core", false))
                        } else if t.kind != Kind::Shell && t.opened.elapsed() >= me.opts.max_life {
                            Some((t.id.clone(), "open too long", true))
                        } else if t.kind != Kind::Shell
                            && !t.is_away()
                            && t.activity.lock().unwrap().elapsed() >= me.opts.idle
                        {
                            Some((t.id.clone(), "idle", true))
                        } else {
                            None
                        }
                    })
                    .collect();
                for (id, why, tell) in due {
                    me.close(&id, why, tell);
                }
                // an agent's time in a shell runs out
                let now = unix_now();
                for t in me.terms() {
                    let over = t.driver.lock().unwrap().as_ref().is_some_and(|d| d.until <= now);
                    if over {
                        me.set_driver(&t, None, "its time ran out");
                    }
                }
            }
        });
    }

    /// The node is stopping (an update, a restart): its terminals stay as they are for the node started next,
    /// rather than close as their jobs are dropped. A node whose terminals can't outlive an update
    /// (termkeep::outlives_updates) closes them instead, as before resume, and waits a moment for their keepers
    /// to hang up.
    pub async fn stop(&self) {
        if !termkeep::outlives_updates() {
            let ids = self.ids();
            for id in &ids {
                self.close(id, "the node stopped (signed ad hoc, it can't keep terminals)", true);
            }
            let dir = self.terms_dir();
            let until = Instant::now() + Duration::from_secs(5);
            while ids.iter().any(|id| termkeep::socket_path(&dir, id).exists()) && Instant::now() < until {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        }
        self.stopping.store(true, Ordering::Relaxed);
    }

    fn terms(&self) -> Vec<Arc<Term>> {
        self.open.lock().unwrap().values().cloned().collect()
    }

    fn ids(&self) -> Vec<String> {
        self.open.lock().unwrap().keys().cloned().collect()
    }

    // --------------------------------------------------------------------------- resume

    /// The stream dropped: with a core that takes terminals back (its last welcome's `term_resume`), each
    /// waits for it, a little longer than core holds it: its output held, its direct paths dropped, and at
    /// once in its next epoch, so nothing from before can be replayed into it. With any other core, each
    /// closes.
    async fn away(self: &Arc<Self>) {
        let hold = self.stream.term_resume().filter(|_| termkeep::outlives_updates());
        let Some(hold) = hold else {
            let ids = self.ids();
            if !ids.is_empty() && !termkeep::outlives_updates() {
                info!("the stream dropped: {} terminal(s) close (signed ad hoc, this node can't keep them)", ids.len());
            }
            for id in ids {
                self.close(&id, "the node lost its connection to core", false);
            }
            return;
        };
        let until = Instant::now() + hold + AWAY_GRACE;
        let terms = self.terms();
        for t in &terms {
            *t.away.lock().unwrap() = Some(until);
            let mut out = t.outbox.lock().unwrap();
            for p in out.paths.drain(..) {
                p.kill.notify_one();
            }
            out.current = None;
        }
        for t in &terms {
            self.move_epoch(t).await;
        }
        if !terms.is_empty() {
            info!(
                "the stream dropped: {} terminal(s) wait up to {} s for it",
                terms.len(),
                (hold + AWAY_GRACE).as_secs()
            );
        }
    }

    /// The opener's app is back for a shell it kept (`term_ctl reattach`, through core; James, 6653 [7831],
    /// ttyapp [7832]): the terminal goes into its next epoch as on resume (the key and the counts each way
    /// start again, its direct paths go), the app hears `resumed` with `screen: true`, and the screen is drawn
    /// again whole under the new key, a shell's from its vt100 model, a session's from its pane. Meanwhile
    /// it's away: what it prints waits, and app frames (sealed under the epoch before) are dropped rather than
    /// closing it. Core can send one too, but it only moves the epoch on: it never has the key.
    async fn reattach(self: Arc<Self>, term: Arc<Term>) {
        if term.is_away() || term.is_closed() {
            return;
        }
        *term.away.lock().unwrap() = Some(Instant::now() + REATTACH_WITHIN);
        let before = Crypt::new(&term.key, term.epoch());
        {
            let mut out = term.outbox.lock().unwrap();
            for p in out.paths.drain(..) {
                p.kill.notify_one();
            }
            out.current = None;
        }
        self.move_epoch(&term).await;
        if term.is_closed() {
            return;
        }
        *term.before.lock().unwrap() = Some((before, Instant::now()));
        self.ctl(&term.id, "resumed", json!({"epoch": term.epoch(), "screen": true}));
        *term.activity.lock().unwrap() = Instant::now();
        *term.away.lock().unwrap() = None;
        let _ = term.input.send(Input::Redraw);
        info!("terminal {}: its app is back, in epoch {}", term.id, term.epoch());
    }

    /// A terminal into its next epoch: the keeper's count plus one, kept there before it answers, so no two
    /// nodes ever seal under the same one. Everything starts again in it: the key, the counts each way, what
    /// was held or unacked. One whose keeper doesn't answer closes.
    async fn move_epoch(&self, t: &Arc<Term>) {
        let (tx, rx) = tokio::sync::oneshot::channel();
        let moved = t.input.send(Input::NextEpoch(tx)).is_ok();
        match tokio::time::timeout(Duration::from_secs(5), rx).await {
            Ok(Ok(epoch)) if moved && epoch > t.epoch() => {
                let mut out = t.outbox.lock().unwrap();
                let mut inbox = t.inbox.lock().unwrap();
                *t.crypt.write().unwrap() = Crypt::new(&t.key, epoch);
                *out = Outbox { count: out.count, ..Outbox::default() };
                *inbox = Inbox::default();
            }
            _ => {
                warn!("terminal {}: its keeper didn't move its epoch on", t.id);
                self.close(&t.id, "its keeper didn't answer", false);
            }
        }
    }

    /// The stream is back: the terminals that waited, each already in its next epoch, are claimed (`term_ctl
    /// {op: "resume"}`), and on from there; core answers a claim it can't take with `close`. For a core that
    /// doesn't take terminals back, they close.
    fn back(&self) {
        let waiting: Vec<Arc<Term>> = self.terms().into_iter().filter(|t| t.is_away() && !t.is_closed()).collect();
        if waiting.is_empty() {
            return;
        }
        if self.stream.term_resume().is_none() {
            for t in waiting {
                self.close(&t.id, "core doesn't take terminals back", true);
            }
            return;
        }
        let claims: Vec<Value> = waiting.iter().map(|t| json!({"id": t.id, "epoch": t.epoch()})).collect();
        let sent = self.stream.send_frame(json!({"t": "term_ctl", "op": "resume", "terminals": claims}).to_string());
        for t in &waiting {
            *t.away.lock().unwrap() = None;
        }
        info!(
            "the stream is back: {} terminal(s) claimed{}",
            claims.len(),
            if sent { "" } else { ", but core wasn't told" }
        );
    }

    fn terms_dir(&self) -> PathBuf {
        self.opts.state_dir.join("terms")
    }

    /// A keeper for a new terminal (a shell's starts the shell), told what it holds.
    #[cfg(unix)]
    async fn keeper_for(
        &self,
        spec: termkeep::Spec,
        held: &termkeep::Held,
    ) -> Result<(termkeep::Reader, termkeep::Writer), String> {
        let dir = spec.dir.clone();
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&dir)
            .map_err(|e| format!("{}: {e}", dir.display()))?;
        termkeep::start(&self.opts.keeper, &spec).await?;
        let (mut from, mut to) =
            termkeep::connect(&dir, &held.id).await.map_err(|e| format!("the terminal's keeper: {e}"))?;
        let told = async {
            to.setup(held).await.ok()?;
            match from.recv().await? {
                FromKeeper::Held(h) if h.id == held.id => Some(()),
                _ => None,
            }
        };
        match tokio::time::timeout(Duration::from_secs(5), told).await {
            Ok(Some(())) => Ok((from, to)),
            _ => {
                let _ = to.hangup().await;
                Err("the terminal's keeper didn't take it".into())
            }
        }
    }

    /// Windows: a terminal's keeper holds a PTY, which isn't there yet (MB-358).
    #[cfg(windows)]
    async fn keeper_for(
        &self,
        spec: termkeep::Spec,
        _held: &termkeep::Held,
    ) -> Result<(termkeep::Reader, termkeep::Writer), String> {
        termkeep::start(&self.opts.keeper, &spec).await?;
        Err(crate::compat::not_yet("terminals").to_string())
    }

    /// At start: the terminals a node before this one left, from their keepers (each holds its key and
    /// epoch), as if the stream had just dropped, and each in its next epoch, for this node to claim once
    /// it's connected. One whose device isn't trusted here any more is closed, its keeper too.
    async fn adopt(self: &Arc<Self>) {
        let dir = self.terms_dir();
        for id in termkeep::found(&dir).await {
            match self.adopt_one(&dir, &id).await {
                Ok(what) => info!("terminal {id} carried on from the last node: {what}"),
                Err(why) => warn!("terminal {id} not carried on: {why}"),
            }
        }
        // the program status of shells not carried on goes with them
        let open = self.ids();
        for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if name.strip_suffix(".needs.json").is_some_and(|id| !open.iter().any(|o| o == id)) {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }

    async fn adopt_one(self: &Arc<Self>, dir: &Path, id: &str) -> Result<String, String> {
        // (from a file an update may have replaced since: on Linux the same user is enough, termkeep.rs)
        let (mut from, mut to) = termkeep::connect_to_adopt(dir, id).await.map_err(|e| format!("its keeper: {e}"))?;
        // from here on, a terminal not carried on is hung up rather than left to its keeper's 120 s
        let held = match tokio::time::timeout(Duration::from_secs(5), from.recv()).await {
            Ok(Some(FromKeeper::Held(h))) if h.id == id => h,
            _ => return Err(hung_up(&mut to, "its keeper said nothing of it").await),
        };
        let kind = match held.kind.as_str() {
            "shell" => Kind::Shell,
            "session" => Kind::Session,
            other => return Err(hung_up(&mut to, format!("a {other:?} terminal")).await),
        };
        // opened by a device still trusted here
        let allow = match Allow::load(&self.opts.allow_file) {
            Ok(a) => a,
            Err(e) => return Err(hung_up(&mut to, e).await),
        };
        let trusted = match &held.signer {
            Some(fp) => self.opts.joined.trusts(fp, &allow).await,
            None => true,
        };
        match &held.signer {
            Some(fp) if !trusted => return Err(hung_up(&mut to, format!("{fp} isn't trusted here any more")).await),
            None if allow.requires(kind.as_str()) => {
                return Err(hung_up(
                    &mut to,
                    format!("this machine opens a {} only when a device signs it", kind.as_str()),
                )
                .await)
            }
            _ => {}
        }
        if held.kind != "shell" && unix_now().saturating_sub(held.opened) >= self.opts.max_life.as_secs() {
            return Err(hung_up(&mut to, "open too long").await);
        }
        let mut raw = B64.decode(&held.key).unwrap_or_default();
        let key: Result<[u8; 32], _> = raw.as_slice().try_into();
        raw.zeroize();
        let Ok(key) = key else { return Err(hung_up(&mut to, "its key isn't one").await) };
        let key = zeroize::Zeroizing::new(key);
        let pane = match (kind, &held.handle) {
            (Kind::Session, Some(handle)) => match self.sessions.pane_of(handle).await {
                Ok(Some(pane)) => Some(pane),
                _ => return Err(hung_up(&mut to, format!("@{handle} has no session open on this machine")).await),
            },
            (Kind::Session, None) => return Err(hung_up(&mut to, "a session with no agent").await),
            (Kind::Shell, _) => None,
        };
        let (term, input) = self.register(&held, kind, &key, Some(Instant::now() + ADOPTED_WAIT), (80, 24));
        // what its programs said before, raised again (it never left Needs you for long: needs.rs waits for this)
        self.raise_status(&term);
        match pane {
            Some(pane) => tokio::spawn(self.clone().run_session(term.clone(), pane, from, to, input)),
            None => tokio::spawn(self.clone().run_shell(term.clone(), from, to, input)),
        };
        // never in its last epoch: nothing from before can be replayed into it
        self.move_epoch(&term).await;
        // its direct paths attach again, on the port `opened` said
        let _ = self.listening().await;
        Ok(format!("{} on {}, epoch {}", held.kind, held.target, term.epoch()))
    }

    fn ctl(&self, id: &str, op: &str, mut extra: Value) {
        extra["t"] = json!("term_ctl");
        extra["id"] = json!(id);
        extra["op"] = json!(op);
        if !self.stream.send_frame(extra.to_string()) {
            debug!("terminal {id}: {op} not sent (no stream)");
        }
    }

    /// Sends output to the app, sealed, in frames of at most [`CHUNK`]: on its direct path, else through
    /// core.
    fn output(&self, term: &Term, bytes: &[u8]) {
        if !bytes.is_empty() {
            *term.io.lock().unwrap() = Instant::now();
        }
        for chunk in bytes.chunks(CHUNK) {
            let mut out = term.outbox.lock().unwrap();
            let seq = out.next;
            out.next += 1;
            let data = term.crypt.read().unwrap().sealer.seal(TO_APP, seq, chunk);
            let frame: Arc<str> = json!({"t": "term", "id": term.id, "seq": seq, "data": data}).to_string().into();
            let sent = Sent { seq, frame, sealed: chunk.len() + 16, direct: false, at: Instant::now() };
            if self.send_out(term, &mut out, sent) {
                term.bytes_out.fetch_add(chunk.len() as u64, Ordering::Relaxed);
            }
        }
    }

    /// One of the node's frames: on the current path, kept until the app acks it; else through core. False
    /// when it went nowhere.
    fn send_out(&self, term: &Term, out: &mut Outbox, mut s: Sent) -> bool {
        if let Some(n) = out.current {
            if out.paths.iter().find(|p| p.n == n).is_some_and(|p| p.send(&s.frame)) {
                term.direct_down.fetch_add(s.sealed as u64, Ordering::Relaxed);
                s.direct = true;
                out.keep_unacked(s);
                if out.unacked.len() > MAX_UNACKED_FRAMES || out.unacked_bytes > MAX_UNACKED_BYTES {
                    warn!("terminal {}: path {n} has {} frames unacked: dropped", term.id, out.unacked.len());
                    self.drop_path(term, out, n);
                }
                return true;
            }
            // its connection's gone: what it carried goes again through core, and so does this
            self.drop_path(term, out, n);
        }
        self.via_core(term, out, s)
    }

    /// A frame through core, kept a moment in case a path attaches while it's still queued there. One that
    /// went direct before isn't counted as direct any more: core counts it.
    fn via_core(&self, term: &Term, out: &mut Outbox, mut s: Sent) -> bool {
        if s.direct {
            term.direct_down.fetch_sub(s.sealed as u64, Ordering::Relaxed);
            s.direct = false;
        }
        if !self.stream.send_frame(s.frame.to_string()) {
            return false;
        }
        s.at = Instant::now();
        out.via_core.push_back(s);
        while out.via_core.front().is_some_and(|f| f.at.elapsed() > VIA_CORE_KEPT)
            || out.via_core.len() > MAX_UNACKED_FRAMES / 2
        {
            out.via_core.pop_front();
        }
        true
    }

    /// What the current path carried without the app's ack, again through core, before anything new.
    fn drain_to_core(&self, term: &Term, out: &mut Outbox) -> usize {
        let again = out.take_unacked();
        let n = again.len();
        for s in again {
            self.via_core(term, out, s);
        }
        n
    }

    /// A path gone, or given up on. Core hears when the last one's gone (first, so the app hears it before
    /// the frames that follow); when it was the one the node sent on, what it carried without the app's ack
    /// goes again through core, before anything new.
    fn drop_path(&self, term: &Term, out: &mut Outbox, n: u64) {
        let Some(i) = out.paths.iter().position(|p| p.n == n) else { return };
        let path = out.paths.remove(i);
        path.kill.notify_one();
        if term.is_closed() {
            return;
        }
        if out.paths.is_empty() {
            self.ctl(&term.id, "direct", json!({"on": false}));
        }
        if out.current == Some(n) {
            out.current = None;
            let again = self.drain_to_core(term, out);
            info!("terminal {}: path {n} dropped; through core again ({again} frames sent again)", term.id);
        }
    }

    /// A path the app just attached: the one the node sends on from now. What went through core a moment
    /// ago (while it's still queued there) and what the last path carried without an ack go on it first, and
    /// are kept until acked. When the terminal has [`direct::PER_TERMINAL`] already, the oldest one not in use
    /// goes. None when it's closed.
    fn attach_path(&self, term: &Term, tx: mpsc::UnboundedSender<Arc<str>>) -> Option<(u64, Arc<Notify>)> {
        let mut out = term.outbox.lock().unwrap();
        if term.is_closed() {
            return None;
        }
        if out.paths.len() >= direct::PER_TERMINAL {
            let current = out.current;
            if let Some(oldest) = out.paths.iter().map(|p| p.n).filter(|n| Some(*n) != current).min() {
                info!("terminal {}: path {oldest} goes for a new one ({} at most)", term.id, direct::PER_TERMINAL);
                self.drop_path(term, &mut out, oldest);
            }
        }
        out.count += 1;
        let n = out.count;
        let kill = Arc::new(Notify::new());
        let path = DirectPath { n, tx, kill: kill.clone() };
        let mut first: Vec<Sent> = out.take_unacked();
        if self.stream.backlog() > 0 {
            first.extend(out.via_core.drain(..));
        }
        first.sort_by_key(|s| s.seq);
        first.dedup_by_key(|s| s.seq);
        for s in first {
            path.send(&s.frame);
            out.keep_unacked(s);
        }
        out.paths.push(path);
        out.current = Some(n);
        if out.paths.len() == 1 {
            self.ctl(&term.id, "direct", json!({"on": true}));
        }
        Some((n, kill))
    }

    /// The app has taken the node's frames up to `seq`. An ack above what was sent is someone else's (the
    /// cleartext around the frames can be forged on the way): ignored.
    fn acked(&self, term: &Term, seq: u64) {
        let mut out = term.outbox.lock().unwrap();
        if seq >= out.next {
            debug!("terminal {}: an ack of {seq}, above what was sent; ignored", term.id);
            return;
        }
        let before = out.unacked.len();
        while out.unacked.front().is_some_and(|s| s.seq <= seq) {
            let s = out.unacked.pop_front().expect("one's there");
            out.unacked_bytes -= s.frame.len();
        }
        if out.unacked.len() < before {
            out.waiting = (!out.unacked.is_empty()).then(Instant::now);
        }
    }

    /// Drops path `n` when it's the one the node sends on and the app's acks haven't moved for [`STALL`]
    /// while frames wait: a slow path that keeps acking is slow, not dead.
    fn check_stall(&self, term: &Term, n: u64) {
        let mut out = term.outbox.lock().unwrap();
        if out.current == Some(n) && out.waiting.is_some_and(|w| w.elapsed() >= STALL) {
            warn!("terminal {}: path {n} hasn't acked for {} s: dropped", term.id, STALL.as_secs());
            self.drop_path(term, &mut out, n);
        }
    }

    /// Whether the terminal's output waits: while it waits for the stream; on a direct path while half of
    /// what it may carry unacked is (so a path that's only busy is never taken for dead); through core while
    /// the stream is behind.
    fn behind(&self, term: &Term) -> bool {
        if term.is_away() {
            return true;
        }
        let out = term.outbox.lock().unwrap();
        if out.current.is_some() {
            out.unacked_bytes >= MAX_UNACKED_BYTES / 2 || out.unacked.len() >= MAX_UNACKED_FRAMES / 2
        } else {
            self.stream.backlog() > BACKLOG
        }
    }

    /// The direct listener's port, the listener started if it isn't up. None when it's off or can't listen.
    /// The port a listener that just stopped let go of can take a moment to be free again: a few tries.
    async fn listening(self: &Arc<Self>) -> Option<u16> {
        for _ in 0..20 {
            match self.try_listening() {
                Err(e) if e.kind() == std::io::ErrorKind::AddrInUse => {
                    tokio::time::sleep(Duration::from_millis(50)).await
                }
                Err(e) => {
                    warn!(
                        "direct paths: can't listen on port {}: {e}; terminals go through core",
                        self.opts.direct_port
                    );
                    return None;
                }
                Ok(port) => return port,
            }
        }
        warn!("direct paths: port {} is in use; terminals go through core", self.opts.direct_port);
        None
    }

    fn try_listening(self: &Arc<Self>) -> std::io::Result<Option<u16>> {
        let mut d = self.direct.lock().unwrap();
        if let Some((l, wide)) = d.as_ref() {
            if *wide {
                return Ok(Some(l.port));
            }
            // only the loopback is up (the local API's): let it go, and listen on every interface
            *d = None;
        }
        if self.opts.direct_port == 0 && self.opts.direct_listen.is_none() {
            return Ok(None);
        }
        let (sockets, port) = direct::bind(self.opts.direct_port, self.opts.direct_listen)?;
        info!("direct paths: listening on port {port}");
        *d = Some((self.start_listener(sockets, port), true));
        Ok(Some(port))
    }

    fn start_listener(self: &Arc<Self>, sockets: Vec<tokio::net::TcpListener>, port: u16) -> direct::Listener {
        let me = Arc::downgrade(self);
        let on: Arc<dyn Fn(TcpStream, direct::Conn) + Send + Sync> = Arc::new(move |tcp, conn| {
            if let Some(me) = me.upgrade() {
                tokio::spawn(me.path(tcp, conn));
            }
        });
        direct::Listener::start(sockets, port, self.live.clone(), on)
    }

    /// The local API's listener (MB-730): up from the node's start, on this machine's loopback only, until a
    /// terminal or pane needs every interface; back to the loopback when none does. No direct port, no listener.
    pub fn set_local(self: &Arc<Self>, local: Arc<crate::local::Local>) {
        let _ = self.local.set(local);
        let me = self.clone();
        tokio::spawn(async move { me.listen_loopback().await });
    }

    /// The loopback listener, unless a listener is up already. The port a listener that just stopped let go of can
    /// take a moment to be free again: a few tries, as [`Terminals::listening`].
    async fn listen_loopback(self: Arc<Self>) {
        if (self.opts.direct_port == 0 && self.opts.direct_listen.is_none()) || self.local.get().is_none() {
            return;
        }
        for _ in 0..40 {
            {
                let mut d = self.direct.lock().unwrap();
                if d.is_some() {
                    return;
                }
                // tests name the address to listen on (`--direct-listen 127.0.0.1:0`); it is a loopback one
                let bound = match self.opts.direct_listen {
                    Some(addr) => direct::bind(0, Some(addr)),
                    None => direct::bind_loopback(self.opts.direct_port),
                };
                match bound {
                    Ok((sockets, port)) => {
                        info!("local API: listening on 127.0.0.1:{port}");
                        *d = Some((self.start_listener(sockets, port), false));
                        return;
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::AddrInUse => {}
                    Err(e) => {
                        warn!("local API: can't listen: {e}");
                        return;
                    }
                }
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        warn!("local API: port {} is in use", self.opts.direct_port);
    }

    /// The listener stops once no terminal is open or opening, and no video or call pane is open.
    fn stop_listening_if_idle(&self) {
        let mut d = self.direct.lock().unwrap();
        if d.is_some()
            && self.open.lock().unwrap().is_empty()
            && self.opening.lock().unwrap().is_empty()
            && self.videos.is_empty()
            && self.calls.is_empty()
        {
            *d = None;
            if self.local.get().is_some() && (self.opts.direct_port != 0 || self.opts.direct_listen.is_some()) {
                info!("direct paths: no terminal open; back to the loopback only");
                if let Ok(rt) = tokio::runtime::Handle::try_current() {
                    // the sockets close when their accept tasks do, a moment on: listen_loopback tries again
                    let me = self.me.upgrade();
                    if let Some(me) = me {
                        rt.spawn(me.listen_loopback());
                    }
                }
            } else {
                info!("direct paths: no terminal open; not listening");
            }
        }
    }

    /// One connection to the listener: the WebSocket at `/term` (or `/video`, a video pane's, or `/call`, a call
    /// pane's), then a path as any other.
    async fn path(self: Arc<Self>, tcp: TcpStream, conn: direct::Conn) {
        let peer = tcp.peer_addr().map(|a| a.to_string()).unwrap_or_default();
        let deadline = Instant::now() + direct::ATTACH_WITHIN;
        let Ok(Some((ws, route))) = tokio::time::timeout_at(deadline, direct::accept_ws(tcp)).await else {
            // while a call pane is open, any connection that fails here may be its device's (VOICE-22)
            if self.calls.is_empty() {
                debug!("direct paths: {peer} closed before its WebSocket");
            } else {
                info!("direct paths: {peer} closed before its WebSocket (a path other than /term, /video or /call, an Origin header, or no upgrade)");
            }
            return;
        };
        match route {
            direct::Route::Pane(direct::Proto::Term) => self.run_path(direct::ws_wire(ws), peer, deadline, conn).await,
            direct::Route::Pane(direct::Proto::Video) => {
                self.videos.run_path(direct::ws_wire(ws), peer, deadline, conn).await
            }
            direct::Route::Pane(direct::Proto::Call) => {
                self.calls.run_path(direct::ws_wire(ws), peer, deadline, conn).await
            }
            direct::Route::Local => match self.local.get() {
                Some(local) => local.clone().serve(direct::ws_wire(ws), peer, conn).await,
                None => debug!("direct paths: {peer} asked for /local, which this node doesn't serve"),
            },
        }
    }

    /// A path, whatever carries it: attached as direct.rs says by `deadline`, then the terminal's frames
    /// both ways until it drops, the terminal closes or the node gives up on it.
    async fn run_path(self: Arc<Self>, mut wire: direct::Wire, peer: String, deadline: Instant, _conn: direct::Conn) {
        // not while it waits for the stream: it attaches again under the next epoch's key
        let find = |id: &str| {
            let term = self.open.lock().unwrap().get(id).cloned().filter(|t| !t.is_away())?;
            let key = term.crypt.read().unwrap().attach;
            Some((term, key))
        };
        let Ok(Some((term, attached))) =
            tokio::time::timeout_at(deadline, direct::attach(&mut wire, direct::Proto::Term, find)).await
        else {
            debug!("direct paths: {peer} closed without attaching");
            return;
        };
        // its proof first, then what the last path carried without an ack, then what's new
        let tx = wire.tx.clone();
        let _ = tx.send(attached.into());
        let Some((n, kill)) = self.attach_path(&term, tx.clone()) else {
            debug!("terminal {}: {peer} turned away", term.id);
            return;
        };
        info!("terminal {}: path {n} attached from {peer}", term.id);
        if let Some(attached) = wire.on_attach.take() {
            attached();
        }
        let mut closed = term.closed.subscribe();
        let heard = Mutex::new(Instant::now());
        let pings = wire.pings;
        let reader = async {
            while let Some(h) = wire.rx.recv().await {
                *heard.lock().unwrap() = Instant::now();
                let t = match h {
                    direct::Heard::Text(t) => t,
                    direct::Heard::Alive => continue,
                    // a terminal's app sends text only
                    direct::Heard::Binary(_) => break,
                };
                match serde_json::from_str::<Value>(&t) {
                    // a path is one terminal's, and one with a frame that doesn't open goes
                    Ok(f) if f["id"] == term.id.as_str() => {
                        if !self.from_app(&term, &f, true) {
                            break;
                        }
                    }
                    _ => break,
                }
            }
        };
        let acks = async {
            let mut said = 0;
            let mut every = tokio::time::interval(ACK_EVERY);
            loop {
                every.tick().await;
                let taken = term.inbox.lock().unwrap().next;
                if taken > said {
                    said = taken;
                    let _ = tx.send(json!({"t": "term_ack", "id": term.id, "seq": taken - 1}).to_string().into());
                }
                self.check_stall(&term, n);
                if pings && heard.lock().unwrap().elapsed() >= SILENT {
                    warn!("terminal {}: path {n} silent for {} s: dropped", term.id, SILENT.as_secs());
                    return;
                }
            }
        };
        tokio::select! {
            _ = reader => {}
            _ = acks => {}
            _ = kill.notified() => {}
            _ = shut(&mut closed) => {}
        }
        self.drop_path(&term, &mut term.outbox.lock().unwrap(), n);
        debug!("terminal {}: path {n} from {peer} closed", term.id);
    }

    /// Closes one: its task stops (a shell is hung up), and the app is told when `tell`, with the bytes
    /// that went direct.
    pub fn close(&self, id: &str, reason: &str, tell: bool) {
        let Some(term) = self.open.lock().unwrap().remove(id) else { return };
        if tell {
            // the end of the output (the last lines, an exit message) arrives before `closed`, whatever
            // became of the path it went on
            let mut out = term.outbox.lock().unwrap();
            self.drain_to_core(&term, &mut out);
        }
        *term.reason.lock().unwrap() = Some(reason.to_string());
        term.closed.send_replace(true);
        let _ = std::fs::remove_file(self.status_file(id));
        // its programs' records go with it
        if let Some(sink) = self.needs.get() {
            term.raised.lock().unwrap().clear_all(sink.as_ref());
        }
        let (up, down) = (term.direct_up.load(Ordering::Relaxed), term.direct_down.load(Ordering::Relaxed));
        if tell {
            self.ctl(id, "closed", json!({"reason": reason, "bytes_up": up, "bytes_down": down}));
        }
        info!(
            "terminal {id} closed ({reason}): {} on {}, open {:.0} s, {} bytes in, {} out, {up} up and {down} down direct",
            term.kind.as_str(),
            term.target,
            term.opened.elapsed().as_secs_f64(),
            term.bytes_in.load(Ordering::Relaxed),
            term.bytes_out.load(Ordering::Relaxed)
        );
        self.stop_listening_if_idle();
    }

    /// One `term` or `term_ctl` frame from core.
    fn on_frame(self: &Arc<Self>, f: &Value) {
        let id = f["id"].as_str().unwrap_or_default();
        let Some(term) = self.open.lock().unwrap().get(id).cloned() else {
            debug!("a {} frame for terminal {id:?}, which isn't open here", f["t"]);
            // an app back for one this node no longer has: core and the app hear it's gone
            if f["t"] == "term_ctl" && f["op"] == "reattach" && valid_terminal_id(id) {
                self.ctl(id, "closed", json!({"reason": "not open on its machine"}));
            }
            return;
        };
        // while it waits for the stream, nothing from the app is taken: it's in its next epoch already
        if term.is_away() {
            debug!("terminal {id}: a {} frame while it's away, dropped", f["t"]);
            return;
        }
        self.from_app(&term, f, false);
    }

    /// A frame from the app, through core or on a direct path (`direct`): the same frames either way, and
    /// `term_ack` on a direct path only. False when a direct path's frame wasn't one: that path goes, not the
    /// terminal (anyone on the network path can forge the cleartext around the frames).
    fn from_app(self: &Arc<Self>, term: &Arc<Term>, f: &Value, direct: bool) -> bool {
        let id = term.id.as_str();
        match f["t"].as_str().unwrap_or_default() {
            "term" => {
                let (Some(seq), Some(data)) = (f["seq"].as_u64(), f["data"].as_str()) else {
                    warn!("terminal {id}: a frame without seq or data");
                    if !direct {
                        self.close(id, "a frame that isn't one", true);
                    }
                    return false;
                };
                return self.take(term, seq, data, direct);
            }
            "term_ctl" if f["op"] == "reattach" => {
                if !direct {
                    let (me, term) = (self.clone(), term.clone());
                    tokio::spawn(async move { me.reattach(term).await });
                }
            }
            "term_ctl" => {
                if f["op"] == "keys" && !term.plain_keys {
                    // keys come sealed from the device here, never in the clear
                    warn!("terminal {id}: a plaintext keys, ignored");
                } else {
                    self.control(term, f);
                }
            }
            "term_ack" if direct => match f["seq"].as_u64() {
                Some(seq) => self.acked(term, seq),
                None => debug!("terminal {id}: an ack without a seq"),
            },
            other => debug!("terminal {id}: a {other:?} frame ignored"),
        }
        true
    }

    /// One of the app's frames, taken in seq order whichever path it came by: the one due at once (and
    /// any held that follow it), a later one held until the gap fills or [`HOLD`] passes, one at or below
    /// the last (or held already) dropped. One that doesn't open with the key is someone else's: through
    /// core, the terminal closes; on a direct path, that path goes (false).
    fn take(self: &Arc<Self>, term: &Arc<Term>, seq: u64, data: &str, direct: bool) -> bool {
        let mut inbox = term.inbox.lock().unwrap();
        if seq < inbox.next || inbox.held.contains_key(&seq) {
            debug!("terminal {}: frame {seq} came again or late, dropped", term.id);
            return true;
        }
        let opened = term.crypt.read().unwrap().sealer.open(TO_NODE, seq, data);
        let Some(bytes) = opened else {
            drop(inbox);
            let late = term.before.lock().unwrap().as_ref().is_some_and(|(before, at)| {
                at.elapsed() < REATTACH_LATE && before.sealer.open(TO_NODE, seq, data).is_some()
            });
            if late {
                debug!("terminal {}: frame {seq} was sealed before its app came back, dropped", term.id);
                return true;
            }
            warn!("terminal {}: frame {seq} doesn't open with its key", term.id);
            if !direct {
                self.close(&term.id, "a frame that doesn't open with its key", true);
            }
            return false;
        };
        if direct {
            term.direct_up.fetch_add(bytes.len() as u64 + 16, Ordering::Relaxed);
        }
        inbox.held.insert(seq, (Instant::now(), bytes));
        self.deliver_ready(term, &mut inbox);
        if inbox.held.len() > MAX_HELD {
            self.skip_gap(term, &mut inbox);
            self.deliver_ready(term, &mut inbox);
        }
        if !inbox.held.is_empty() && !inbox.sweep {
            inbox.sweep = true;
            self.sweep_later(term, HOLD);
        }
        true
    }

    /// The held frames from the one due on, in order, while there's no gap.
    fn deliver_ready(&self, term: &Term, inbox: &mut Inbox) {
        while let Some((_, bytes)) = inbox.held.remove(&inbox.next) {
            inbox.next += 1;
            self.deliver(term, bytes);
        }
    }

    /// Carries on past the gap: the first frame held is the one due (held frames are all above it).
    fn skip_gap(&self, term: &Term, inbox: &mut Inbox) {
        if let Some(&first) = inbox.held.keys().next().filter(|f| **f > inbox.next) {
            warn!("terminal {}: frames {} to {} never came; on from {first}", term.id, inbox.next, first - 1);
            inbox.next = first;
        }
    }

    /// After `after`, carries on past a gap that's been open for [`HOLD`], and looks again while frames
    /// are held.
    fn sweep_later(self: &Arc<Self>, term: &Arc<Term>, after: Duration) {
        let (me, term) = (self.clone(), term.clone());
        tokio::spawn(async move {
            tokio::time::sleep(after).await;
            let mut inbox = term.inbox.lock().unwrap();
            inbox.sweep = false;
            if term.is_closed() {
                return;
            }
            let oldest = |i: &Inbox| i.held.values().map(|(at, _)| *at).min();
            if oldest(&inbox).is_some_and(|at| at.elapsed() >= HOLD) {
                me.skip_gap(&term, &mut inbox);
                me.deliver_ready(&term, &mut inbox);
            }
            if let Some(at) = oldest(&inbox) {
                inbox.sweep = true;
                me.sweep_later(&term, HOLD.saturating_sub(at.elapsed()).max(Duration::from_millis(10)));
            }
        });
    }

    /// One of the app's frames, in its turn: keys typed, or a control.
    fn deliver(&self, term: &Term, bytes: Vec<u8>) {
        let id = term.id.as_str();
        // only the app's own frames keep it open: nothing core makes up, and no output
        term.touch();
        term.bytes_in.fetch_add(bytes.len() as u64, Ordering::Relaxed);
        if !bytes.is_empty() {
            *term.io.lock().unwrap() = Instant::now();
        }
        if bytes.is_empty() {
            return; // still there
        }
        // a signed terminal's frames say what they are: keys, or a control sealed like them
        let keys = match (&term.signer, bytes[0]) {
            (None, _) => bytes,
            (Some(_), 0x00) => bytes[1..].to_vec(),
            (Some(_), 0x01) => return self.sealed_control(term, &bytes[1..]),
            (Some(_), tag) => {
                warn!("terminal {id}: a frame tagged {tag:#04x}");
                return self.close(id, "a frame that isn't one", true);
            }
        };
        if keys.is_empty() {
            return;
        }
        if !term.keys.load(Ordering::Relaxed) {
            debug!("terminal {id}: keys are off; {} bytes not typed", keys.len());
            return;
        }
        let _ = term.input.send(Input::Keys(keys));
    }

    /// A control sealed in a signed terminal's frame: `{"op": "keys" | "resize" | "close", …}`.
    fn sealed_control(&self, term: &Term, json_bytes: &[u8]) {
        match serde_json::from_slice::<Value>(json_bytes) {
            // only ever sealed by the person's device: core can't let an agent in
            Ok(v) if v["op"] == "driver" => self.driver_control(term, &v),
            Ok(v) if v.is_object() => self.control(term, &v),
            _ => {
                warn!("terminal {}: a sealed control that isn't one", term.id);
                self.close(&term.id, "a frame that isn't one", true);
            }
        }
    }

    /// `{op: "driver", handle, until, mode}`, sealed: the person lets an agent read or type in this shell
    /// (until a time, an hour unless they say, `type` unless they say), or takes it back (`handle` null).
    fn driver_control(&self, term: &Term, f: &Value) {
        let id = term.id.as_str();
        if term.kind != Kind::Shell {
            return warn!("terminal {id}: only a shell takes an agent");
        }
        let driver = match &f["handle"] {
            Value::Null => None,
            Value::String(h) if sessions::valid_handle(h) => {
                let mode = match &f["mode"] {
                    Value::Null => Some(Mode::Type),
                    m => m.as_str().and_then(Mode::parse),
                };
                let Some(mode) = mode else { return warn!("terminal {id}: a driver control with no mode it knows") };
                let until = driver_until(f["until"].as_u64(), unix_now());
                Some(Driver { handle: h.clone(), until, mode })
            }
            _ => return warn!("terminal {id}: a driver control that names no agent"),
        };
        self.set_driver(term, driver, "the person");
    }

    /// Who may read or type in a shell now, and the app told so.
    fn set_driver(&self, term: &Term, driver: Option<Driver>, by: &str) {
        let id = term.id.as_str();
        let told = match &driver {
            Some(d) => {
                info!("terminal {id}: @{} may {} until {} ({by})", d.handle, d.mode.as_str(), d.until);
                json!({"handle": d.handle, "until": d.until, "mode": d.mode.as_str()})
            }
            None => {
                info!("terminal {id}: no agent in it ({by})");
                json!({"handle": null, "until": null, "mode": null})
            }
        };
        *term.driver.lock().unwrap() = driver;
        *term.driver_told.lock().unwrap() = Some(Instant::now());
        self.ctl(id, "driver", told);
    }

    /// One control, from core in the clear or sealed by the app.
    fn control(&self, term: &Term, f: &Value) {
        let id = term.id.as_str();
        match f["op"].as_str().unwrap_or_default() {
            "resize" => {
                let dim = |k: &str, max: u64| f[k].as_u64().filter(|n| (1..=max).contains(n)).map(|n| n as u16);
                match (dim("cols", 1000), dim("rows", 500)) {
                    (Some(c), Some(r)) => {
                        let _ = term.input.send(Input::Resize(c, r));
                    }
                    _ => warn!("terminal {id}: a resize without a size"),
                }
            }
            "keys" => {
                let on = f["on"].as_bool().unwrap_or(false);
                term.keys.store(on, Ordering::Relaxed);
                info!("terminal {id}: keys {}", if on { "on" } else { "off" });
                // the keeper hands them on to a node started next
                let _ = term.input.send(Input::KeysOn(on));
            }
            "close" => {
                let reason = f["reason"].as_str().filter(|r| !r.is_empty()).unwrap_or("closed");
                let reason: String = reason.chars().take(200).collect();
                self.close(id, &reason, true);
            }
            other => debug!("terminal {id}: control {other:?} ignored"),
        }
    }

    /// `terminal.drive {terminal, handle, op, text, keys, lines, pattern, timeout}`: an agent reads a shell's
    /// screen, waits for a pattern on it, or types into it, only when the person has let that agent in
    /// (`send` only when they let it type) and its time hasn't run out. Using it moves the end on to an hour
    /// ahead, told to the app at most once a minute.
    async fn drive(&self, cmd: &Command) -> Result<TerminalDriveResult, String> {
        if let Some(m) = cmd.machine.as_deref().filter(|m| *m != self.opts.machine) {
            return Err(format!("this terminal is on machine {m}; this node is on {}", self.opts.machine));
        }
        let p: TerminalDriveParams =
            jobparams::params(&cmd.params).map_err(|e| format!("terminal.drive's params: {e}"))?;
        let id = p.terminal.as_option().map(|t| t.id.as_str());
        let id = id.filter(|i| valid_terminal_id(i)).ok_or("terminal: an id like term_…")?;
        let term = self.open.lock().unwrap().get(id).cloned().ok_or_else(|| format!("{id} isn't open here"))?;
        if term.kind != Kind::Shell {
            return Err("only a shell can be driven".into());
        }
        if term.is_away() {
            return Err(format!("{id} is waiting for its node to be back on the stream"));
        }
        let handle = p.driver.name.as_str();
        let op = match p.op.as_known() {
            Some(terminal_drive_params::Op::OP_SEND) => "send",
            Some(terminal_drive_params::Op::OP_READ) => "read",
            Some(terminal_drive_params::Op::OP_WAIT) => "wait",
            _ => "",
        };
        let now = unix_now();
        {
            let mut driver = term.driver.lock().unwrap();
            let Some(d) = driver.as_mut().filter(|d| d.handle == handle && d.until > now) else {
                return Err(format!(
                    "@{handle} isn't let into {id} (the person hasn't, took it back, or the time ran out)"
                ));
            };
            if op == "send" && d.mode != Mode::Type {
                return Err(format!("@{handle} may read {id}, not type in it"));
            }
            let renewed = d.until.max(now + DRIVE_FOR.as_secs());
            let told = term.driver_told.lock().unwrap().is_some_and(|t| t.elapsed() < DRIVE_TOLD_EVERY);
            if renewed > d.until {
                d.until = renewed;
                if !told {
                    let d = d.clone();
                    drop(driver);
                    self.set_driver(&term, Some(d), "used");
                }
            }
        }
        let lines = p.lines.map_or(40, |n| u64::from(n).clamp(1, SCROLLBACK as u64) as usize);
        match op {
            "send" => {
                let mut bytes = p.text.as_deref().unwrap_or_default().as_bytes().to_vec();
                for k in &p.keys {
                    bytes.extend(key_bytes(k)?);
                }
                if bytes.is_empty() {
                    return Err("send: text or keys".into());
                }
                if bytes.len() > MAX_INPUT {
                    return Err(format!("send: at most {MAX_INPUT} bytes at once"));
                }
                let n = bytes.len();
                let before = term.drawn_n.load(Ordering::Relaxed);
                let cap = Instant::now() + SEND_SETTLES;
                term.input.send(Input::Keys(bytes)).map_err(|_| format!("{id} is closing"))?;
                info!("terminal {id}: @{handle} typed {n} bytes");
                // what it did, once the shell has answered and gone quiet (or the cap)
                let (mut seen, mut quiet_from) = (before, None);
                loop {
                    // made before looking, so a chunk that comes between still wakes it
                    let drawn = term.drawn.notified();
                    let now_n = term.drawn_n.load(Ordering::Relaxed);
                    if now_n != seen {
                        (seen, quiet_from) = (now_n, Some(Instant::now()));
                    }
                    let until = quiet_from.map_or(cap, |t| (t + SEND_QUIET).min(cap));
                    if Instant::now() >= until || term.is_closed() {
                        break;
                    }
                    let _ = tokio::time::timeout_at(until, drawn).await;
                }
                Ok(TerminalDriveResult { text: term.screen_now(lines), sent: Some(n as u64), ..Default::default() })
            }
            "read" => Ok(TerminalDriveResult { text: term.screen_now(lines), ..Default::default() }),
            "wait" => {
                let pattern =
                    p.pattern.as_deref().filter(|x| !x.is_empty() && x.len() <= 1000).ok_or("wait: a pattern")?;
                // `^` and `$` at each line's ends: a screen is lines
                let re = regex::RegexBuilder::new(pattern)
                    .multi_line(true)
                    .size_limit(1 << 20)
                    .build()
                    .map_err(|e| format!("wait: the pattern: {e}"))?;
                let timeout = p.timeout.as_option().map(|t| t.seconds as f64 + f64::from(t.nanos) / 1e9);
                let secs = timeout.unwrap_or(30.0).clamp(0.0, WAIT_AT_MOST.as_secs_f64());
                let deadline = Instant::now() + Duration::from_secs_f64(secs);
                loop {
                    // registered before looking, so output that comes between is never missed
                    let drawn = term.drawn.notified();
                    let screen = term.screen_now(lines);
                    if re.is_match(&screen) {
                        return Ok(TerminalDriveResult { text: screen, matched: Some(true), ..Default::default() });
                    }
                    if term.is_closed() || tokio::time::timeout_at(deadline, drawn).await.is_err() {
                        let text = term.screen_now(lines);
                        return Ok(TerminalDriveResult { text, matched: Some(false), ..Default::default() });
                    }
                }
            }
            other => Err(format!("op {other:?}: send, read or wait")),
        }
    }

    /// One `terminal.open`. Its job lasts as long as the terminal: core takes the job ending as the
    /// terminal closing (and finishes it itself when it closes one), so it's done once it's closed,
    /// or failed with why it couldn't open. Cancelling the job closes the terminal.
    pub async fn perform(self: &Arc<Self>, cmd: &Command) -> Outcome {
        if cmd.kind == "terminal.drive" {
            return match self.drive(cmd).await {
                Ok(result) => {
                    Outcome { status: "done", message: "done".into(), result: Some(jobparams::value(&result)) }
                }
                Err(why) => {
                    warn!("terminal.drive refused or failed: {why}");
                    Outcome { status: "failed", message: why, result: None }
                }
            };
        }
        let p = jobparams::params::<TerminalOpenParams>(&cmd.params);
        let opened = match &p {
            Ok(p) => self.open_one(cmd, p).await,
            Err(e) => Err(format!("terminal.open's params: {e}")),
        };
        let (term, mut result) = match opened {
            Ok(open) => open,
            Err(why) => {
                warn!("terminal.open refused or failed: {why}");
                // the terminal it names, as the params have it, even those that don't read whole
                let named = match p {
                    Ok(p) => p.terminal.into_option(),
                    Err(_) => jobparams::params::<TerminalRef>(&cmd.params["terminal"]).ok(),
                };
                if let Some(id) = named.map(|t| t.id).filter(|i| valid_terminal_id(i)) {
                    if !self.open.lock().unwrap().contains_key(&id) {
                        self.ctl(&id, "closed", json!({"reason": why}));
                    }
                }
                return Outcome { status: "failed", message: why, result: None };
            }
        };
        struct CloseOnDrop<'a>(&'a Terminals, &'a str);
        impl Drop for CloseOnDrop<'_> {
            fn drop(&mut self) {
                // a node stopping (an update) leaves its terminals to the next one; a cancel closes it
                if !self.0.stopping.load(Ordering::Relaxed) {
                    self.0.close(self.1, "cancelled", true); // nothing when it's closed already
                }
            }
        }
        let guard = CloseOnDrop(self, &term.id);
        shut(&mut term.closed.subscribe()).await;
        drop(guard);
        let reason = term.reason.lock().unwrap().clone().unwrap_or_else(|| "closed".into());
        let seconds = term.opened.elapsed().as_secs();
        result.seconds =
            buffa_types::google::protobuf::Duration { seconds: seconds as i64, ..Default::default() }.into();
        result.bytes_in = Some(term.bytes_in.load(Ordering::Relaxed));
        result.bytes_out = Some(term.bytes_out.load(Ordering::Relaxed));
        Outcome {
            status: "done",
            message: format!("{} on {} closed after {seconds} s: {reason}", term.kind.as_str(), term.target),
            result: Some(jobparams::value(&result)),
        }
    }

    async fn open_one(
        self: &Arc<Self>,
        cmd: &Command,
        p: &TerminalOpenParams,
    ) -> Result<(Arc<Term>, TerminalOpenResult), String> {
        if let Some(m) = cmd.machine.as_deref().filter(|m| *m != self.opts.machine) {
            return Err(format!("this terminal is for machine {m}; this node is on {}", self.opts.machine));
        }
        let mut open = open_of(p)?;
        let kind = open.kind.as_str();
        let allow = Allow::load(&self.opts.allow_file)?;
        // what's matched against what was signed: the typed params, as today's JSON
        let asked = jobparams::value(p);
        // signed by a device pinned here (MB-269), or one that joined (terminals-signing.md, "One check per
        // device"), and for exactly this open
        if let Some(signed) = p.signed.as_option().map(jobparams::value) {
            let devices = self.opts.joined.devices(&signed, &allow).await;
            let here = Here { machine: &self.opts.machine, workspace: allow.workspace.as_deref(), devices: &devices };
            let v = signed::verify(&signed, "terminal.open", &here, &self.opts.nonces)?;
            let raw = B64.decode(open.sealed_key.trim()).map_err(|_| "the terminal's key isn't base64".to_string())?;
            let field = |k: &str| asked.get(k).cloned().unwrap_or(Value::Null);
            v.matches(&[
                ("kind", json!(kind)),
                ("handle", field("handle")),
                ("folder", field("folder")),
                ("open_id", field("open_id")),
                ("sealed_key_sha256", json!(signed::sha256_hex(&raw))),
            ])?;
            // an agent let in by the open, exactly as signed: core can neither add one nor widen one (a longer
            // time, typing where the person said read) by leaving a signed field out
            if open.driver.is_some() {
                for k in ["driver", "driver_until", "driver_mode"] {
                    match asked.get(k).filter(|x| !x.is_null()) {
                        Some(x) => v.matches(&[(k, x.clone())])?,
                        None if v.payload.get(k).is_some_and(|x| !x.is_null()) => {
                            return Err(format!("what {} signed doesn't match the request ({k})", v.device.fingerprint))
                        }
                        None => {}
                    }
                }
            }
            // and the line a shell runs, exactly as signed: core can neither add one, change one nor leave one out
            // (EXT-16)
            if asked.get("command").filter(|x| !x.is_null()) != v.payload.get("command").filter(|x| !x.is_null()) {
                return Err(format!("what {} signed doesn't match the request (command)", v.device.fingerprint));
            }
            open.signer = Some(v.device.fingerprint.clone());
        } else if allow.requires(kind) {
            return Err(format!(
                "this machine opens a {kind} only when one of your devices signs it"
            ));
        } else if open.command.is_some() {
            return Err("this machine runs a shell's command only when one of your devices signs it".into());
        }
        if open.signer.is_none() && open.driver.take().is_some() {
            warn!("terminal {}: an agent named in an open no device signed; not let in", open.terminal);
        }
        open.plain_keys = open.signer.is_none() && !allow.requires("keys");
        open.keys = open.keys && (open.signer.is_some() || !allow.requires("keys"));
        let _opening = {
            let map = self.open.lock().unwrap();
            let mut opening = self.opening.lock().unwrap();
            if map.contains_key(&open.terminal) || opening.contains(&open.terminal) {
                return Err(format!("terminal {} is already open", open.terminal));
            }
            if map.len() + opening.len() >= MAX_OPEN {
                return Err(format!("this node has {MAX_OPEN} terminals open already: close one first"));
            }
            opening.insert(open.terminal.clone());
            Opening(self, open.terminal.clone())
        };
        let machine_key = self.vault.key()?;
        let key =
            pointman_vault::unseal_terminal_key(&open.sealed_key, &machine_key, &self.opts.machine, open.kind.as_str())
                .map_err(|e| format!("the terminal's key: {e}"))?;
        if !self.used.lock().unwrap().first_use(&key)? {
            return Err("this terminal's key has been used before: each terminal needs a fresh one".into());
        }
        match open.kind {
            Kind::Session => self.open_session(open, &key).await,
            Kind::Shell => self.open_shell(open, &key).await,
        }
    }

    /// Tells the app it's open (`opened`, with its size), and where it can reach the node directly now. It
    /// never waits for iroh, which can take a few seconds to find a relay on a node that's just started (or
    /// only now takes terminals; panels, 7347 [7522]): once iroh is up, the app hears the lot again as
    /// `term_ctl direct` with `direct`, if the terminal's still open.
    async fn opened(self: &Arc<Self>, term: &Arc<Term>, cols: u16, rows: u16) {
        let iroh = self.iroh.get();
        let mut v = json!({"cols": cols, "rows": rows});
        if let Some(d) = self.reach(iroh.and_then(Option::as_ref)).await {
            v["direct"] = d;
        }
        self.ctl(&term.id, "opened", v);
        if iroh.is_some() || self.opts.iroh == irohpaths::Mode::Off {
            return;
        }
        let (me, term) = (self.clone(), term.clone());
        tokio::spawn(async move {
            let Some(i) = me.iroh().await else { return };
            if term.is_closed() {
                return;
            }
            if let Some(d) = me.reach(Some(i)).await {
                me.ctl(&term.id, "direct", json!({"direct": d}));
            }
        });
    }

    /// Where the app can reach the node directly: the listener's port and the machine's addresses while it
    /// listens, and iroh's ID and relay when it's given iroh. Each on its own: the listener off (or its port
    /// taken) leaves iroh, and the other way round.
    async fn reach(self: &Arc<Self>, iroh: Option<&irohpaths::Iroh>) -> Option<Value> {
        let mut d = Map::new();
        if let Some(port) = self.listening().await {
            d.insert("port".into(), json!(port));
            d.insert("addrs".into(), json!(direct::addresses()));
        }
        if let Some(i) = iroh {
            d.insert("iroh".into(), json!(i.id()));
            if let Some(relay) = i.relay() {
                d.insert("relay".into(), json!(relay));
            }
        }
        (!d.is_empty()).then_some(Value::Object(d))
    }

    /// iroh's relay changed (one found after iroh came up, or another): each open terminal's app hears where
    /// it can reach the node now, as after `opened` (ttyapp, 7347 [7581]).
    async fn reach_moved(self: &Arc<Self>) {
        let Some(Some(i)) = self.iroh.get() else { return };
        let Some(d) = self.reach(Some(i)).await else { return };
        for term in self.terms().into_iter().filter(|t| !t.is_away() && !t.is_closed()) {
            self.ctl(&term.id, "direct", json!({"direct": d}));
        }
        // and each video and call pane's, through its pane (panes.rs says `pane_ctl direct`)
        for video in self.videos.all() {
            video.reach(d.clone());
        }
        for call in self.calls.all() {
            call.reach(d.clone());
        }
    }

    /// The node is stopping: its iroh endpoint closes, so apps see their paths over it go at once.
    pub async fn close_iroh(&self) {
        if let Some(Some(i)) = self.iroh.get() {
            i.close().await;
        }
    }

    /// The iroh endpoint, started with the node when it takes terminals (else with the first one) and up from
    /// then on: each stream it's given is a path as the listener's are.
    async fn iroh(self: &Arc<Self>) -> Option<&irohpaths::Iroh> {
        self.iroh
            .get_or_init(|| async {
                let me = Arc::downgrade(self);
                let on: Arc<dyn Fn(direct::Wire, String, direct::Conn, direct::Proto) + Send + Sync> =
                    Arc::new(move |wire, peer, conn, proto| {
                        if let Some(me) = me.upgrade() {
                            let deadline = Instant::now() + direct::ATTACH_WITHIN;
                            match proto {
                                direct::Proto::Term => {
                                    tokio::spawn(me.run_path(wire, peer, deadline, conn));
                                }
                                direct::Proto::Video => {
                                    tokio::spawn(async move { me.videos.run_path(wire, peer, deadline, conn).await });
                                }
                                direct::Proto::Call => {
                                    tokio::spawn(async move { me.calls.run_path(wire, peer, deadline, conn).await });
                                }
                            }
                        }
                    });
                let me = Arc::downgrade(self);
                let moved: Arc<dyn Fn() + Send + Sync> = Arc::new(move || {
                    if let Some(me) = me.upgrade() {
                        tokio::spawn(async move { me.reach_moved().await });
                    }
                });
                let also = self.also.lock().unwrap().clone();
                irohpaths::try_start(
                    &self.opts.iroh,
                    &self.opts.iroh_key,
                    self.iroh_live.clone(),
                    on,
                    moved,
                    also,
                    &self.opts.relay,
                )
                .await
            })
            .await
            .as_ref()
    }

    // --------------------------------------------------------------------------- remote control's part

    /// A grant to control one of an extension's panes (docs/dev/panes.md, "Remote control"; EXT-58): signed by one
    /// of the person's devices (op `pane.control`) for exactly this extension and pane, checked as
    /// terminals-signing.md §4 says for a terminal's open, and ending after now but at most an hour after it was
    /// signed. Whose device it is, and its name.
    pub(crate) async fn control_grant(
        &self,
        signed: &Value,
        extension: &str,
        pane: &str,
    ) -> Result<ControlGrant, String> {
        let allow = Allow::load(&self.opts.allow_file)?;
        let devices = self.opts.joined.devices(signed, &allow).await;
        let here = Here { machine: &self.opts.machine, workspace: allow.workspace.as_deref(), devices: &devices };
        let v = signed::verify(signed, "pane.control", &here, &self.opts.nonces)?;
        v.matches(&[("extension", json!(extension)), ("pane", json!(pane))])?;
        let now =
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
        let ts = v.payload.get("ts").and_then(Value::as_i64).unwrap_or_default();
        let until = v.payload.get("until").and_then(Value::as_i64).filter(|u| *u > now && *u <= ts + CONTROL_SECONDS);
        let until = until.ok_or_else(|| {
            format!("what {} signed doesn't end after now and within the hour (until)", v.device.fingerprint)
        })?;
        info!("pane {pane}: control signed by {}", v.device.fingerprint);
        Ok(ControlGrant { until, by: v.device.handle.clone(), device: v.device.name.clone() })
    }

    // --------------------------------------------------------------------------- video and call panes' part

    /// A video pane's key (docs/dev/video.md), or a call pane's (docs/dev/call.md: `kind` says which), from its
    /// `pane.open`'s params: only from an open one of the person's devices signed (op `pane.open`, with its
    /// `extension`, `open`, `target`, `open_id` and the sealed key's SHA-256, as terminals-signing.md §4 says for a
    /// terminal's), sealed to this machine as a terminal's key of that kind, and never used before here, by a
    /// terminal or a pane. Without the signature a core could seal a key of its own and watch, or listen.
    pub(crate) async fn pane_key(
        &self,
        p: &crate::types::pointman::v1::PaneOpenParams,
        kind: &str,
    ) -> Result<zeroize::Zeroizing<[u8; 32]>, String> {
        let sealed = p.sealed_key.as_deref().filter(|k| !k.trim().is_empty());
        let sealed = sealed.ok_or_else(|| format!("a {kind} pane opens only with a key of its own (sealed_key)"))?;
        // the signature as the device wrote it ({device, payload, signature})
        let Some(signed) = p.signed.as_option().map(crate::jobparams::value) else {
            return Err(format!("a {kind} pane opens only when one of your devices signs it"));
        };
        let allow = Allow::load(&self.opts.allow_file)?;
        let devices = self.opts.joined.devices(&signed, &allow).await;
        let here = Here { machine: &self.opts.machine, workspace: allow.workspace.as_deref(), devices: &devices };
        let v = signed::verify(&signed, "pane.open", &here, &self.opts.nonces)?;
        let raw = B64.decode(sealed.trim()).map_err(|_| "the pane's key isn't base64".to_string())?;
        // what was signed is the open's params, as today's JSON has them
        let params = crate::jobparams::value(p);
        let field = |k: &str| params.get(k).cloned().unwrap_or(Value::Null);
        // the target as the app sent it: `{}` when there's none
        let target = Some(field("target")).filter(|t| !t.is_null()).unwrap_or_else(|| json!({}));
        let sha = json!(signed::sha256_hex(&raw));
        match p.call.as_option() {
            // a call's pane (VOICE-16; shipwright, 21420 [21519]): `call` in place of `extension` and `open`, which
            // it hasn't at all, so an extension's signed open never opens a call's
            Some(call) => {
                if v.payload.get("extension").is_some() || v.payload.get("open").is_some() {
                    return Err(format!("what {} signed is an extension's pane, not a call's", v.device.fingerprint));
                }
                v.matches(&[
                    ("call", json!(call.id)),
                    ("target", target),
                    ("open_id", field("open_id")),
                    ("sealed_key_sha256", sha),
                ])?;
            }
            None => v.matches(&[
                ("extension", field("extension")),
                ("open", field("open")),
                ("target", target),
                ("open_id", field("open_id")),
                ("sealed_key_sha256", sha),
            ])?,
        }
        let machine_key = self.vault.key()?;
        let key = pointman_vault::unseal_terminal_key(sealed, &machine_key, &self.opts.machine, kind)
            .map_err(|e| format!("the pane's key: {e}"))?;
        if !self.used.lock().unwrap().first_use(&key)? {
            return Err(format!("this pane's key has been used before: each {kind} pane needs a fresh one"));
        }
        info!("{kind} pane {}: signed by {}", p.pane.id, v.device.fingerprint);
        Ok(key)
    }

    /// The video panes open here, for their paths to find.
    pub(crate) fn videos(&self) -> &Arc<crate::video::Videos> {
        &self.videos
    }

    /// The call panes open here, for their paths to find.
    pub(crate) fn calls(&self) -> &Arc<crate::call::Calls> {
        &self.calls
    }

    /// A video or call pane is open: where the app can reach the node now, for its `opened` (the listener started
    /// if it isn't up). As for a terminal, `opened` never waits for iroh: once it's up, the pane hears where the
    /// node is again ([`crate::video::Event::Reach`]), if it's still open.
    pub(crate) async fn pane_opened(self: &Arc<Self>, pane: Arc<dyn crate::video::Reachable>) -> Option<Value> {
        let iroh = self.iroh.get();
        let d = self.reach(iroh.and_then(Option::as_ref)).await;
        if iroh.is_none() && self.opts.iroh != irohpaths::Mode::Off {
            let me = self.clone();
            tokio::spawn(async move {
                let Some(i) = me.iroh().await else { return };
                if pane.is_closed() {
                    return;
                }
                if let Some(d) = me.reach(Some(i)).await {
                    pane.reach(d);
                }
            });
        }
        d
    }

    /// A video or call pane closed: its paths can't find it any more, and with the last of everything the
    /// listener goes.
    pub(crate) fn pane_closed(&self, id: &str) {
        self.videos.remove(id);
        self.calls.remove(id);
        self.stop_listening_if_idle();
    }

    /// A terminal open here from now: new (`away` none), or one a node before this one left.
    fn register(
        &self,
        h: &termkeep::Held,
        kind: Kind,
        key: &[u8; 32],
        away: Option<Instant>,
        size: (u16, u16),
    ) -> (Arc<Term>, mpsc::UnboundedReceiver<Input>) {
        let (tx, rx) = mpsc::unbounded_channel();
        let since = Duration::from_secs(unix_now().saturating_sub(h.opened));
        let term = Arc::new(Term {
            id: h.id.clone(),
            kind,
            target: h.target.clone(),
            key: zeroize::Zeroizing::new(*key),
            crypt: RwLock::new(Crypt::new(key, h.epoch)),
            before: Mutex::new(None),
            away: Mutex::new(away),
            keys: AtomicBool::new(h.keys),
            driver: Mutex::new(None),
            driver_told: Mutex::new(None),
            screen: (kind == Kind::Shell).then(|| Mutex::new(vt100::Parser::new(size.1, size.0, SCROLLBACK))),
            // a shell's program status as a node before this one left it (none for a new one)
            status: (kind == Kind::Shell).then(|| {
                Mutex::new(self.kept_status(&h.id).map(crate::osc7501::Tracker::from_kept).unwrap_or_default())
            }),
            raised: Mutex::default(),
            drawn: Notify::new(),
            drawn_n: AtomicU64::new(0),
            signer: h.signer.clone(),
            plain_keys: h.plain_keys,
            inbox: Mutex::default(),
            outbox: Mutex::default(),
            activity: Mutex::new(Instant::now()),
            io: Mutex::new(Instant::now()),
            opened: Instant::now().checked_sub(since).unwrap_or_else(Instant::now),
            bytes_in: AtomicU64::new(0),
            bytes_out: AtomicU64::new(0),
            direct_up: AtomicU64::new(0),
            direct_down: AtomicU64::new(0),
            input: tx,
            closed: tokio::sync::watch::Sender::new(false),
            reason: Mutex::new(None),
        });
        self.open.lock().unwrap().insert(h.id.clone(), term.clone());
        (term, rx)
    }

    /// What a new terminal's keeper holds: its key, epoch 0, and what a node started next needs of it.
    fn first_held(open: &Open, target: String, keys: bool, key: &[u8; 32]) -> termkeep::Held {
        termkeep::Held {
            id: open.terminal.clone(),
            kind: open.kind.as_str().into(),
            handle: open.handle.clone(),
            target,
            key: B64.encode(key),
            epoch: 0,
            signer: open.signer.clone(),
            plain_keys: open.plain_keys,
            keys,
            opened: unix_now(),
        }
    }

    /// A shell: its keeper started (it holds the PTY and the shell, and the key, termkeep.rs), then told
    /// what it holds.
    async fn open_shell(
        self: &Arc<Self>,
        open: Open,
        key: &[u8; 32],
    ) -> Result<(Arc<Term>, TerminalOpenResult), String> {
        let folder = shell_folder(open.folder.as_deref())?;
        let shell = self.opts.shell.clone().unwrap_or_else(login_shell);
        let target = folder.display().to_string();
        let held = Self::first_held(&open, target.clone(), open.keys, key);
        let spec = termkeep::Spec {
            dir: self.terms_dir(),
            id: open.terminal.clone(),
            shell: Some(shell.clone()),
            command: open.command.clone(),
            folder: folder.clone(),
            cols: open.cols,
            rows: open.rows,
            alone: termkeep::ALONE,
            node_exe: self.opts.node_exe.clone(),
        };
        let (from, to) =
            self.keeper_for(spec, &held).await.map_err(|e| format!("starting {}: {e}", shell.display()))?;
        let (term, input) = self.register(&held, Kind::Shell, key, None, (open.cols, open.rows));
        info!(
            "terminal {} opened: a shell ({}) in {target}{}, {}×{}, keys {}, {}",
            open.terminal,
            shell.display(),
            if open.command.is_some() { " running its signed command" } else { "" },
            open.cols,
            open.rows,
            if open.keys { "on" } else { "off" },
            open.signer.as_deref().map(|f| format!("signed by {f}")).unwrap_or_else(|| "unsigned".into())
        );
        self.opened(&term, open.cols, open.rows).await;
        if let Some((handle, until, mode)) = &open.driver {
            let until = driver_until(*until, unix_now());
            self.set_driver(&term, Some(Driver { handle: handle.clone(), until, mode: *mode }), "the signed open");
        }
        tokio::spawn(self.clone().run_shell(term.clone(), from, to, input));
        let opened = TerminalOpenResult {
            terminal: TerminalRef { id: open.terminal, ..Default::default() }.into(),
            kind: terminal::Kind::KIND_SHELL.into(),
            folder: Some(target),
            cols: Some(open.cols.into()),
            rows: Some(open.rows.into()),
            ..Default::default()
        };
        Ok((term, opened))
    }

    /// What a keeper says, as it comes (the keeper holds back no more than 1 MiB the node hasn't acked).
    fn keeper_said(mut from: termkeep::Reader) -> (mpsc::UnboundedReceiver<FromKeeper>, tokio::task::JoinHandle<()>) {
        let (tx, rx) = mpsc::unbounded_channel();
        let reading = tokio::spawn(async move {
            while let Some(said) = from.recv().await {
                if tx.send(said).is_err() {
                    return;
                }
            }
        });
        (rx, reading)
    }

    /// One of the node's asks of a keeper (the epoch, the keys it hands on). False once the keeper's gone.
    async fn ask(
        to: &mut termkeep::Writer,
        input: Input,
        epochs: &mut VecDeque<tokio::sync::oneshot::Sender<u32>>,
    ) -> bool {
        match input {
            Input::NextEpoch(answer) => {
                epochs.push_back(answer);
                to.next_epoch().await.is_ok()
            }
            Input::KeysOn(on) => to.keys_on(on).await.is_ok(),
            Input::Keys(_) | Input::Resize(..) | Input::Redraw => true,
        }
    }

    /// A shell's frames, to and from its keeper, until it's closed (the keeper then hangs up the shell's
    /// whole session) or the shell ends. Its output goes out while the terminal may send (not while it waits
    /// for the stream, or while the way out is behind), and is acked to the keeper once it has; what isn't,
    /// the keeper gives the node started next. When the node stops, the keeper carries on with the shell.
    async fn run_shell(
        self: Arc<Self>,
        term: Arc<Term>,
        from: termkeep::Reader,
        mut to: termkeep::Writer,
        mut input: mpsc::UnboundedReceiver<Input>,
    ) {
        let mut closed = term.closed.subscribe();
        let (mut said, reading) = Self::keeper_said(from);
        let mut held: VecDeque<(u64, Vec<u8>)> = VecDeque::new();
        let mut epochs: VecDeque<tokio::sync::oneshot::Sender<u32>> = VecDeque::new();
        let mut look = tokio::time::interval(Duration::from_millis(20));
        let why = loop {
            while !held.is_empty() && !self.behind(&term) && !*closed.borrow() {
                let (at, bytes) = held.pop_front().expect("one's there");
                self.output(&term, &bytes);
                if to.ack(at + bytes.len() as u64).await.is_err() {
                    break;
                }
            }
            tokio::select! {
                _ = shut(&mut closed) => {
                    let _ = to.hangup().await;
                    break None;
                }
                got = said.recv() => match got {
                    Some(FromKeeper::Output { at, bytes }) => {
                        term.drew(&bytes);
                        // a program asking whether the terminal takes OSC 7501 hears that it does
                        for reply in self.program_status(&term, at, &bytes) {
                            if to.keys(&reply).await.is_err() {
                                break;
                            }
                        }
                        held.push_back((at, bytes));
                    }
                    Some(FromKeeper::Epoch(n)) => {
                        if let Some(answer) = epochs.pop_front() {
                            let _ = answer.send(n);
                        }
                    }
                    Some(FromKeeper::Held(_)) => {}
                    Some(FromKeeper::Exited(why)) => {
                        if term.status.as_ref().is_some_and(|s| s.lock().unwrap().exited()) {
                            self.raise_status(&term);
                        }
                        // what it printed last goes out first, if it can
                        for (_, bytes) in held.drain(..) {
                            if !term.is_away() {
                                self.output(&term, &bytes);
                            }
                        }
                        break Some(why);
                    }
                    None => break Some("the shell's keeper ended".into()),
                },
                got = input.recv() => match got {
                    // a message to the keeper is never left half written
                    Some(Input::Keys(bytes)) => {
                        if to.keys(&bytes).await.is_err() {
                            break Some("the shell's keeper ended".into());
                        }
                    }
                    Some(Input::Resize(c, r)) => {
                        if let Some(screen) = &term.screen {
                            screen.lock().unwrap().screen_mut().set_size(r, c);
                        }
                        let _ = to.resize(c, r).await;
                        debug!("terminal {}: resized to {c}×{r}", term.id);
                    }
                    // what's held is on the screen already: acked, never sent as well
                    Some(Input::Redraw) => {
                        let end = held.back().map(|(at, bytes)| at + bytes.len() as u64);
                        held.clear();
                        if let Some(end) = end {
                            if to.ack(end).await.is_err() {
                                break Some("the shell's keeper ended".into());
                            }
                        }
                        if let Some(screen) = &term.screen {
                            let bytes = redraw(&mut screen.lock().unwrap());
                            self.output(&term, &bytes);
                        }
                    }
                    Some(other) => {
                        if !Self::ask(&mut to, other, &mut epochs).await {
                            break Some("the shell's keeper ended".into());
                        }
                    }
                    None => break None,
                },
                _ = look.tick(), if !held.is_empty() => {}
            }
        };
        reading.abort();
        if let Some(why) = why {
            self.close(&term.id, &why, true);
        }
    }

    async fn open_session(
        self: &Arc<Self>,
        open: Open,
        key: &[u8; 32],
    ) -> Result<(Arc<Term>, TerminalOpenResult), String> {
        let handle = open.handle.clone().unwrap_or_default();
        let pane = self
            .sessions
            .pane_of(&handle)
            .await
            .map_err(|e| format!("@{handle}'s session: {e}"))?
            .ok_or_else(|| format!("@{handle} has no session open on this machine"))?;
        if matches!(self.sessions.pane_state(&pane).await, State::Exited | State::Missing) {
            return Err(format!("@{handle}'s session has ended"));
        }
        let (cols, rows) = self.sessions.pane_size(&pane).await.unwrap_or((open.cols, open.rows));
        let target = format!("@{handle}");
        // the session has a keeper of its own (sessions.rs); this terminal's only holds the key and epoch, so it
        // outlives the node too
        let held = Self::first_held(&open, target.clone(), false, key);
        let spec = termkeep::Spec {
            dir: self.terms_dir(),
            id: open.terminal.clone(),
            shell: None,
            command: None,
            folder: config::home(),
            cols,
            rows,
            alone: termkeep::ALONE,
            node_exe: self.opts.node_exe.clone(),
        };
        let (from, to) = self.keeper_for(spec, &held).await?;
        let (term, input) = self.register(&held, Kind::Session, key, None, (cols, rows));
        info!("terminal {} opened: {target}'s session (pane {pane}), {cols}×{rows}, keys off", open.terminal);
        self.opened(&term, cols, rows).await;
        tokio::spawn(self.clone().run_session(term.clone(), pane.clone(), from, to, input));
        let opened = TerminalOpenResult {
            terminal: TerminalRef { id: open.terminal, ..Default::default() }.into(),
            kind: terminal::Kind::KIND_SESSION.into(),
            agent: crate::types::pointman::v1::MemberRef { name: handle, ..Default::default() }.into(),
            pane: Some(pane),
            cols: Some(cols.into()),
            rows: Some(rows.into()),
            ..Default::default()
        };
        Ok((term, opened))
    }

    async fn run_session(
        self: Arc<Self>,
        term: Arc<Term>,
        pane: String,
        from: termkeep::Reader,
        mut to: termkeep::Writer,
        mut input: mpsc::UnboundedReceiver<Input>,
    ) {
        let mut closed = term.closed.subscribe();
        let (mut said, reading) = Self::keeper_said(from);
        let mut epochs: VecDeque<tokio::sync::oneshot::Sender<u32>> = VecDeque::new();
        let mut shown: Option<Vec<String>> = None;
        let mut checked = Instant::now();
        let mut epoch = term.epoch();
        // a character split across two frames waits for its other half
        let mut carry: Vec<u8> = Vec::new();
        let why = loop {
            tokio::select! {
                _ = shut(&mut closed) => {
                    let _ = to.hangup().await;
                    break None;
                }
                got = said.recv() => match got {
                    Some(FromKeeper::Epoch(n)) => {
                        if let Some(answer) = epochs.pop_front() {
                            let _ = answer.send(n);
                        }
                    }
                    Some(_) => {}
                    None => break Some("the terminal's keeper ended".into()),
                },
                got = input.recv() => match got {
                    Some(Input::Keys(bytes)) => {
                        // only into the agent: once it's gone, the pane is a shell, and typing stops
                        if matches!(self.sessions.pane_state(&pane).await, State::Exited | State::Missing) {
                            break Some("the agent's session ended".to_string());
                        }
                        carry.extend(bytes);
                        let text = take_utf8(&mut carry);
                        if text.is_empty() {
                            continue;
                        }
                        // what a person's keyboard sends, as it is: their keys now
                        if let Err(e) = self.sessions.send_raw(&pane, &text).await {
                            warn!("terminal {}: typing into pane {pane}: {e}", term.id);
                        }
                    }
                    // the session's size is its own; the app's terminal is drawn again whole
                    Some(Input::Resize(..) | Input::Redraw) => shown = None,
                    Some(other) => {
                        if !Self::ask(&mut to, other, &mut epochs).await {
                            break Some("the terminal's keeper ended".into());
                        }
                    }
                    None => break None,
                },
                _ = tokio::time::sleep(SESSION_POLL) => {
                    if self.behind(&term) {
                        continue;
                    }
                    // resumed: the app's view is drawn again whole, under the new epoch's key
                    let now_epoch = term.epoch();
                    if now_epoch != epoch {
                        (epoch, shown) = (now_epoch, None);
                    }
                    if checked.elapsed() > Duration::from_secs(2) {
                        checked = Instant::now();
                        if matches!(self.sessions.pane_state(&pane).await, State::Exited | State::Missing) {
                            break Some("the agent's session ended".to_string());
                        }
                    }
                    match self.sessions.screen(&pane, true).await {
                        Ok(text) => {
                            let now = rows_of(&text);
                            if let Some(paint) = repaint(shown.as_deref(), &now) {
                                self.output(&term, paint.as_bytes());
                            }
                            shown = Some(now);
                        }
                        Err(e) => debug!("terminal {}: reading pane {pane}: {e}", term.id),
                    }
                }
            }
        };
        reading.abort();
        if let Some(why) = why {
            self.close(&term.id, &why, true);
        }
    }
}

/// The whole characters at the front of `buf`, taken out; an unfinished one at the end stays. Bytes
/// that can never be a character come out as U+FFFD.
pub fn take_utf8(buf: &mut Vec<u8>) -> String {
    let mut out = String::new();
    loop {
        match std::str::from_utf8(buf) {
            Ok(s) => {
                out.push_str(s);
                buf.clear();
                return out;
            }
            Err(e) => {
                let good = e.valid_up_to();
                out.push_str(std::str::from_utf8(&buf[..good]).expect("checked"));
                match e.error_len() {
                    None => {
                        buf.drain(..good);
                        return out;
                    }
                    Some(bad) => {
                        out.push('\u{FFFD}');
                        buf.drain(..good + bad);
                    }
                }
            }
        }
    }
}

#[cfg(unix)]
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shells_programs_statuses_are_records() {
        let mut t = crate::osc7501::Tracker::default();
        let b64 = |s: &str| B64.encode(s);
        let out = format!(
            "\x1b]7501;state=working:app=deploy\x07\x1b]7501;state=blocked:kind=permission:id=eu-west:title={}:msg={}\x1b\\\x1b]7501;state=done:id=us-east\x07",
            b64("EU West"),
            b64("Approve deploy to eu-west (production)?")
        );
        t.feed(out.as_bytes());
        let home = config::home().display().to_string();
        let got = status_records("term_7", &format!("{home}/infra"), &t.records);
        assert_eq!(got.len(), 2, "working isn't a need: {got:?}");
        let eu = &got[0];
        assert_eq!(
            (eu.key.as_str(), eu.state, eu.kind.as_deref(), eu.app.as_deref()),
            ("terminals/term_7/id/eu-west", "blocked", Some("permission"), Some("deploy"))
        );
        assert_eq!(eu.title, "EU West in ~/infra", "says which terminal it came from");
        assert_eq!(eu.msg.as_deref(), Some("Approve deploy to eu-west (production)?"));
        let us = &got[1];
        assert_eq!((us.key.as_str(), us.state, us.kind.as_deref()), ("terminals/term_7/id/us-east", "done", None));
        assert_eq!(us.title, "deploy in ~/infra", "no title: the app it takes from its parent");
        // the root's own key, never the parent of the others'
        t.feed(b"\x1b]7501;state=error:app=deploy\x07");
        let got = status_records("term_7", "/srv", &t.records);
        assert_eq!(
            got.iter().map(|n| n.key.as_str()).collect::<Vec<_>>(),
            ["terminals/term_7/root", "terminals/term_7/id/eu-west", "terminals/term_7/id/us-east"]
        );
        assert_eq!(got[0].title, "deploy in /srv");
    }

    #[test]
    fn nonces_say_direction_then_seq_big_endian() {
        assert_eq!(nonce(TO_NODE, 0), [0; 12]);
        assert_eq!(nonce(TO_APP, 1), [0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 1]);
        assert_eq!(nonce(TO_NODE, 0x0102_0304_0506_0708), [0, 0, 0, 0, 1, 2, 3, 4, 5, 6, 7, 8]);
    }

    #[test]
    fn frames_open_only_with_their_key_direction_and_seq() {
        let s = Sealer::new(&[7; 32]);
        let data = s.seal(TO_APP, 3, b"hello");
        // ciphertext and a 16-byte tag
        assert_eq!(B64.decode(&data).unwrap().len(), 5 + 16);
        assert_eq!(s.open(TO_APP, 3, &data).unwrap(), b"hello");
        assert!(s.open(TO_NODE, 3, &data).is_none(), "the other direction");
        assert!(s.open(TO_APP, 4, &data).is_none(), "another seq");
        assert!(Sealer::new(&[8; 32]).open(TO_APP, 3, &data).is_none(), "another key");
        assert!(s.open(TO_APP, 3, "not base64!").is_none());
        // known answers (from Python's cryptography; CryptoKit's ChaChaPoly gives the same), for the
        // apps to check theirs against: the zero key's tag of nothing, and "ls -la\r" as an app's
        // frame 5 under a key of 32 nines
        let k = Sealer::new(&[0; 32]);
        assert_eq!(k.seal(TO_NODE, 0, b""), B64.encode(chacha_tag_of_empty()));
        assert_eq!(Sealer::new(&[9; 32]).seal(TO_NODE, 5, b"ls -la\r"), "IyoYiro8KQvvsor3Pz6BdOFsIi7uBGo=");
        assert_eq!(Sealer::new(&[9; 32]).open(TO_NODE, 5, "IyoYiro8KQvvsor3Pz6BdOFsIi7uBGo=").unwrap(), b"ls -la\r");
        assert!(s.open(TO_NODE, 0, &"A".repeat(200_000)).is_none(), "too big to be a frame");
    }

    /// ChaCha20-Poly1305 of nothing under the zero key and zero nonce: its tag alone.
    fn chacha_tag_of_empty() -> Vec<u8> {
        hex("4eb972c9a8fb3a1b382bb4d36f5ffad1")
    }

    fn hex(s: &str) -> Vec<u8> {
        (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect()
    }

    #[test]
    fn an_open_is_read_field_by_field() {
        let p = json!({"terminal": "term_ab12", "kind": "shell", "folder": "~/x", "cols": 100, "rows": 30,
                       "sealed_key": "abc", "keys": true});
        let o = parse_open(&p).unwrap();
        assert_eq!((o.kind, o.cols, o.rows, o.keys, o.folder.as_deref()), (Kind::Shell, 100, 30, true, Some("~/x")));
        let s = parse_open(&json!({"terminal": "term_1", "kind": "session", "handle": "scene", "sealed_key": "k",
                                   "keys": true}))
        .unwrap();
        assert_eq!((s.handle.as_deref(), s.keys, s.cols, s.rows), (Some("scene"), false, 80, 24));
        let refused = |p: Value| parse_open(&p).unwrap_err();
        assert!(refused(json!({"terminal": "x", "kind": "shell", "sealed_key": "k"})).contains("terminal"));
        assert!(refused(json!({"terminal": "term_../x", "kind": "shell", "sealed_key": "k"})).contains("terminal"));
        assert!(refused(json!({"terminal": "term_1", "kind": "vnc", "sealed_key": "k"})).contains("kind"));
        assert!(refused(json!({"terminal": "term_1", "kind": "shell"})).contains("sealed_key"));
        assert!(refused(json!({"terminal": "term_1", "kind": "shell", "sealed_key": "k", "cols": 0})).contains("cols"));
        assert!(
            refused(json!({"terminal": "term_1", "kind": "shell", "sealed_key": "k", "rows": 9999})).contains("rows")
        );
        assert!(refused(json!({"terminal": "term_1", "kind": "session", "sealed_key": "k", "handle": "Scene"}))
            .contains("handle"));
        // a thread names nothing: the agent has one session
        let o = parse_open(&json!({"terminal": "term_1", "kind": "session", "sealed_key": "k", "handle": "scene",
                                   "thread": "x"}));
        assert_eq!(o.unwrap().handle.as_deref(), Some("scene"));
    }

    /// The fixtures' open and drive, through their messages: a signed shell with an agent let in and its one line,
    /// matched against what was signed as core sent it; and a wait for a prompt.
    #[test]
    fn the_fixtures_open_and_drive() {
        let job = crate::jobs::fixture("terminal.open");
        let o = parse_open(&job["params"]).unwrap();
        assert_eq!(
            (o.terminal.as_str(), o.kind, o.folder.as_deref(), o.cols, o.rows, o.keys),
            ("term_88", Kind::Shell, Some("~/Documents"), 120, 40, true)
        );
        assert_eq!((o.open_id.as_deref(), o.command.as_deref()), (Some("a1B2c3D4e5F6g7H8"), Some("htop")));
        assert_eq!(o.driver, Some(("scene".into(), Some(1_792_753_860), Mode::Type)));
        let p: TerminalOpenParams = jobparams::params(&crate::jobs::fixture_params("terminal.open")).unwrap();
        let asked = jobparams::value(&p);
        for k in ["kind", "handle", "folder", "open_id", "driver", "driver_until", "driver_mode", "command"] {
            assert_eq!(asked.get(k).unwrap_or(&Value::Null), &job["params"][k], "{k}");
        }
        let drive: TerminalDriveParams = jobparams::params(&crate::jobs::fixture_params("terminal.drive")).unwrap();
        assert_eq!(drive.op, terminal_drive_params::Op::OP_WAIT);
        assert_eq!(
            (drive.pattern.as_deref(), drive.timeout.seconds, drive.driver.name.as_str()),
            (Some("\\$ $"), 20, "scene")
        );
        assert!(jobparams::params::<TerminalDriveParams>(&json!({"terminal": {"id": "term_88"}, "op": "OP_SCROLL"}))
            .unwrap_err()
            .starts_with("TerminalDriveParams: "));
    }

    #[test]
    fn shells_open_in_a_real_folder() {
        assert_eq!(shell_folder(None).unwrap(), config::home());
        assert!(shell_folder(Some("relative")).unwrap_err().contains("absolute"));
        assert!(shell_folder(Some("/nonexistent/x")).unwrap_err().contains("isn't a folder"));
        assert_eq!(shell_folder(Some("/tmp")).unwrap(), Path::new("/tmp").canonicalize().unwrap());
    }

    #[test]
    fn a_screen_is_painted_whole_then_by_changed_rows() {
        let a = rows_of("one\r\n\x1b[31mtwo\x1b[0m\r\nthree");
        assert_eq!(a, ["one", "\x1b[31mtwo\x1b[0m", "three"]);
        let first = repaint(None, &a).unwrap();
        assert!(first.starts_with("\x1b[?25l\x1b[0m\x1b[2J\x1b[1;1Hone"));
        assert!(first.contains("\x1b[3;1Hthree"));
        assert_eq!(repaint(Some(&a), &a), None);
        let b = rows_of("one\nTWO");
        assert_eq!(repaint(Some(&a), &b).unwrap(), "\x1b[2;1H\x1b[0m\x1b[2KTWO\x1b[0m\x1b[3;1H\x1b[0m\x1b[2K");
    }

    #[test]
    fn a_key_opens_one_terminal_ever() {
        let d = std::env::temp_dir().join(format!("pointman-node-keys-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let file = d.join("terminal-keys");
        let mut used = UsedKeys::load(file.clone());
        assert!(used.first_use(&[1; 32]).unwrap());
        assert!(!used.first_use(&[1; 32]).unwrap());
        assert!(used.first_use(&[2; 32]).unwrap());
        // remembered across restarts, owner-only, and never the key itself
        let mut again = UsedKeys::load(file.clone());
        assert!(!again.first_use(&[1; 32]).unwrap() && !again.first_use(&[2; 32]).unwrap());
        let text = std::fs::read_to_string(&file).unwrap();
        assert_eq!(text.lines().count(), 2);
        assert!(!text.contains(&B64.encode([1u8; 32])));
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
        std::fs::remove_dir_all(d).ok();
    }

    #[test]
    fn characters_split_across_frames_arrive_whole() {
        let mut b = Vec::new();
        b.extend("aé".as_bytes()[..2].iter()); // 'a' and é's first byte
        assert_eq!(take_utf8(&mut b), "a");
        assert_eq!(b, [0xC3]);
        b.push(0xA9);
        assert_eq!(take_utf8(&mut b), "é");
        assert!(b.is_empty());
        b.extend([b'x', 0xFF, b'y', 0xE2, 0x82]);
        assert_eq!(take_utf8(&mut b), "x\u{FFFD}y");
        assert_eq!(b, [0xE2, 0x82]);
        b.push(0xAC);
        assert_eq!(take_utf8(&mut b), "€");
    }

    #[test]
    fn each_epoch_has_a_key_of_its_own() {
        // known answers (from Python's hmac, HKDF written out over it), for the apps to check theirs against
        let hex = |b: &[u8]| b.iter().map(|x| format!("{x:02x}")).collect::<String>();
        let k = [9u8; 32];
        assert_eq!(epoch_key(&k, 0), k, "epoch 0's is the terminal's key");
        assert_eq!(hex(&epoch_key(&k, 1)), "09f407ba72fbe37969293c0c5b86af4a6fe4bd12dd75c2245343ddd95c213ec2");
        assert_eq!(hex(&epoch_key(&k, 2)), "cfb53a099f9afd3cf9c205b41af1310c6638e657f9c435bcaabe1710dc347ff3");
        // a direct path's attach key comes from the epoch's
        let c = Crypt::new(&k, 1);
        assert_eq!(hex(&c.attach), "edc3022b2bcf5186007ebf991d908a25d3af674bd6daac12104c43e877304005");
        assert_eq!(c.attach, direct::attach_key(&epoch_key(&k, 1)));
        // the same frame under each epoch's key is another
        let frame = |e| Crypt::new(&k, e).sealer.seal(TO_APP, 0, b"same");
        assert_ne!(frame(0), frame(1));
        assert!(Crypt::new(&k, 1).sealer.open(TO_APP, 0, &frame(0)).is_none());
    }

    #[test]
    fn keys_by_their_names() {
        assert_eq!(key_bytes("Enter").unwrap(), b"\r");
        assert_eq!(key_bytes("C-c").unwrap(), [3]);
        assert_eq!(key_bytes("C-D").unwrap(), [4]);
        assert_eq!(key_bytes("C-[").unwrap(), [0x1b]);
        assert_eq!(key_bytes("M-x").unwrap(), b"\x1bx");
        assert_eq!(key_bytes("M-Enter").unwrap(), b"\x1b\r");
        assert_eq!(key_bytes("Up").unwrap(), b"\x1b[A");
        assert_eq!(key_bytes("F5").unwrap(), b"\x1b[15~");
        assert_eq!(key_bytes("BSpace").unwrap(), [0x7f]);
        assert_eq!(key_bytes("q").unwrap(), b"q");
        assert_eq!(key_bytes("é").unwrap(), "é".as_bytes());
        assert!(key_bytes("Bogus").unwrap_err().contains("isn't a key"));
        assert!(key_bytes("C-").is_err() && key_bytes("").is_err());
    }

    #[test]
    fn a_screen_reads_as_its_last_lines() {
        let mut p = vt100::Parser::new(5, 20, SCROLLBACK);
        for n in 1..=12 {
            p.process(format!("line{n}   \r\n").as_bytes());
        }
        let all = screen_text(&mut p, 40);
        assert_eq!(all, (1..=12).map(|n| format!("line{n}")).collect::<Vec<_>>().join("\n"));
        assert_eq!(screen_text(&mut p, 3), "line10\nline11\nline12");
        // colours and cursor moves aren't text; the view's back at the bottom afterwards
        p.process(b"\x1b[31mred\x1b[0m");
        assert!(screen_text(&mut p, 2).ends_with("line12\nred"));
        assert_eq!(p.screen().scrollback(), 0);
        assert_eq!(screen_text(&mut vt100::Parser::new(5, 20, 0), 10), "");
    }

    /// James (6653 [7831]): an app back for a shell starts from a reset terminal, and what the node draws
    /// there is the same screen as before, colours and cursor too, with the scrollback above it in the app's
    /// own; a full-screen program's alternate screen comes back as that.
    #[test]
    fn a_shell_drawn_again_is_the_same_screen_and_scrollback() {
        let mut was = vt100::Parser::new(5, 20, SCROLLBACK);
        for n in 1..=12 {
            was.process(format!("line{n}\r\n").as_bytes());
        }
        was.process(b"\x1b[31mred\x1b[0m $ ");
        let mut now = vt100::Parser::new(5, 20, SCROLLBACK);
        now.process(&redraw(&mut was));
        assert_eq!(now.screen().contents(), was.screen().contents());
        assert_eq!(now.screen().cursor_position(), was.screen().cursor_position());
        assert_eq!(now.screen().cell(4, 0).unwrap().fgcolor(), vt100::Color::Idx(1), "red still");
        assert_eq!(screen_text(&mut now, 40), screen_text(&mut was, 40), "the scrollback as well");
        assert_eq!(was.screen().scrollback(), 0, "the view's back at the bottom");

        was.process(b"\x1b[?1049h\x1b[H\x1b[2Jfull screen");
        let mut now = vt100::Parser::new(5, 20, SCROLLBACK);
        now.process(&redraw(&mut was));
        assert!(now.screen().alternate_screen());
        assert_eq!(now.screen().contents(), was.screen().contents());
    }

    #[test]
    fn an_agent_is_let_in_for_an_hour_and_never_more_than_8() {
        let now = 1_760_000_000;
        assert_eq!(driver_until(None, now), now + 3600);
        assert_eq!(driver_until(Some(now + 60), now), now + 60);
        assert_eq!(driver_until(Some(now + 10 * 3600), now), now + 8 * 3600);
        let o = parse_open(&json!({"terminal": "term_1", "kind": "shell", "sealed_key": "k", "driver": "panels",
                                   "driver_until": now + 60, "driver_mode": "read"}))
        .unwrap();
        assert_eq!(o.driver, Some(("panels".into(), Some(now + 60), Mode::Read)));
        let o = parse_open(&json!({"terminal": "term_1", "kind": "shell", "sealed_key": "k", "driver": "panels"}));
        assert_eq!(o.unwrap().driver, Some(("panels".into(), None, Mode::Type)));
        let refused = |p: Value| parse_open(&p).unwrap_err();
        assert!(refused(json!({"terminal": "term_1", "kind": "session", "handle": "scene", "sealed_key": "k",
                               "driver": "panels"}))
        .contains("driver"));
        assert!(refused(json!({"terminal": "term_1", "kind": "shell", "sealed_key": "k", "driver": "Panels!"}))
            .contains("driver"));
        assert!(refused(json!({"terminal": "term_1", "kind": "shell", "sealed_key": "k", "driver": "panels",
                               "driver_mode": "root"}))
        .contains("driver_mode"));
    }

    #[test]
    fn a_shells_command_is_one_line() {
        let open =
            |c: Value| parse_open(&json!({"terminal": "term_1", "kind": "shell", "sealed_key": "k", "command": c}));
        assert_eq!(open(json!("nvim .")).unwrap().command.as_deref(), Some("nvim ."));
        assert_eq!(open(Value::Null).unwrap().command, None);
        assert_eq!(open(json!("é".repeat(COMMAND_MAX))).unwrap().command.map(|c| c.chars().count()), Some(COMMAND_MAX));
        for bad in [
            json!(""),
            json!("  "),
            json!("ls\nrm -rf ~"),
            json!("a\tb"),
            json!("\u{1b}[2J"),
            json!("\u{9b}"),
            json!("x".repeat(COMMAND_MAX + 1)),
            json!(["nvim"]),
        ] {
            assert!(open(bad.clone()).unwrap_err().contains("command"), "{bad}");
        }
        let session = json!({"terminal": "term_1", "kind": "session", "handle": "scene", "sealed_key": "k",
                             "command": "nvim ."});
        assert!(parse_open(&session).unwrap_err().contains("command"));
    }

    #[test]
    fn terminal_ids() {
        assert!(valid_terminal_id("term_abc-DEF_1"));
        assert!(!valid_terminal_id("term_") && !valid_terminal_id("abc") && !valid_terminal_id("term_a/b"));
        assert!(!valid_terminal_id(&format!("term_{}", "a".repeat(65))));
    }
}
