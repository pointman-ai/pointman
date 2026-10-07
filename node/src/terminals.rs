//! Terminals from the apps (MB-259): `terminal.open` for an agent's resident session (its herdr
//! pane) or a shell (a PTY with the person's login shell), and the sealed frames both ways.
//!
//! - **Opening:** only kinds this machine's node-allow.toml lists (`terminals = ["session",
//!   "shell"]`; none by default). `sealed_key` is a fresh 32-byte key sealed to this machine's
//!   vault key (v1, secret 0); a key the node has used before is refused, so a core that replays an
//!   old open and its frames can't type them into a new shell.
//! - **Frames:** `{"t": "term", "id", "seq", "data"}`, `data` base64 of ChaCha20-Poly1305 under the
//!   key, no associated data. The nonce is a big-endian u32 direction (0 app → node, 1 node → app)
//!   and the big-endian u64 seq. Each side counts from 0; a frame whose seq isn't higher than the
//!   last one taken, or that doesn't open, is dropped.
//! - **Control:** `term_ctl` ops `resize {cols, rows}`, `keys {on}` and `close {reason}` come in;
//!   `opened {cols, rows}` and `closed {reason}` go out.
//! - **A session** opens read-only: the node sends the pane's screen (herdr has no raw output, so
//!   it's repainted: the whole screen first, then the rows that changed), and types what comes in
//!   only after `keys on`. **A shell** takes keys from the start (`keys` true) and resizes.
//! - **Closing:** after 15 minutes without a frame either way, when the stream drops (core doesn't
//!   send `terminal.open` again after a reconnect), when the app or core closes it, or when the
//!   shell or session ends. Logs say which terminal, its kind, size and bytes, never what's in it.

use std::collections::{HashMap, HashSet, VecDeque};
use std::io::Write as _;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use chacha20poly1305::aead::{Aead, KeyInit};
use chacha20poly1305::{ChaCha20Poly1305, Key, Nonce};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use tokio::io::unix::AsyncFd;
use tokio::sync::mpsc;
use tokio::time::Instant;
use tracing::{debug, info, warn};

use crate::config;
use crate::jobs::Outcome;
use crate::proto::Command;
use crate::secrets::Vault;
use crate::sessions::{self, Sessions, State};
use crate::stream::Stream;
use crate::wakes::{self, Allow};

/// The command kinds this module answers.
pub const KINDS: [&str; 1] = ["terminal.open"];

pub fn is_terminal_kind(kind: &str) -> bool {
    KINDS.contains(&kind)
}

/// A terminal with no frame either way for this long is closed (core counts the same).
pub const IDLE: Duration = Duration::from_secs(15 * 60);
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
    fn first_use(&mut self, key: &[u8; 32]) -> Result<bool, String> {
        let digest: String = Sha256::digest(key).iter().map(|b| format!("{b:02x}")).collect();
        if self.seen.contains(&digest) {
            return Ok(false);
        }
        self.seen.insert(digest.clone());
        self.order.push_back(digest.clone());
        let rewrite = self.order.len() > KEPT_KEYS;
        while self.order.len() > KEPT_KEYS {
            if let Some(old) = self.order.pop_front() {
                self.seen.remove(&old);
            }
        }
        if let Some(dir) = self.file.parent() {
            std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        }
        let mut opts = std::fs::OpenOptions::new();
        opts.create(true).mode(0o600);
        if rewrite {
            opts.write(true).truncate(true);
        } else {
            opts.append(true);
        }
        let mut f = opts.open(&self.file).map_err(|e| format!("{}: {e}", self.file.display()))?;
        let text: String =
            if rewrite { self.order.iter().map(|d| format!("{d}\n")).collect() } else { format!("{digest}\n") };
        f.write_all(text.as_bytes()).map_err(|e| format!("{}: {e}", self.file.display()))?;
        Ok(true)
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
    pub thread: Option<u64>,
    pub folder: Option<String>,
    pub cols: u16,
    pub rows: u16,
    pub sealed_key: String,
    /// Keys from the start: a shell's, when core says so; a session never.
    pub keys: bool,
}

/// A terminal's id as core makes them: `term_` and up to 64 letters, digits, `-` and `_`.
pub fn valid_terminal_id(id: &str) -> bool {
    id.strip_prefix("term_").is_some_and(|rest| {
        !rest.is_empty() && rest.len() <= 64 && rest.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    })
}

pub fn parse_open(p: &Value) -> Result<Open, String> {
    let terminal = p.get("terminal").and_then(Value::as_str).unwrap_or_default().to_string();
    if !valid_terminal_id(&terminal) {
        return Err("terminal: an id like term_…".into());
    }
    let kind = match p.get("kind").and_then(Value::as_str) {
        Some("session") => Kind::Session,
        Some("shell") => Kind::Shell,
        other => return Err(format!("kind {other:?}: session or shell")),
    };
    let dim = |k: &str, default: u16, max: u16| -> Result<u16, String> {
        match p.get(k) {
            None | Some(Value::Null) => Ok(default),
            Some(v) => v
                .as_u64()
                .filter(|n| (1..=u64::from(max)).contains(n))
                .map(|n| n as u16)
                .ok_or_else(|| format!("{k}: a number from 1 to {max}")),
        }
    };
    let (cols, rows) = (dim("cols", 80, 1000)?, dim("rows", 24, 500)?);
    let sealed_key = p.get("sealed_key").and_then(Value::as_str).unwrap_or_default().to_string();
    if sealed_key.is_empty() || sealed_key.len() > 4096 {
        return Err("sealed_key: the terminal's key, sealed to this machine".into());
    }
    let (mut handle, mut thread, mut folder) = (None, None, None);
    match kind {
        Kind::Session => {
            let h = p.get("handle").and_then(Value::as_str).unwrap_or_default();
            if !sessions::valid_handle(h) {
                return Err(format!("{h:?} isn't a handle this node runs"));
            }
            handle = Some(h.to_string());
            // its number, or thr_…; none: the agent's newest session
            thread = match p.get("thread") {
                None | Some(Value::Null) => None,
                Some(t) => Some(
                    t.as_u64()
                        .or_else(|| t.as_str().and_then(|s| s.strip_prefix("thr_")).and_then(|n| n.parse().ok()))
                        .ok_or("thread: the session's thread")?,
                ),
            };
        }
        Kind::Shell => {
            folder = p.get("folder").and_then(Value::as_str).filter(|f| !f.trim().is_empty()).map(str::to_string);
        }
    }
    let keys = kind == Kind::Shell && p.get("keys").and_then(Value::as_bool).unwrap_or(false);
    Ok(Open { terminal, kind, handle, thread, folder, cols, rows, sealed_key, keys })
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

/// A pane's screen as rows (herdr's visible read, with its colours).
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

/// A PTY: its master (non-blocking, close-on-exec) and its slave, sized.
fn open_pty(cols: u16, rows: u16) -> std::io::Result<(OwnedFd, OwnedFd)> {
    let (mut master, mut slave): (libc::c_int, libc::c_int) = (-1, -1);
    let mut size = libc::winsize { ws_row: rows, ws_col: cols, ws_xpixel: 0, ws_ypixel: 0 };
    // SAFETY: openpty writes two fds into the ints given; no name buffer, default termios
    let r = unsafe { libc::openpty(&mut master, &mut slave, std::ptr::null_mut(), std::ptr::null_mut(), &mut size) };
    if r != 0 {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: both fds were just opened and are owned here alone
    let (master, slave) = unsafe { (OwnedFd::from_raw_fd(master), OwnedFd::from_raw_fd(slave)) };
    for fd in [master.as_raw_fd(), slave.as_raw_fd()] {
        // SAFETY: fcntl on an fd this function owns
        unsafe { libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) };
    }
    // SAFETY: as above
    unsafe {
        let flags = libc::fcntl(master.as_raw_fd(), libc::F_GETFL);
        libc::fcntl(master.as_raw_fd(), libc::F_SETFL, flags | libc::O_NONBLOCK);
    }
    Ok((master, slave))
}

fn set_size(master: &OwnedFd, cols: u16, rows: u16) {
    let size = libc::winsize { ws_row: rows, ws_col: cols, ws_xpixel: 0, ws_ypixel: 0 };
    // SAFETY: TIOCSWINSZ reads one winsize; the kernel tells the shell (SIGWINCH)
    unsafe { libc::ioctl(master.as_raw_fd(), libc::TIOCSWINSZ as _, &size) };
}

/// The person's login shell: their account's, else $SHELL, else /bin/sh.
pub fn login_shell() -> PathBuf {
    // SAFETY: getpwuid's record is read at once, on this thread
    let from_account = unsafe {
        let pw = libc::getpwuid(libc::getuid());
        if pw.is_null() || (*pw).pw_shell.is_null() {
            None
        } else {
            Some(std::ffi::CStr::from_ptr((*pw).pw_shell).to_string_lossy().into_owned())
        }
    };
    from_account
        .filter(|s| !s.is_empty())
        .or_else(|| std::env::var("SHELL").ok().filter(|s| !s.is_empty()))
        .map(PathBuf::from)
        .filter(|p| p.is_file())
        .unwrap_or_else(|| PathBuf::from("/bin/sh"))
}

/// The shell, as a login shell (`-zsh`), in its own session with the PTY as its terminal, in
/// `folder`, with a small environment of its own (never the node's).
fn spawn_shell(shell: &Path, folder: &Path, slave: OwnedFd) -> std::io::Result<tokio::process::Child> {
    let name = shell.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "sh".into());
    let home = config::home();
    let user = std::env::var("USER").unwrap_or_default();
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
        .env("LANG", std::env::var("LANG").ok().filter(|l| !l.is_empty()).unwrap_or_else(|| "en_US.UTF-8".into()))
        .stdin(std::process::Stdio::from(slave.try_clone()?))
        .stdout(std::process::Stdio::from(slave.try_clone()?))
        .stderr(std::process::Stdio::from(slave))
        .kill_on_drop(true);
    if let Ok(tmp) = std::env::var("TMPDIR") {
        cmd.env("TMPDIR", tmp);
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

/// Reads what's there now: Ok(0) at the end (the shell's gone: EIO on a Mac).
fn read_master(fd: &OwnedFd, buf: &mut [u8]) -> std::io::Result<usize> {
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

fn write_master(fd: &OwnedFd, buf: &[u8]) -> std::io::Result<usize> {
    // SAFETY: writes from a buffer of its own length
    let n = unsafe { libc::write(fd.as_raw_fd(), buf.as_ptr().cast(), buf.len()) };
    if n >= 0 {
        Ok(n as usize)
    } else {
        Err(std::io::Error::last_os_error())
    }
}

// ------------------------------------------------------------------------------- one terminal

/// Returns once a terminal is closed.
async fn shut(closed: &mut tokio::sync::watch::Receiver<bool>) {
    let _ = closed.wait_for(|c| *c).await;
}

enum Input {
    Keys(Vec<u8>),
    Resize(u16, u16),
}

struct Term {
    id: String,
    kind: Kind,
    /// What it's open on: `@handle #thread` or the folder (for logs and the job's message).
    target: String,
    sealer: Sealer,
    keys: AtomicBool,
    /// The last seq taken from the app.
    last_in: Mutex<Option<u64>>,
    next_out: AtomicU64,
    activity: Mutex<Instant>,
    opened: Instant,
    bytes_in: AtomicU64,
    bytes_out: AtomicU64,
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
}

pub struct Terminals {
    opts: Options,
    stream: Arc<Stream>,
    sessions: Arc<Sessions>,
    vault: Arc<Vault>,
    open: Mutex<HashMap<String, Arc<Term>>>,
    used: Mutex<UsedKeys>,
}

impl Terminals {
    pub fn new(opts: Options, stream: Arc<Stream>, sessions: Arc<Sessions>, vault: Arc<Vault>) -> Arc<Self> {
        let used = UsedKeys::load(opts.state_dir.join("terminal-keys"));
        Arc::new(Terminals { opts, stream, sessions, vault, open: Mutex::default(), used: Mutex::new(used) })
    }

    /// Takes the stream's terminal frames, closes idle terminals, and closes them all when the stream drops.
    pub fn start(self: &Arc<Self>) {
        let (tx, mut rx) = mpsc::unbounded_channel();
        self.stream.take_terminal_frames(tx);
        let me = self.clone();
        tokio::spawn(async move {
            while let Some(frame) = rx.recv().await {
                me.on_frame(&frame);
            }
        });
        let me = self.clone();
        tokio::spawn(async move {
            let mut up = me.stream.watch_up();
            let every = (me.opts.idle / 4).clamp(Duration::from_millis(50), Duration::from_secs(5));
            loop {
                tokio::select! {
                    changed = up.changed() => {
                        if changed.is_err() {
                            return;
                        }
                        if !*up.borrow_and_update() {
                            for id in me.ids() {
                                me.close(&id, "the node lost its connection to core", false);
                            }
                        }
                    }
                    _ = tokio::time::sleep(every) => {
                        let idle: Vec<String> = me
                            .open
                            .lock()
                            .unwrap()
                            .values()
                            .filter(|t| t.activity.lock().unwrap().elapsed() >= me.opts.idle)
                            .map(|t| t.id.clone())
                            .collect();
                        for id in idle {
                            me.close(&id, "idle", true);
                        }
                    }
                }
            }
        });
    }

    fn ids(&self) -> Vec<String> {
        self.open.lock().unwrap().keys().cloned().collect()
    }

    fn ctl(&self, id: &str, op: &str, mut extra: Value) {
        extra["t"] = json!("term_ctl");
        extra["id"] = json!(id);
        extra["op"] = json!(op);
        if !self.stream.send_frame(extra.to_string()) {
            debug!("terminal {id}: {op} not sent (no stream)");
        }
    }

    /// Sends output to the app, sealed, in frames of at most [`CHUNK`].
    fn output(&self, term: &Term, bytes: &[u8]) {
        for chunk in bytes.chunks(CHUNK) {
            let seq = term.next_out.fetch_add(1, Ordering::Relaxed);
            let data = term.sealer.seal(TO_APP, seq, chunk);
            let frame = json!({"t": "term", "id": term.id, "seq": seq, "data": data}).to_string();
            if self.stream.send_frame(frame) {
                term.bytes_out.fetch_add(chunk.len() as u64, Ordering::Relaxed);
                term.touch();
            }
        }
    }

    /// Closes one: its task stops (a shell is hung up), and the app is told when `tell`.
    pub fn close(&self, id: &str, reason: &str, tell: bool) {
        let Some(term) = self.open.lock().unwrap().remove(id) else { return };
        *term.reason.lock().unwrap() = Some(reason.to_string());
        term.closed.send_replace(true);
        if tell {
            self.ctl(id, "closed", json!({"reason": reason}));
        }
        info!(
            "terminal {id} closed ({reason}): {} on {}, open {:.0} s, {} bytes in, {} out",
            term.kind.as_str(),
            term.target,
            term.opened.elapsed().as_secs_f64(),
            term.bytes_in.load(Ordering::Relaxed),
            term.bytes_out.load(Ordering::Relaxed)
        );
    }

    /// One `term` or `term_ctl` frame from core.
    fn on_frame(&self, f: &Value) {
        let id = f["id"].as_str().unwrap_or_default();
        let Some(term) = self.open.lock().unwrap().get(id).cloned() else {
            debug!("a {} frame for terminal {id:?}, which isn't open here", f["t"]);
            return;
        };
        term.touch();
        if f["t"] == "term" {
            let (Some(seq), Some(data)) = (f["seq"].as_u64(), f["data"].as_str()) else {
                warn!("terminal {id}: a frame without seq or data");
                return;
            };
            let mut last = term.last_in.lock().unwrap();
            if last.is_some_and(|l| seq <= l) {
                warn!("terminal {id}: frame {seq} again or out of order; dropped");
                return;
            }
            let Some(bytes) = term.sealer.open(TO_NODE, seq, data) else {
                warn!("terminal {id}: frame {seq} doesn't open with its key; dropped");
                return;
            };
            *last = Some(seq);
            drop(last);
            term.bytes_in.fetch_add(bytes.len() as u64, Ordering::Relaxed);
            if !term.keys.load(Ordering::Relaxed) {
                debug!("terminal {id}: keys are off; {} bytes not typed", bytes.len());
                return;
            }
            let _ = term.input.send(Input::Keys(bytes));
            return;
        }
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
            }
            "close" => {
                let reason = f["reason"].as_str().filter(|r| !r.is_empty()).unwrap_or("closed");
                let reason: String = reason.chars().take(200).collect();
                self.close(id, &reason, true);
            }
            other => debug!("terminal {id}: control {other:?} ignored"),
        }
    }

    /// One `terminal.open`. Its job lasts as long as the terminal: core takes the job ending as the
    /// terminal closing (and finishes it itself when it closes one), so it's done once it's closed,
    /// or failed with why it couldn't open. Cancelling the job closes the terminal.
    pub async fn perform(self: &Arc<Self>, cmd: &Command) -> Outcome {
        let (term, mut result) = match self.open_one(cmd).await {
            Ok(open) => open,
            Err(why) => {
                warn!("terminal.open refused or failed: {why}");
                if let Some(id) = cmd.params.get("terminal").and_then(Value::as_str).filter(|i| valid_terminal_id(i)) {
                    if !self.open.lock().unwrap().contains_key(id) {
                        self.ctl(id, "closed", json!({"reason": why}));
                    }
                }
                return Outcome { status: "failed", message: why, result: None };
            }
        };
        struct CloseOnDrop<'a>(&'a Terminals, &'a str);
        impl Drop for CloseOnDrop<'_> {
            fn drop(&mut self) {
                self.0.close(self.1, "cancelled", true); // nothing when it's closed already
            }
        }
        let guard = CloseOnDrop(self, &term.id);
        shut(&mut term.closed.subscribe()).await;
        drop(guard);
        let reason = term.reason.lock().unwrap().clone().unwrap_or_else(|| "closed".into());
        let seconds = term.opened.elapsed().as_secs();
        result["seconds"] = json!(seconds);
        result["bytes_in"] = json!(term.bytes_in.load(Ordering::Relaxed));
        result["bytes_out"] = json!(term.bytes_out.load(Ordering::Relaxed));
        Outcome {
            status: "done",
            message: format!("{} on {} closed after {seconds} s: {reason}", term.kind.as_str(), term.target),
            result: Some(result),
        }
    }

    async fn open_one(self: &Arc<Self>, cmd: &Command) -> Result<(Arc<Term>, Value), String> {
        if let Some(m) = cmd.machine.as_deref().filter(|m| *m != self.opts.machine) {
            return Err(format!("this terminal is for machine {m}; this node is on {}", self.opts.machine));
        }
        let open = parse_open(&cmd.params)?;
        Allow::load(&self.opts.allow_file)?.check_terminal(open.kind.as_str())?;
        {
            let map = self.open.lock().unwrap();
            if map.contains_key(&open.terminal) {
                return Err(format!("terminal {} is already open", open.terminal));
            }
            if map.len() >= MAX_OPEN {
                return Err(format!("this node has {MAX_OPEN} terminals open already: close one first"));
            }
        }
        let key = self.vault.key()?;
        let opened = mb_vault::unseal(&open.sealed_key, &key, 0).map_err(|e| format!("the terminal's key: {e}"))?;
        let key: [u8; 32] = opened.try_into().map_err(|_| "the terminal's key isn't 32 bytes".to_string())?;
        if !self.used.lock().unwrap().first_use(&key)? {
            return Err("this terminal's key has been used before: each terminal needs a fresh one".into());
        }
        match open.kind {
            Kind::Session => self.open_session(open, &key).await,
            Kind::Shell => self.open_shell(open, &key),
        }
    }

    fn register(
        &self,
        open: &Open,
        target: String,
        key: &[u8; 32],
        keys: bool,
    ) -> (Arc<Term>, mpsc::UnboundedReceiver<Input>) {
        let (tx, rx) = mpsc::unbounded_channel();
        let term = Arc::new(Term {
            id: open.terminal.clone(),
            kind: open.kind,
            target,
            sealer: Sealer::new(key),
            keys: AtomicBool::new(keys),
            last_in: Mutex::new(None),
            next_out: AtomicU64::new(0),
            activity: Mutex::new(Instant::now()),
            opened: Instant::now(),
            bytes_in: AtomicU64::new(0),
            bytes_out: AtomicU64::new(0),
            input: tx,
            closed: tokio::sync::watch::Sender::new(false),
            reason: Mutex::new(None),
        });
        self.open.lock().unwrap().insert(open.terminal.clone(), term.clone());
        (term, rx)
    }

    fn open_shell(self: &Arc<Self>, open: Open, key: &[u8; 32]) -> Result<(Arc<Term>, Value), String> {
        let folder = shell_folder(open.folder.as_deref())?;
        let shell = self.opts.shell.clone().unwrap_or_else(login_shell);
        let (master, slave) = open_pty(open.cols, open.rows).map_err(|e| format!("making a terminal: {e}"))?;
        let child = spawn_shell(&shell, &folder, slave).map_err(|e| format!("starting {}: {e}", shell.display()))?;
        let master = AsyncFd::new(master).map_err(|e| format!("making a terminal: {e}"))?;
        let target = folder.display().to_string();
        let (term, input) = self.register(&open, target.clone(), key, open.keys);
        info!(
            "terminal {} opened: a shell ({}) in {target}, {}×{}, keys {}",
            open.terminal,
            shell.display(),
            open.cols,
            open.rows,
            if open.keys { "on" } else { "off" }
        );
        self.ctl(&open.terminal, "opened", json!({"cols": open.cols, "rows": open.rows}));
        tokio::spawn(self.clone().run_shell(term.clone(), master, child, input));
        Ok((
            term,
            json!({"terminal": open.terminal, "kind": "shell", "folder": target, "cols": open.cols, "rows": open.rows}),
        ))
    }

    async fn run_shell(
        self: Arc<Self>,
        term: Arc<Term>,
        master: AsyncFd<OwnedFd>,
        mut child: tokio::process::Child,
        mut input: mpsc::UnboundedReceiver<Input>,
    ) {
        let mut closed = term.closed.subscribe();
        let mut buf = vec![0u8; CHUNK];
        let mut pending: VecDeque<u8> = VecDeque::new();
        let why = loop {
            // output waits while the stream is behind
            while self.stream.backlog() > BACKLOG && !*closed.borrow() {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            tokio::select! {
                _ = shut(&mut closed) => break None,
                status = child.wait() => {
                    // what it printed last, then it's closed
                    while let Ok(n) = read_master(master.get_ref(), &mut buf) {
                        if n == 0 { break; }
                        self.output(&term, &buf[..n]);
                    }
                    break Some(match status {
                        Ok(s) => match s.code() {
                            Some(c) => format!("the shell exited ({c})"),
                            None => "the shell exited".to_string(),
                        },
                        Err(_) => "the shell exited".to_string(),
                    });
                }
                ready = master.readable() => {
                    let Ok(mut guard) = ready else { break Some("the terminal failed".into()) };
                    match guard.try_io(|fd| read_master(fd.get_ref(), &mut buf)) {
                        Ok(Ok(0)) => {
                            // hung up; the shell's exit says how
                            let status = tokio::time::timeout(Duration::from_secs(2), child.wait()).await;
                            break Some(match status {
                                Ok(Ok(s)) if s.code().is_some() => format!("the shell exited ({})", s.code().unwrap()),
                                _ => "the shell exited".to_string(),
                            });
                        }
                        Ok(Ok(n)) => self.output(&term, &buf[..n]),
                        Ok(Err(e)) => break Some(format!("the terminal failed: {e}")),
                        Err(_would_block) => {}
                    }
                }
                ready = master.writable(), if !pending.is_empty() => {
                    let Ok(mut guard) = ready else { break Some("the terminal failed".into()) };
                    let (a, _) = pending.as_slices();
                    match guard.try_io(|fd| write_master(fd.get_ref(), a)) {
                        Ok(Ok(n)) => { pending.drain(..n); }
                        Ok(Err(e)) => break Some(format!("the terminal failed: {e}")),
                        Err(_would_block) => {}
                    }
                }
                got = input.recv() => match got {
                    Some(Input::Keys(bytes)) => {
                        if pending.len() + bytes.len() > 4 * MAX_INPUT {
                            warn!("terminal {}: input is backing up; {} bytes dropped", term.id, bytes.len());
                        } else {
                            pending.extend(bytes);
                        }
                    }
                    Some(Input::Resize(c, r)) => {
                        set_size(master.get_ref(), c, r);
                        debug!("terminal {}: resized to {c}×{r}", term.id);
                    }
                    None => break None,
                },
            }
        };
        // hang the shell up: its whole session, then for good if it lingers
        if let Some(pid) = child.id() {
            // SAFETY: signals to the shell's own process group (it's its session's leader)
            unsafe { libc::kill(-(pid as libc::pid_t), libc::SIGHUP) };
            if tokio::time::timeout(Duration::from_secs(2), child.wait()).await.is_err() {
                unsafe { libc::kill(-(pid as libc::pid_t), libc::SIGKILL) };
                let _ = child.wait().await;
            }
        }
        drop(master);
        if let Some(why) = why {
            self.close(&term.id, &why, true);
        }
    }

    async fn open_session(self: &Arc<Self>, open: Open, key: &[u8; 32]) -> Result<(Arc<Term>, Value), String> {
        let handle = open.handle.clone().unwrap_or_default();
        let thread = match open.thread {
            Some(t) => t,
            None => self.latest_session(&handle).await?,
        };
        let pane = self
            .sessions
            .pane_of(&handle, thread)
            .await
            .map_err(|e| format!("@{handle}'s session for thread {thread}: {e}"))?
            .ok_or_else(|| format!("@{handle} has no session open for thread {thread} on this machine"))?;
        if matches!(self.sessions.pane_state(&pane).await, State::Exited | State::Missing) {
            return Err(format!("@{handle}'s session for thread {thread} has ended"));
        }
        let (cols, rows) = self.sessions.pane_size(&pane).await.unwrap_or((open.cols, open.rows));
        let target = format!("@{handle} #{thread}");
        let (term, input) = self.register(&open, target.clone(), key, false);
        info!("terminal {} opened: {target}'s session (pane {pane}), {cols}×{rows}, keys off", open.terminal);
        self.ctl(&open.terminal, "opened", json!({"cols": cols, "rows": rows}));
        tokio::spawn(self.clone().run_session(term.clone(), pane.clone(), input));
        Ok((
            term,
            json!({"terminal": open.terminal, "kind": "session", "handle": handle, "thread": thread, "pane": pane,
                   "cols": cols, "rows": rows}),
        ))
    }

    /// The thread of an agent's newest open session here, when the app didn't say which.
    async fn latest_session(&self, handle: &str) -> Result<u64, String> {
        let views = self.sessions.views().await.map_err(|e| format!("@{handle}'s sessions: {e}"))?;
        views
            .iter()
            .filter(|v| v.handle == handle && !matches!(v.state, State::Exited | State::Missing))
            .max_by(|a, b| a.since.unwrap_or(0.0).total_cmp(&b.since.unwrap_or(0.0)))
            .map(|v| v.thread)
            .ok_or_else(|| format!("@{handle} has no session open on this machine"))
    }

    async fn run_session(self: Arc<Self>, term: Arc<Term>, pane: String, mut input: mpsc::UnboundedReceiver<Input>) {
        let mut closed = term.closed.subscribe();
        let mut shown: Option<Vec<String>> = None;
        let mut checked = Instant::now();
        let why = loop {
            tokio::select! {
                _ = shut(&mut closed) => break None,
                got = input.recv() => match got {
                    Some(Input::Keys(bytes)) => {
                        // what a person's keyboard sends, as it is: their keys now
                        if let Err(e) = self.sessions.send_raw(&pane, &String::from_utf8_lossy(&bytes)).await {
                            warn!("terminal {}: typing into pane {pane}: {e}", term.id);
                        }
                    }
                    // the pane's size is herdr's; the app's terminal is drawn again whole
                    Some(Input::Resize(..)) => shown = None,
                    None => break None,
                },
                _ = tokio::time::sleep(SESSION_POLL) => {
                    if self.stream.backlog() > BACKLOG {
                        continue;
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
        if let Some(why) = why {
            self.close(&term.id, &why, true);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
        let s = parse_open(&json!({"terminal": "term_1", "kind": "session", "handle": "scene", "thread": 9,
                                   "sealed_key": "k", "keys": true}))
        .unwrap();
        assert_eq!((s.handle.as_deref(), s.thread, s.keys, s.cols, s.rows), (Some("scene"), Some(9), false, 80, 24));
        let refused = |p: Value| parse_open(&p).unwrap_err();
        assert!(refused(json!({"terminal": "x", "kind": "shell", "sealed_key": "k"})).contains("terminal"));
        assert!(refused(json!({"terminal": "term_../x", "kind": "shell", "sealed_key": "k"})).contains("terminal"));
        assert!(refused(json!({"terminal": "term_1", "kind": "vnc", "sealed_key": "k"})).contains("kind"));
        assert!(refused(json!({"terminal": "term_1", "kind": "shell"})).contains("sealed_key"));
        assert!(refused(json!({"terminal": "term_1", "kind": "shell", "sealed_key": "k", "cols": 0})).contains("cols"));
        assert!(
            refused(json!({"terminal": "term_1", "kind": "shell", "sealed_key": "k", "rows": 9999})).contains("rows")
        );
        assert!(refused(
            json!({"terminal": "term_1", "kind": "session", "sealed_key": "k", "handle": "Scene", "thread": 1})
        )
        .contains("handle"));
        assert!(refused(json!({"terminal": "term_1", "kind": "session", "sealed_key": "k", "handle": "scene",
                               "thread": "x"}))
        .contains("thread"));
        // no thread: the agent's newest session; or thr_…
        let s = |t: Value| {
            parse_open(
                &json!({"terminal": "term_1", "kind": "session", "sealed_key": "k", "handle": "scene", "thread": t}),
            )
            .unwrap()
            .thread
        };
        assert_eq!((s(Value::Null), s(json!("thr_868")), s(json!(868))), (None, Some(868), Some(868)));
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
        let d = std::env::temp_dir().join(format!("mb-node-keys-{}", std::process::id()));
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
    fn terminal_ids() {
        assert!(valid_terminal_id("term_abc-DEF_1"));
        assert!(!valid_terminal_id("term_") && !valid_terminal_id("abc") && !valid_terminal_id("term_a/b"));
        assert!(!valid_terminal_id(&format!("term_{}", "a".repeat(65))));
    }
}
