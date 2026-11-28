//! A terminal's keeper (docs/dev/terminals.md, "Resume"; James, thread 1018 [6661]; shipwright's review,
//! thread 6653 [6840]): `pointman term-keep` (hidden), one per terminal, in a session of its own, so the
//! terminal outlives the node (an update, a crash) and a node started next carries on with it.
//!
//! - **A shell's keeper holds the shell:** it opens the PTY and starts the person's login shell in it (as
//!   terminals.rs did itself before: `-zsh`, its own session with the PTY as its terminal, the folder, a
//!   small environment of its own), and is the shell's parent.
//! - **An agent's keeper** (`--command`) holds an agent's resident session (sessions.rs): the shell runs one line
//!   and becomes the agent's program, which it holds as a shell's.
//! - **A session terminal's keeper** (no `--shell`) holds no PTY: an app watching an agent's session, which has a
//!   keeper of its own. It only holds what [`Held`] says.
//! - **It's the one place the terminal's key and epoch live** while the node is gone, in its memory only. A
//!   node sets it up once (`SETUP`); every node after gets them back first (`HELD`), and asks it for the
//!   next epoch (`NEXT_EPOCH`), which it counts up and keeps before it answers (`EPOCH`), so no two nodes
//!   ever get the same epoch.
//! - **Only the node's own program may talk to it.** Before it reads a byte of a connection it checks who
//!   made it: on macOS its audit token (`LOCAL_PEERTOKEN`), whose code must be validly signed and meet the
//!   keeper's own designated requirement (the next version of a node signed by a team meets it too); on
//!   Linux `SO_PEERCRED`, the same uid, and `/proc/<pid>/exe` the file (device and inode) at the path the
//!   node runs from (`--node-exe`) as it is when the peer connects, so a node updated in place (a new file
//!   moved in at that path) still passes (shipwright's review, 6653 [7007]). Anyone else is closed at once,
//!   logged with their pid and path, and never takes the node's place. (`--any-peer`, hidden, is for tests
//!   only, and in debug builds only.) [`connect`] checks the keeper the same way, so a socket put in a
//!   keeper's place gets no keystrokes; [`connect_to_adopt`] asks only for the same user of one a node before
//!   this left, which runs on from a file an update may have replaced (on macOS too: its code then no longer
//!   checks against its file).
//! - **Whether terminals outlive an update** at all is [`outlives_updates`]: not on a Mac whose node is
//!   signed ad hoc, whose requirement no other build can meet.
//! - **One node at a time** talks to it, on a Unix socket `<dir>/<id>.sock` (owner-only, in an owner-only
//!   folder). A new connection from the node replaces the one before.
//! - **It keeps the shell's output until the node acks it** (`ACK`), up to [`HOLD_BYTES`]; past that it
//!   stops reading, and the shell waits. A node that connects gets [`Held`] first, then all the output not
//!   acked yet, then the rest as it comes. Each `OUTPUT` says the offset of its first byte, counted from the
//!   keeper's start.
//! - **It ends**, hanging up the shell's whole session (every job it started, SIGKILL for what lingers 2 s
//!   later), when its node says `HANGUP`, or when no node has been connected for [`ALONE`]. When the shell
//!   exits it tells the node connected (`EXITED`, after all the output) and goes once the node has acked it
//!   all or closed; with none connected it waits up to [`ALONE`] for one to tell.
//!
//! **On the socket**, both ways, messages of `[kind: u8][length: u32, big-endian][payload]`, a payload of
//! at most [`MAX_PAYLOAD`]:
//!
//! | kind | way | payload |
//! |---|---|---|
//! | 0 `OUTPUT` | keeper → node | the offset of its first byte (u64, big-endian), then the shell's output |
//! | 1 `EXITED` | keeper → node | why it ended, UTF-8: `the shell exited (0)`, `the shell exited` |
//! | 2 `KEYS` | node → keeper | bytes for the shell, written to the PTY in order |
//! | 3 `RESIZE` | node → keeper | cols, rows: two big-endian u16 |
//! | 4 `HANGUP` | node → keeper | none: hang up and end |
//! | 5 `HELD` | keeper → node | [`Held`] as JSON: first on every connection once it's set up, and the answer to `SETUP` |
//! | 6 `SETUP` | node → keeper | [`Held`] as JSON: taken once, by a keeper not set up yet (its id and kind) |
//! | 7 `NEXT_EPOCH` | node → keeper | none: it counts the epoch up, keeps it, then answers `EPOCH` |
//! | 8 `EPOCH` | keeper → node | the epoch now (u32, big-endian) |
//! | 9 `KEYS_ON` | node → keeper | one byte, 0 or 1: the `keys` it hands the next node |
//! | 10 `ACK` | node → keeper | u64, big-endian: the node has the output up to there |
//!
//! A message the keeper doesn't take (a second `SETUP`, an epoch before one) drops that node's connection. A
//! `HANGUP` is done when the keeper closes the socket: the shell's session is gone by then.
//!
//! **Around the socket:**
//! - It's bound under another name (`<id>.bind`) and linked to `<id>.sock` once it takes connections, never
//!   over a file that's there: a keeper whose socket name is taken fails to start, and so does [`start`].
//!   [`start`] waits for the file and never connects.
//! - A keeper holds a lock on `<dir>/<id>.log` while it runs, which is how [`found`] tells a live one from a
//!   socket left behind, without connecting. Its errors and the connections it refused go to that log (its
//!   stderr, from [`start`]); an empty one goes when it ends.
//! - A keeper whose socket is gone (its folder removed) ends at once when no node is connected, since no
//!   node could reach it again (ttydirect, thread 6653 [6733]). It looks about once a second.
//! - SIGTERM, SIGINT or SIGHUP to it hang the shell up and end it, as `HANGUP` does.
//! - A shell with more than [`MAX_KEYS`] of keys waiting ends, as `the shell isn't taking input` (as
//!   terminals.rs's own shells).

use std::collections::VecDeque;
use std::os::fd::{AsRawFd, OwnedFd, RawFd};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio::io::unix::{AsyncFd, AsyncFdReadyGuard};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::unix::{OwnedReadHalf, OwnedWriteHalf};
use tokio::net::UnixListener;
use tokio::signal::unix::{signal, Signal, SignalKind};
use tokio::time::Instant;
use zeroize::Zeroize;

use crate::terminals::{
    open_pty, read_master, session_members, set_size, signal_session, spawn_shell, write_master, CHUNK, MAX_INPUT,
};

/// The shell's output kept until the node acks it.
pub const HOLD_BYTES: usize = 1 << 20;
/// A keeper with no node connected this long ends, the shell with it.
pub const ALONE: Duration = Duration::from_secs(120);
/// The most one message carries.
pub const MAX_PAYLOAD: usize = 256 * 1024;
/// Keys the shell hasn't taken yet, at most.
pub const MAX_KEYS: usize = 4 * MAX_INPUT;

pub const OUTPUT: u8 = 0;
pub const EXITED: u8 = 1;
pub const KEYS: u8 = 2;
pub const RESIZE: u8 = 3;
pub const HANGUP: u8 = 4;
pub const HELD: u8 = 5;
pub const SETUP: u8 = 6;
pub const NEXT_EPOCH: u8 = 7;
pub const EPOCH: u8 = 8;
pub const KEYS_ON: u8 = 9;
pub const ACK: u8 = 10;

/// How long [`start`] waits for a keeper's socket. Longer in tests, whose keeper is the whole test binary started
/// again: under a full parallel run on macOS, the first one after a build took over 5 s to start (MB-581). A keeper
/// that fails still says so at once, so only one that's slow to start waits this long.
const START_WAIT: Duration = Duration::from_secs(if cfg!(test) { 30 } else { 5 });
/// How often a keeper with no node looks for its socket.
const LOOK_EVERY: Duration = Duration::from_secs(1);
/// Connections refused that are logged, at most (then one line that more were).
const REFUSALS_LOGGED: u32 = 50;

/// What a keeper is started with: `pointman term-keep --dir D --id term_7 [--shell S [--command LINE]] --folder F
/// --cols C --rows R` (and `--alone-secs`, hidden, for tests).
#[derive(Debug, Clone)]
pub struct Spec {
    /// Where its socket goes (the node's terminals folder).
    pub dir: PathBuf,
    pub id: String,
    /// None: an app's session terminal's keeper, with no PTY, which only holds.
    pub shell: Option<PathBuf>,
    /// A line the shell runs and becomes, as `-zsh -i -c LINE` (an agent's resident session, sessions.rs, or a
    /// signed shell's command, terminals.rs): your environment as an interactive login shell has it, and no prompt
    /// drawn or marked. None: the shell itself.
    pub command: Option<String>,
    pub folder: PathBuf,
    pub cols: u16,
    pub rows: u16,
    /// [`ALONE`], but shorter in tests.
    pub alone: Duration,
    /// The path the node runs from ([`node_exe`]): on Linux, the file a node must be run from to talk to it.
    pub node_exe: PathBuf,
}

/// The path the node was started as, which stays the node's across an update (`~/.local/bin/pointman-node`,
/// or the nixos profile's): its `argv[0]` when that's absolute, else the file it runs from. Taken once, early,
/// before an update can replace the file.
pub fn node_exe() -> PathBuf {
    static PATH: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    PATH.get_or_init(|| {
        std::env::args_os()
            .next()
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .or_else(|| std::env::current_exe().ok())
            .unwrap_or_default()
    })
    .clone()
}

/// Whether this node's terminals outlive it through an update, so it leaves them to the node started next
/// (shipwright's review, 6653 [7007]). A debug build: always (the tests). On macOS: only when it's signed
/// with a team's identity, whose designated requirement the next version meets too; signed ad hoc
/// (sign-macos.sh's fallback), the requirement is this build's own hash, which no other build meets, so its
/// terminals close as they did before resume. On Linux: always (a keeper checks the file at the node's path
/// as it is then).
pub fn outlives_updates() -> bool {
    static KEEPS: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *KEEPS.get_or_init(|| cfg!(debug_assertions) || peer::outlives_updates())
}

/// What a keeper holds for its terminal, in its memory only: what the node gave it at `SETUP`, the epoch as
/// it's counted up since, and `keys` as the node last said. No Debug: it holds the key.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Held {
    pub id: String,
    /// "shell", "agent" (an agent's resident session, which runs a command: sessions.rs) or "session" (an app's
    /// session terminal, which holds no PTY).
    pub kind: String,
    pub handle: Option<String>,
    pub target: String,
    /// The terminal's key (epoch 0's), base64.
    pub key: String,
    pub epoch: u32,
    pub signer: Option<String>,
    pub plain_keys: bool,
    pub keys: bool,
    /// When it opened, in unix seconds.
    pub opened: u64,
}

/// The keeper's socket.
pub fn socket_path(dir: &Path, id: &str) -> PathBuf {
    dir.join(format!("{id}.sock"))
}

/// Its log, and its lock while it runs.
fn log_path(dir: &Path, id: &str) -> PathBuf {
    dir.join(format!("{id}.log"))
}

/// An id that's one file name in `dir`, and no more.
fn check_id(id: &str) -> Result<(), String> {
    if id.is_empty() || id.starts_with('.') || id.contains('/') || id.contains('\0') {
        return Err(format!("{id:?} isn't a terminal's id"));
    }
    Ok(())
}

/// `dir`, made if it's missing, and owner-only.
fn own_dir(dir: &Path) -> std::io::Result<()> {
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
    let mode = std::fs::metadata(dir)?.permissions().mode();
    if mode & 0o077 != 0 {
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

/// Whether the keeper of `id` in `dir` is running: it holds its log's lock.
fn alive(dir: &Path, id: &str) -> bool {
    let Ok(log) = std::fs::File::open(log_path(dir, id)) else { return false };
    // SAFETY: flock on a file this function holds open; let go when it closes
    let r = unsafe { libc::flock(log.as_raw_fd(), libc::LOCK_SH | libc::LOCK_NB) };
    r != 0 && std::io::Error::last_os_error().raw_os_error() == Some(libc::EWOULDBLOCK)
}

/// A file's identity, so a keeper knows its socket from one in its place.
fn inode(p: &Path) -> Option<(u64, u64)> {
    std::fs::symlink_metadata(p).ok().map(|m| (m.dev(), m.ino()))
}

/// One message as it goes on the socket.
fn message(kind: u8, payload: &[u8]) -> Vec<u8> {
    let mut m = Vec::with_capacity(5 + payload.len());
    m.push(kind);
    m.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    m.extend_from_slice(payload);
    m
}

/// The messages in what's come in so far. Each read only adds to it, so [`Frames::recv`] can be cancelled
/// (a `select!`) without losing half a message.
#[derive(Default)]
struct Frames {
    buf: Vec<u8>,
}

impl Frames {
    /// The next whole message, if it's all here; Err when what's come isn't one.
    fn next(&mut self) -> Result<Option<(u8, Vec<u8>)>, ()> {
        if self.buf.len() < 5 {
            return Ok(None);
        }
        let len = u32::from_be_bytes([self.buf[1], self.buf[2], self.buf[3], self.buf[4]]) as usize;
        if len > MAX_PAYLOAD {
            return Err(());
        }
        if self.buf.len() < 5 + len {
            return Ok(None);
        }
        let kind = self.buf[0];
        let payload = self.buf[5..5 + len].to_vec();
        self.buf.drain(..5 + len);
        Ok(Some((kind, payload)))
    }

    /// The next message; None once the other side's gone, or sent something that isn't one.
    async fn recv(&mut self, r: &mut OwnedReadHalf) -> Option<(u8, Vec<u8>)> {
        loop {
            match self.next() {
                Ok(Some(m)) => return Some(m),
                Ok(None) => {}
                Err(()) => return None,
            }
            self.buf.reserve(64 * 1024);
            match r.read_buf(&mut self.buf).await {
                Ok(0) | Err(_) => return None,
                Ok(_) => {}
            }
        }
    }
}

// ------------------------------------------------------------------------------- who's on the other end

/// Who may talk to a keeper: the node's own program, or (tests' `--any-peer`, debug builds only) anyone.
enum Peers {
    Node(peer::Program),
    #[cfg(debug_assertions)]
    Any,
}

impl Peers {
    fn check(&self, fd: RawFd) -> Result<(), String> {
        match self {
            Peers::Node(p) => p.check(fd),
            #[cfg(debug_assertions)]
            Peers::Any => Ok(()),
        }
    }
}

/// This program, as the other end of a socket must be.
#[cfg(target_os = "macos")]
mod peer {
    use std::os::fd::RawFd;

    use core_foundation::base::TCFType;
    use core_foundation::data::CFData;
    use security_framework::os::macos::code_signing::{Flags, GuestAttributes, SecCode, SecRequirement};

    #[link(name = "Security", kind = "framework")]
    extern "C" {
        // a SecStaticCodeRef or SecCodeRef in, a SecRequirementRef out
        fn SecCodeCopyDesignatedRequirement(
            code: *const std::ffi::c_void,
            flags: u32,
            requirement: *mut *const std::ffi::c_void,
        ) -> i32;
        // a SecStaticCodeRef or SecCodeRef in, a CFDictionaryRef out
        fn SecCodeCopySigningInformation(
            code: *const std::ffi::c_void,
            flags: u32,
            information: *mut *const std::ffi::c_void,
        ) -> i32;
        static kSecCodeInfoTeamIdentifier: core_foundation::string::CFStringRef;
    }

    /// kSecCSSigningInformation
    const SIGNING_INFORMATION: u32 = 1 << 1;

    /// The team that signed a code object (static or running), if one did: none when it's signed ad hoc.
    pub(super) fn team_of(code: *const std::ffi::c_void) -> Option<String> {
        use core_foundation::base::{CFType, TCFType};
        use core_foundation::dictionary::CFDictionary;
        use core_foundation::string::CFString;
        let mut info = std::ptr::null();
        // SAFETY: a code object in, a dictionary it then owns out (create rule)
        let status = unsafe { SecCodeCopySigningInformation(code, SIGNING_INFORMATION, &mut info) };
        if status != 0 || info.is_null() {
            return None;
        }
        // SAFETY: just copied, owned here; the key is a constant of Security's
        let info: CFDictionary<CFString, CFType> = unsafe { CFDictionary::wrap_under_create_rule(info as _) };
        let key = unsafe { CFString::wrap_under_get_rule(kSecCodeInfoTeamIdentifier) };
        let team = info.find(&key)?.downcast::<CFString>()?.to_string();
        (!team.is_empty()).then_some(team)
    }

    /// Signed by a team: a requirement the next version of the node meets too.
    pub fn outlives_updates() -> bool {
        SecCode::for_self(Flags::NONE).ok().and_then(|me| team_of(me.as_concrete_TypeRef().cast())).is_some()
    }

    /// What the peer must be: code meeting this program's designated requirement, taken when the process
    /// starts (its file may be replaced later, by an update), or (adopting) only the same user.
    pub enum Program {
        Requirement(SecRequirement),
        SameUser(libc::uid_t),
    }

    impl Program {
        /// For a keeper: the node, as this program's requirement says (`node_exe` is Linux's).
        pub fn for_node(_node_exe: &std::path::Path) -> Result<Program, String> {
            Program::here()
        }

        /// For a node adopting a keeper a node before it left: the same user is enough, as on Linux. That
        /// keeper runs on from the file it started from, which an update has replaced since, so its code no
        /// longer checks against its file ("the code on disk does not match what is running": term_36, at the
        /// 05:24 update on 11 Oct; ttyapp, 6653 [7832]). A keeper someone else put there learns nothing: the key
        /// comes from it, so what the app sends under the terminal's own key doesn't open under its key, and
        /// none of it goes to the keeper. The keeper checks the node in full.
        pub fn to_adopt() -> Result<Program, String> {
            // SAFETY: getuid can't fail
            Ok(Program::SameUser(unsafe { libc::getuid() }))
        }

        pub fn here() -> Result<Program, String> {
            let me = SecCode::for_self(Flags::NONE).map_err(|e| format!("its own code: {e}"))?;
            Program::designated(me.as_concrete_TypeRef().cast()).map_err(|e| format!("its own {e}: is it signed?"))
        }

        /// The program in a file, as it's signed there (the tests').
        #[cfg(test)]
        pub fn of_file(path: &std::path::Path) -> Result<Program, String> {
            use security_framework::os::macos::code_signing::SecStaticCode;
            let url = core_foundation::url::CFURL::from_path(path, false).ok_or("not a path")?;
            let code = SecStaticCode::from_path(&url, Flags::NONE).map_err(|e| format!("its code: {e}"))?;
            Program::designated(code.as_concrete_TypeRef().cast())
        }

        /// A code object's designated requirement (static or running).
        fn designated(code: *const std::ffi::c_void) -> Result<Program, String> {
            let mut req = std::ptr::null();
            // SAFETY: a code object in, a requirement it then owns out (create rule)
            let status = unsafe { SecCodeCopyDesignatedRequirement(code, 0, &mut req) };
            if status != 0 || req.is_null() {
                return Err(format!("designated requirement (OSStatus {status})"));
            }
            // SAFETY: just copied, owned here
            Ok(Program::Requirement(unsafe { SecRequirement::wrap_under_create_rule(req as _) }))
        }

        /// The peer of a connected Unix socket is this program: its audit token (not just its pid, which a
        /// process could hand on by exec), its code validly signed and meeting the requirement. Or, adopting,
        /// its user.
        pub fn check(&self, fd: RawFd) -> Result<(), String> {
            let req = match self {
                Program::Requirement(req) => req,
                Program::SameUser(uid) => {
                    let (mut theirs, mut gid) = (0, 0);
                    // SAFETY: getpeereid fills the two ids
                    if unsafe { libc::getpeereid(fd, &mut theirs, &mut gid) } != 0 {
                        return Err(format!("its user: {}", std::io::Error::last_os_error()));
                    }
                    return if theirs == *uid { Ok(()) } else { Err(format!("user {theirs}, not {uid}")) };
                }
            };
            let mut token = [0u8; 32];
            let mut len = token.len() as libc::socklen_t;
            // SAFETY: getsockopt fills at most `len` bytes of `token`
            let r = unsafe {
                libc::getsockopt(fd, libc::SOL_LOCAL, libc::LOCAL_PEERTOKEN, token.as_mut_ptr().cast(), &mut len)
            };
            if r != 0 || len as usize != token.len() {
                return Err(format!("its audit token: {}", std::io::Error::last_os_error()));
            }
            let token = CFData::from_buffer(&token);
            let mut guest = GuestAttributes::new();
            guest.set_audit_token(token.as_concrete_TypeRef());
            let code =
                SecCode::copy_guest_with_attribues(None, &guest, Flags::NONE).map_err(|e| format!("its code: {e}"))?;
            code.check_validity(Flags::NONE, req).map_err(|e| format!("not this program: {e}"))
        }
    }

    /// The peer's pid and executable, for the log.
    pub fn who(fd: RawFd) -> String {
        let mut pid: libc::pid_t = 0;
        let mut len = std::mem::size_of::<libc::pid_t>() as libc::socklen_t;
        // SAFETY: getsockopt fills at most `len` bytes of `pid`
        let r = unsafe {
            libc::getsockopt(fd, libc::SOL_LOCAL, libc::LOCAL_PEERPID, (&mut pid as *mut libc::pid_t).cast(), &mut len)
        };
        if r != 0 {
            return "a process it couldn't tell".into();
        }
        let mut path = vec![0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
        // SAFETY: proc_pidpath writes at most the buffer's length
        let n = unsafe { libc::proc_pidpath(pid, path.as_mut_ptr().cast(), path.len() as u32) };
        let path = if n > 0 { String::from_utf8_lossy(&path[..n as usize]).into_owned() } else { "?".into() };
        format!("pid {pid} ({path})")
    }
}

/// This program, as the other end of a socket must be.
#[cfg(target_os = "linux")]
mod peer {
    use std::os::fd::RawFd;
    use std::os::unix::fs::MetadataExt;
    use std::path::{Path, PathBuf};

    /// Its user, and the file the peer must run from.
    pub struct Program {
        uid: u32,
        exe: Exe,
    }

    enum Exe {
        /// This process's own file (device and inode), taken when it starts.
        Ours((u64, u64)),
        /// The file at this path when the peer connects: the node's, as an update leaves it.
        At(PathBuf),
        /// Any: the same user is enough.
        Any,
    }

    fn cred(fd: RawFd) -> Result<libc::ucred, String> {
        let mut cred = libc::ucred { pid: 0, uid: 0, gid: 0 };
        let mut len = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
        // SAFETY: getsockopt fills at most `len` bytes of `cred`
        let r = unsafe {
            libc::getsockopt(fd, libc::SOL_SOCKET, libc::SO_PEERCRED, (&mut cred as *mut libc::ucred).cast(), &mut len)
        };
        if r != 0 {
            return Err(format!("its credentials: {}", std::io::Error::last_os_error()));
        }
        Ok(cred)
    }

    fn file(p: &Path) -> Result<(u64, u64), String> {
        let m = std::fs::metadata(p).map_err(|e| format!("{}: {e}", p.display()))?;
        Ok((m.dev(), m.ino()))
    }

    fn uid() -> u32 {
        // SAFETY: getuid can't fail
        unsafe { libc::getuid() }
    }

    /// The keeper checks the node's file at its path when a node connects: an update (a new file moved
    /// in at that path, or a new nixos profile) passes, as on macOS the node's next signed version does.
    pub fn outlives_updates() -> bool {
        true
    }

    impl Program {
        /// For a keeper: run as the file at `node_exe`, as it is when the node connects. Anyone who can
        /// put a file there can run their own node anyway.
        pub fn for_node(node_exe: &Path) -> Result<Program, String> {
            file(node_exe)?;
            Ok(Program { uid: uid(), exe: Exe::At(node_exe.to_path_buf()) })
        }

        /// For a node adopting a keeper a node before it left (from the file it ran from then, maybe
        /// replaced since): the same user is enough. A keeper someone else put there learns nothing: the
        /// key comes from it, so what the app sends under the terminal's own key doesn't open under its
        /// key, and none of it goes to the keeper.
        pub fn to_adopt() -> Result<Program, String> {
            Ok(Program { uid: uid(), exe: Exe::Any })
        }

        /// This process's own file, as it is now: for a node checking a keeper it has just started.
        pub fn here() -> Result<Program, String> {
            Ok(Program { uid: uid(), exe: Exe::Ours(file(Path::new("/proc/self/exe"))?) })
        }

        pub fn check(&self, fd: RawFd) -> Result<(), String> {
            let cred = cred(fd)?;
            if cred.uid != self.uid {
                return Err(format!("user {}, not {}", cred.uid, self.uid));
            }
            let want = match &self.exe {
                Exe::Any => return Ok(()),
                Exe::Ours(id) => *id,
                Exe::At(p) => file(p)?,
            };
            if file(Path::new(&format!("/proc/{}/exe", cred.pid))).map_err(|e| format!("its file: {e}"))? != want {
                return Err("not this program".into());
            }
            Ok(())
        }
    }

    /// The peer's pid and executable, for the log.
    pub fn who(fd: RawFd) -> String {
        match cred(fd) {
            Ok(c) => {
                let exe = std::fs::read_link(format!("/proc/{}/exe", c.pid));
                format!("pid {} ({})", c.pid, exe.map(|p| p.display().to_string()).unwrap_or_else(|_| "?".into()))
            }
            Err(_) => "a process it couldn't tell".into(),
        }
    }
}

// ------------------------------------------------------------------------------- the keeper

/// `pointman term-keep`: the keeper itself, until it ends, answering only this program. Its exit code: 0, or
/// 1 when it couldn't start (why on stderr).
pub fn keep(spec: Spec) -> i32 {
    keep_with(spec, false)
}

/// `pointman term-keep --any-peer`, for tests: as [`keep`], but anyone may connect. Debug builds only.
#[cfg(debug_assertions)]
pub fn keep_for_any_peer(spec: Spec) -> i32 {
    keep_with(spec, true)
}

fn keep_with(spec: Spec, any_peer: bool) -> i32 {
    own_session();
    let runtime = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
        Ok(r) => r,
        Err(e) => {
            eprintln!("pointman term-keep: {e}");
            return 1;
        }
    };
    match runtime.block_on(keeper(&spec, any_peer)) {
        Ok(()) => 0,
        Err(why) => {
            eprintln!("pointman term-keep: terminal {}: {why}", spec.id);
            1
        }
    }
}

/// A keeper's first step: a session of its own, so what it holds doesn't end with the node (launchd and a
/// terminal stop the node's group). Made here rather than between fork and exec, so the node can start it
/// with posix_spawn ([`start`]). It fails only for a group's leader: one an older node started in a session
/// of its own already.
pub fn own_session() {
    // SAFETY: setsid takes nothing and changes only this process
    unsafe { libc::setsid() };
}

/// Who it answers, its lock, socket and shell, then [`Keeper::run`] until it ends.
async fn keeper(spec: &Spec, any_peer: bool) -> Result<(), String> {
    check_id(&spec.id)?;
    // from the start, so a stop that comes early still hangs the shell up
    let signals = [SignalKind::terminate(), SignalKind::interrupt(), SignalKind::hangup()].map(|k| signal(k).ok());
    // the node: on macOS this program's requirement, taken now, before an update can replace its file
    let peers = match any_peer {
        #[cfg(debug_assertions)]
        true => Peers::Any,
        _ => Peers::Node(peer::Program::for_node(&spec.node_exe)?),
    };
    own_dir(&spec.dir).map_err(|e| format!("its folder {}: {e}", spec.dir.display()))?;
    let log_file = log_path(&spec.dir, &spec.id);
    let lock = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .open(&log_file)
        .map_err(|e| format!("its log {}: {e}", log_file.display()))?;
    // a moment's grace for a `found` looking at a keeper of this id that went before
    let mut tries = 0;
    // SAFETY: flock on the log this function holds open until the keeper ends
    while unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
        tries += 1;
        if tries > 50 {
            return Err("it already has a keeper".into());
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let sock = socket_path(&spec.dir, &spec.id);
    if std::fs::symlink_metadata(&sock).is_ok() {
        return Err(format!("its socket's name {} is taken", sock.display()));
    }
    // bound under another name, so the socket appears only once it takes connections
    let bind = spec.dir.join(format!("{}.bind", spec.id));
    let _ = std::fs::remove_file(&bind);
    let listener = UnixListener::bind(&bind).map_err(|e| format!("its socket {}: {e}", bind.display()))?;
    let undo = |why: String| {
        let _ = std::fs::remove_file(&bind);
        why
    };
    std::fs::set_permissions(&bind, std::fs::Permissions::from_mode(0o600))
        .map_err(|e| undo(format!("its socket {}: {e}", bind.display())))?;
    let shell = match &spec.shell {
        Some(shell) => {
            let (master, slave) =
                open_pty(spec.cols, spec.rows).map_err(|e| undo(format!("making a terminal: {e}")))?;
            let child = spawn_shell(shell, spec.command.as_deref(), &spec.folder, slave, &spec.dir)
                .map_err(|e| undo(format!("starting {}: {e}", shell.display())))?;
            let master = AsyncFd::new(master).map_err(|e| undo(format!("making a terminal: {e}")))?;
            Some((child, master))
        }
        None => None,
    };
    let keeper = Keeper::new(spec, shell, peers);
    // linked, never renamed: a file someone put there in the meantime stays, and this keeper doesn't start
    let linked = std::fs::hard_link(&bind, &sock);
    let _ = std::fs::remove_file(&bind);
    if let Err(e) = linked {
        keeper.run_down().await;
        return Err(if e.kind() == std::io::ErrorKind::AlreadyExists {
            format!("its socket's name {} is taken", sock.display())
        } else {
            format!("its socket {}: {e}", sock.display())
        });
    }
    let ours = inode(&sock);
    keeper.run(listener, &sock, ours, signals).await;
    // what's left of it: its socket (unless another's in its place), and its log if nothing went wrong
    if inode(&sock) == ours {
        let _ = std::fs::remove_file(&sock);
    }
    if std::fs::metadata(&log_file).is_ok_and(|m| m.len() == 0) {
        let _ = std::fs::remove_file(&log_file);
    }
    drop(lock);
    Ok(())
}

/// The node's side of the socket, while one's connected: what it says.
struct Node {
    r: OwnedReadHalf,
    frames: Frames,
}

impl Node {
    /// What it's sent that's there now, read without waiting (straight from the socket, whatever tokio last
    /// saw of it), up to a few messages' worth.
    fn drain(&mut self) {
        let fd = self.r.as_ref().as_raw_fd();
        let mut chunk = vec![0u8; 64 * 1024];
        let mut read = 0;
        while read < 4 * MAX_PAYLOAD {
            // SAFETY: reads into a buffer of its own length, without waiting
            let n = unsafe { libc::recv(fd, chunk.as_mut_ptr().cast(), chunk.len(), libc::MSG_DONTWAIT) };
            if n <= 0 {
                break;
            }
            self.frames.buf.extend_from_slice(&chunk[..n as usize]);
            read += n as usize;
        }
    }
}

/// What a node's message comes to.
enum Took {
    Go,
    HangUp,
    /// It sent something the keeper doesn't take: that node's dropped.
    Drop,
}

struct Keeper {
    id: String,
    alone: Duration,
    peers: Peers,
    /// A shell's, or None for a session's keeper.
    child: Option<tokio::process::Child>,
    /// The shell's session (its pid).
    sid: u32,
    /// Until the shell's hung up.
    master: Option<AsyncFd<OwnedFd>>,
    /// The shell's output from [`Keeper::acked`] on, which the node hasn't acked: at most [`HOLD_BYTES`].
    out: VecDeque<u8>,
    /// The offset of `out`'s first byte: how much of the output the node has acked.
    acked: u64,
    /// Keys not yet written to the PTY.
    keys: VecDeque<u8>,
    /// Why the shell ended, once it has: told to a node after all of the output.
    exited: Option<String>,
    /// Its program is a command the shell runs (`--command`): an agent's resident session, or a shell an app
    /// opened with one (EXT-16).
    command: bool,
    /// Once a node has set it up.
    held: Option<Held>,
    refused: u32,
}

impl Keeper {
    fn new(spec: &Spec, shell: Option<(tokio::process::Child, AsyncFd<OwnedFd>)>, peers: Peers) -> Keeper {
        let (child, master) = shell.unzip();
        // the shell leads its own session: its id is the shell's pid (gone from `child` once it's waited on)
        let sid = child.as_ref().and_then(|c| c.id()).unwrap_or(0);
        Keeper {
            id: spec.id.clone(),
            alone: spec.alone,
            peers,
            child,
            sid,
            master,
            out: VecDeque::new(),
            acked: 0,
            keys: VecDeque::new(),
            exited: None,
            command: spec.command.is_some(),
            held: None,
            refused: 0,
        }
    }

    /// What it can hold: with a PTY, a shell (and with a command, an agent's session too); without one, an
    /// app's session terminal.
    fn holds(&self, kind: &str) -> bool {
        match (self.child.is_some(), self.command) {
            (true, true) => kind == "agent" || kind == "shell",
            (true, false) => kind == "shell",
            (false, _) => kind == "session",
        }
    }

    /// How much output there's been, all told: the offset the next byte gets.
    fn total(&self) -> u64 {
        self.acked + self.out.len() as u64
    }

    /// One line in its log.
    fn say(&self, what: &str) {
        eprintln!("pointman term-keep: terminal {}: {what}", self.id);
    }

    async fn run(
        mut self,
        listener: UnixListener,
        sock: &Path,
        ours: Option<(u64, u64)>,
        signals: [Option<Signal>; 3],
    ) {
        let [mut term, mut int, mut hup] = signals;
        let mut node: Option<Node> = None;
        let mut writer: Option<OwnedWriteHalf> = None;
        // what's going to the node, in order (whole messages), and how much of it is written
        let (mut queue, mut written) = (Vec::<u8>::new(), 0usize);
        // the output queued for this node up to there; its EXITED queued, and written
        let (mut sent, mut told, mut has_told) = (0u64, false, false);
        let mut alone_since = Instant::now();
        let mut look = tokio::time::interval(LOOK_EVERY);
        look.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let mut buf = vec![0u8; CHUNK];
        loop {
            // told, and acked all: done
            if has_told && self.acked == self.total() {
                break;
            }
            // the next of the output for the node (once it's set up), or after all of it, how the shell ended
            if writer.is_some() && queue.is_empty() && self.held.is_some() {
                let total = self.total();
                if sent < total {
                    let from = (sent - self.acked) as usize;
                    let n = ((total - sent) as usize).min(MAX_PAYLOAD - 8);
                    let mut payload = Vec::with_capacity(8 + n);
                    payload.extend_from_slice(&sent.to_be_bytes());
                    payload.extend(self.out.range(from..from + n));
                    (queue, written, sent) = (message(OUTPUT, &payload), 0, sent + n as u64);
                } else if let (Some(why), false) = (&self.exited, told) {
                    (queue, written, told) = (message(EXITED, why.as_bytes()), 0, true);
                }
            }
            let mut gone = false;
            tokio::select! {
                accepted = listener.accept() => {
                    let Ok((s, _)) = accepted else { continue };
                    // who it is, before a byte of it is read
                    if let Err(why) = self.peers.check(s.as_raw_fd()) {
                        self.refused += 1;
                        if self.refused <= REFUSALS_LOGGED {
                            self.say(&format!("refused a connection from {}: {why}", peer::who(s.as_raw_fd())));
                        }
                        if self.refused == REFUSALS_LOGGED {
                            self.say("(no more refusals logged)");
                        }
                        continue;
                    }
                    // what the node before sent before this one came still counts (its last keys, acks, epoch),
                    // in order; answers to it go nowhere
                    if let Some(before) = node.as_mut() {
                        before.drain();
                        let (mut nowhere, mut sent_before) = (Vec::new(), sent);
                        let mut hang_up = false;
                        while let Ok(Some((kind, payload))) = before.frames.next() {
                            match self.take(kind, payload, &mut nowhere, &mut sent_before).await {
                                Took::Go => {}
                                Took::HangUp => { hang_up = true; break; }
                                Took::Drop => break,
                            }
                        }
                        if hang_up {
                            break;
                        }
                    }
                    // the node before goes; this one gets what it holds first, then the output not acked
                    let (r, w) = s.into_split();
                    (node, writer) = (Some(Node { r, frames: Frames::default() }), Some(w));
                    (queue, written, sent, told, has_told) = (Vec::new(), 0, self.acked, false, false);
                    if let Some(h) = &self.held {
                        queue = message(HELD, &serde_json::to_vec(h).unwrap_or_default());
                    }
                }
                got = from_node(node.as_mut()) => match got {
                    Some((kind, payload)) => match self.take(kind, payload, &mut queue, &mut sent).await {
                        Took::Go => {}
                        Took::HangUp => break,
                        Took::Drop => gone = true,
                    },
                    None => gone = true,
                },
                ready = writable(writer.as_ref()), if written < queue.len() => {
                    match ready.and_then(|()| try_write(writer.as_ref(), &queue[written..])) {
                        Ok(n) => {
                            written += n;
                            if written == queue.len() {
                                (queue, written) = (Vec::new(), 0);
                                has_told = told;
                            }
                        }
                        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {}
                        Err(_) => {
                            // it's gone, but what it sent before it went still goes to the shell: read to its end
                            (writer, queue, written, told) = (None, Vec::new(), 0, false);
                            alone_since = Instant::now();
                        }
                    }
                }
                status = child_exit(self.child.as_mut()), if self.exited.is_none() => {
                    // what it printed last, then it's hung up
                    if let Some(m) = &self.master {
                        let mut more = 0;
                        while let Ok(n) = read_master(m.get_ref(), &mut buf) {
                            if n == 0 || more > HOLD_BYTES { break; }
                            self.out.extend(&buf[..n]);
                            more += n;
                        }
                    }
                    self.ended(exit_reason(status.ok())).await;
                }
                ready = readable(self.master.as_ref()), if self.out.len() < HOLD_BYTES => {
                    let room = (HOLD_BYTES - self.out.len()).min(buf.len());
                    let read = match ready {
                        Ok(mut guard) => guard.try_io(|fd| read_master(fd.get_ref(), &mut buf[..room])).ok(),
                        Err(e) => Some(Err(e)),
                    };
                    match read {
                        Some(Ok(0)) => {
                            // hung up; the shell's exit says how
                            let status = tokio::time::timeout(Duration::from_secs(2), child_exit(self.child.as_mut())).await;
                            self.ended(exit_reason(status.ok().and_then(Result::ok))).await;
                        }
                        Some(Ok(n)) => self.out.extend(&buf[..n]),
                        Some(Err(e)) => self.ended(format!("the terminal failed: {e}")).await,
                        None => {} // would block
                    }
                }
                ready = writable_pty(self.master.as_ref()), if !self.keys.is_empty() => {
                    let wrote = match ready {
                        Ok(mut guard) => {
                            let (a, _) = self.keys.as_slices();
                            guard.try_io(|fd| write_master(fd.get_ref(), a)).ok()
                        }
                        Err(e) => Some(Err(e)),
                    };
                    match wrote {
                        Some(Ok(n)) => { self.keys.drain(..n); }
                        Some(Err(e)) => self.ended(format!("the terminal failed: {e}")).await,
                        None => {} // would block
                    }
                }
                _ = tokio::time::sleep_until(alone_since + self.alone), if writer.is_none() => break,
                // no node could reach it again
                _ = look.tick(), if writer.is_none() => if inode(sock) != ours { break },
                _ = recv_signal(term.as_mut()) => break,
                _ = recv_signal(int.as_mut()) => break,
                _ = recv_signal(hup.as_mut()) => break,
            }
            if gone {
                // a node that had all of it, the end too, needn't ack it
                if has_told {
                    break;
                }
                (node, writer, queue, written, told) = (None, None, Vec::new(), 0, false);
                alone_since = Instant::now();
            }
        }
        // the node hears it's done (the socket closes) only once the session's gone
        self.run_down().await;
        drop((node, writer));
    }

    /// One message from the node: `answers` gets what it says back, `sent` follows its acks.
    async fn take(&mut self, kind: u8, payload: Vec<u8>, answers: &mut Vec<u8>, sent: &mut u64) -> Took {
        match (kind, payload) {
            (KEYS, bytes) => {
                if self.master.is_some() {
                    // never half a paste: a shell that isn't reading ends instead
                    if self.keys.len() + bytes.len() > MAX_KEYS {
                        self.ended("the shell isn't taking input".into()).await;
                    } else {
                        self.keys.extend(bytes);
                    }
                }
            }
            (RESIZE, size) if size.len() == 4 => {
                if let Some(m) = &self.master {
                    let (c, r) = (u16::from_be_bytes([size[0], size[1]]), u16::from_be_bytes([size[2], size[3]]));
                    set_size(m.get_ref(), c, r);
                }
            }
            (HANGUP, none) if none.is_empty() => return Took::HangUp,
            (SETUP, held) => match self.set_up(&held) {
                Ok(answer) => answers.extend_from_slice(&answer),
                Err(why) => {
                    self.say(&format!("dropped its node: {why}"));
                    return Took::Drop;
                }
            },
            (NEXT_EPOCH, none) if none.is_empty() => {
                // counted up and kept before it's told
                match self.held.as_mut().and_then(|h| h.epoch.checked_add(1).inspect(|&n| h.epoch = n)) {
                    Some(n) => answers.extend_from_slice(&message(EPOCH, &n.to_be_bytes())),
                    None => {
                        self.say("dropped its node: an epoch before a setup, or past the last");
                        return Took::Drop;
                    }
                }
            }
            (KEYS_ON, on) if on.len() == 1 && on[0] <= 1 && self.held.is_some() => {
                if let Some(h) = self.held.as_mut() {
                    h.keys = on[0] == 1;
                }
            }
            (ACK, to) if to.len() == 8 => {
                let to = u64::from_be_bytes(to.try_into().unwrap_or_default()).min(self.total());
                if to > self.acked {
                    self.out.drain(..(to - self.acked) as usize);
                    self.acked = to;
                }
                *sent = (*sent).max(self.acked);
            }
            (kind, _) => {
                self.say(&format!("dropped its node: a message it doesn't take (kind {kind})"));
                return Took::Drop;
            }
        }
        Took::Go
    }

    /// A node's `SETUP`: what it gives the keeper to hold, taken once; the answer, `HELD`.
    fn set_up(&mut self, json: &[u8]) -> Result<Vec<u8>, String> {
        if self.held.is_some() {
            return Err("a second setup".into());
        }
        let held: Held = serde_json::from_slice(json).map_err(|e| format!("a setup that isn't one: {e}"))?;
        if held.id != self.id || !self.holds(&held.kind) {
            return Err(format!("a setup for {} {}, which keeper {} can't hold", held.kind, held.id, self.id));
        }
        let answer = message(HELD, &serde_json::to_vec(&held).unwrap_or_default());
        self.held = Some(held);
        Ok(answer)
    }

    /// The shell's gone, or goes now: why, and its session hung up.
    async fn ended(&mut self, why: String) {
        self.exited = Some(why);
        self.keys.clear();
        self.hang_up().await;
    }

    /// The keeper's end: the shell's session hung up, if it isn't yet, and the key let go.
    async fn run_down(mut self) {
        if self.exited.is_none() {
            self.hang_up().await;
        }
        if let Some(h) = self.held.as_mut() {
            h.key.zeroize();
        }
    }

    /// Hangs up the shell's whole session (every job it started), then for good whatever lingers 2 s
    /// later: as terminals.rs's `run_shell` did.
    async fn hang_up(&mut self) {
        self.master = None;
        let Some(child) = self.child.as_mut() else { return };
        let sid = self.sid;
        if sid > 1 {
            // SAFETY: a signal to the shell's own process group (it leads its session)
            unsafe { libc::kill(-(sid as libc::pid_t), libc::SIGHUP) };
            let _ = tokio::task::spawn_blocking(move || signal_session(sid, libc::SIGHUP)).await;
            let deadline = Instant::now() + Duration::from_secs(2);
            loop {
                let _ = child.try_wait(); // the shell itself, once it's gone
                let left = tokio::task::spawn_blocking(move || session_members(sid)).await.unwrap_or_default();
                if left.is_empty() {
                    break;
                }
                if Instant::now() > deadline {
                    // SAFETY: as above, then each process that's left in the session
                    unsafe { libc::kill(-(sid as libc::pid_t), libc::SIGKILL) };
                    let _ = tokio::task::spawn_blocking(move || signal_session(sid, libc::SIGKILL)).await;
                    break;
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        }
        let _ = tokio::time::timeout(Duration::from_secs(2), child.wait()).await;
    }
}

fn exit_reason(status: Option<std::process::ExitStatus>) -> String {
    match status.and_then(|s| s.code()) {
        Some(c) => format!("the shell exited ({c})"),
        None => "the shell exited".to_string(),
    }
}

// what `select!` waits on, or nothing (forever) when there's none

async fn from_node(node: Option<&mut Node>) -> Option<(u8, Vec<u8>)> {
    match node {
        Some(n) => n.frames.recv(&mut n.r).await,
        None => std::future::pending().await,
    }
}

async fn writable(w: Option<&OwnedWriteHalf>) -> std::io::Result<()> {
    match w {
        Some(w) => w.writable().await,
        None => std::future::pending().await,
    }
}

fn try_write(w: Option<&OwnedWriteHalf>, bytes: &[u8]) -> std::io::Result<usize> {
    match w {
        Some(w) => w.try_write(bytes),
        None => Err(std::io::ErrorKind::NotConnected.into()),
    }
}

async fn child_exit(c: Option<&mut tokio::process::Child>) -> std::io::Result<std::process::ExitStatus> {
    match c {
        Some(c) => c.wait().await,
        None => std::future::pending().await,
    }
}

async fn readable(m: Option<&AsyncFd<OwnedFd>>) -> std::io::Result<AsyncFdReadyGuard<'_, OwnedFd>> {
    match m {
        Some(m) => m.readable().await,
        None => std::future::pending().await,
    }
}

async fn writable_pty(m: Option<&AsyncFd<OwnedFd>>) -> std::io::Result<AsyncFdReadyGuard<'_, OwnedFd>> {
    match m {
        Some(m) => m.writable().await,
        None => std::future::pending().await,
    }
}

async fn recv_signal(s: Option<&mut Signal>) {
    match s {
        Some(s) => {
            s.recv().await;
        }
        None => std::future::pending().await,
    }
}

// ------------------------------------------------------------------------------- the node's side

/// Starts a keeper for `spec` (`exe term-keep …`, in a session of its own, nothing inherited), and returns
/// once its socket takes connections (or why it didn't within 5 s). The node's PATH, HOME, LANG and TMPDIR
/// are passed to it for the shell's environment. It fails if the socket's name is taken.
///
/// With posix_spawn, never fork(): the keeper makes its session itself ([`keep`]), so there's no `pre_exec`
/// and std spawns it that way. A fork() from the node, which has many threads, runs libSystem's fork
/// handlers in the child, and one aborted there (`_os_once_gate_corruption_abort` in `_notify_fork_child`)
/// while another thread was in a once-init (loupe, thread 9175 [9191]).
pub async fn start(exe: &Path, spec: &Spec) -> Result<(), String> {
    check_id(&spec.id)?;
    own_dir(&spec.dir).map_err(|e| format!("its folder {}: {e}", spec.dir.display()))?;
    let sock = socket_path(&spec.dir, &spec.id);
    if std::fs::symlink_metadata(&sock).is_ok() {
        return Err(format!("terminal {}'s socket {} is taken", spec.id, sock.display()));
    }
    if alive(&spec.dir, &spec.id) {
        return Err(format!("terminal {} already has a keeper", spec.id));
    }
    let log_file = log_path(&spec.dir, &spec.id);
    let log = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .open(&log_file)
        .map_err(|e| format!("its log {}: {e}", log_file.display()))?;
    let before = log.metadata().map(|m| m.len()).unwrap_or(0);
    let mut cmd = tokio::process::Command::new(exe);
    cmd.arg("term-keep").arg("--dir").arg(&spec.dir).arg("--id").arg(&spec.id);
    if let Some(shell) = &spec.shell {
        cmd.arg("--shell").arg(shell);
    }
    if let Some(line) = &spec.command {
        cmd.arg("--command").arg(line);
    }
    cmd.arg("--folder")
        .arg(&spec.folder)
        .arg("--cols")
        .arg(spec.cols.to_string())
        .arg("--rows")
        .arg(spec.rows.to_string())
        .arg("--alone-secs")
        .arg(spec.alone.as_secs().max(1).to_string())
        .arg("--node-exe")
        .arg(&spec.node_exe)
        .current_dir("/")
        .env_clear()
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::from(log));
    for k in ["PATH", "HOME", "LANG", "TMPDIR"] {
        if let Some(v) = std::env::var_os(k) {
            cmd.env(k, v);
        }
    }
    // not waited on once it's going: tokio reaps it when it ends, or launchd once the node's gone. Started again
    // while Linux says it's "Text file busy" (harnesses::start_async; MB-580)
    let mut child =
        crate::harnesses::start_async(&mut cmd).await.map_err(|e| format!("starting {}: {e}", exe.display()))?;
    let deadline = Instant::now() + START_WAIT;
    loop {
        if std::fs::symlink_metadata(&sock).is_ok() {
            return Ok(());
        }
        if let Ok(Some(status)) = child.try_wait() {
            let said = std::fs::read(&log_file).unwrap_or_default();
            let said = String::from_utf8_lossy(said.get(before as usize..).unwrap_or_default());
            let said = said.trim().lines().last().unwrap_or("").trim_start_matches("pointman term-keep: ").to_string();
            return Err(if said.is_empty() { format!("its keeper ended ({status})") } else { said });
        }
        if Instant::now() > deadline {
            // it hangs up whatever it started
            if let Some(pid) = child.id() {
                // SAFETY: a signal to the keeper this function started
                unsafe { libc::kill(pid as libc::pid_t, libc::SIGTERM) };
            }
            return Err(format!("its keeper didn't start in {} s", START_WAIT.as_secs()));
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// What a keeper says.
#[derive(PartialEq, Eq)]
pub enum FromKeeper {
    /// What it holds: first on each connection once it's set up, and the answer to a setup.
    Held(Held),
    /// The shell's output, `at` the offset of its first byte.
    Output {
        at: u64,
        bytes: Vec<u8>,
    },
    /// The epoch, counted up for this node.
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

/// The node's side of a keeper's socket.
pub struct Reader(OwnedReadHalf, Frames);
/// Its messages, whole: what a call given up on (a timeout) didn't write goes first with the next.
pub struct Writer(OwnedWriteHalf, Vec<u8>);

/// Connects to the keeper of terminal `id` in `dir`, once it's checked that the keeper is this program too:
/// a socket another process put in its place gets nothing.
pub async fn connect(dir: &Path, id: &str) -> std::io::Result<(Reader, Writer)> {
    connect_as(dir, id, peer::Program::here).await
}

/// Connects to the keeper of terminal `id` that a node before this one left (maybe from a file an update has
/// replaced since): on Linux the same user is enough, on macOS as [`connect`].
pub async fn connect_to_adopt(dir: &Path, id: &str) -> std::io::Result<(Reader, Writer)> {
    connect_as(dir, id, peer::Program::to_adopt).await
}

async fn connect_as(
    dir: &Path,
    id: &str,
    keeper: fn() -> Result<peer::Program, String>,
) -> std::io::Result<(Reader, Writer)> {
    let s = tokio::net::UnixStream::connect(socket_path(dir, id)).await?;
    keeper().and_then(|k| k.check(s.as_raw_fd())).map_err(|why| {
        std::io::Error::new(std::io::ErrorKind::PermissionDenied, format!("not this node's keeper: {why}"))
    })?;
    let (r, w) = s.into_split();
    Ok((Reader(r, Frames::default()), Writer(w, Vec::new())))
}

impl Reader {
    /// The next message; None once the keeper's gone (or sent something that isn't one). Safe to cancel
    /// (a `select!`): nothing it's read is lost.
    pub async fn recv(&mut self) -> Option<FromKeeper> {
        match self.1.recv(&mut self.0).await? {
            (OUTPUT, mut bytes) if bytes.len() >= 8 => {
                let rest = bytes.split_off(8);
                let at = u64::from_be_bytes(bytes.try_into().ok()?);
                Some(FromKeeper::Output { at, bytes: rest })
            }
            (EXITED, why) => Some(FromKeeper::Exited(String::from_utf8_lossy(&why).into_owned())),
            (HELD, held) => serde_json::from_slice(&held).ok().map(FromKeeper::Held),
            (EPOCH, n) if n.len() == 4 => Some(FromKeeper::Epoch(u32::from_be_bytes(n.try_into().ok()?))),
            _ => None,
        }
    }
}

impl Writer {
    /// What's queued, all of it. Each write that's done is taken off the queue, so a call given up on
    /// leaves the rest to go first next time, never half a message.
    async fn flush(&mut self) -> std::io::Result<()> {
        while !self.1.is_empty() {
            let n = self.0.write(&self.1).await?;
            if n == 0 {
                return Err(std::io::ErrorKind::WriteZero.into());
            }
            self.1.drain(..n);
        }
        Ok(())
    }

    async fn send(&mut self, kind: u8, payload: &[u8]) -> std::io::Result<()> {
        self.1.extend_from_slice(&message(kind, payload));
        self.flush().await
    }

    /// In messages of [`MAX_PAYLOAD`] at most.
    pub async fn keys(&mut self, bytes: &[u8]) -> std::io::Result<()> {
        for part in bytes.chunks(MAX_PAYLOAD) {
            self.1.extend_from_slice(&message(KEYS, part));
        }
        self.flush().await
    }

    pub async fn resize(&mut self, cols: u16, rows: u16) -> std::io::Result<()> {
        let [c0, c1] = cols.to_be_bytes();
        let [r0, r1] = rows.to_be_bytes();
        self.send(RESIZE, &[c0, c1, r0, r1]).await
    }

    pub async fn hangup(&mut self) -> std::io::Result<()> {
        self.send(HANGUP, &[]).await
    }

    /// Once, to a keeper just started: what it's to hold. It answers with [`FromKeeper::Held`].
    #[allow(dead_code)] // until terminals.rs's resume uses it (ttydirect)
    pub async fn setup(&mut self, held: &Held) -> std::io::Result<()> {
        let json = serde_json::to_vec(held).map_err(std::io::Error::other)?;
        self.send(SETUP, &json).await
    }

    /// The keeper counts the epoch up and answers with [`FromKeeper::Epoch`].
    #[allow(dead_code)] // until terminals.rs's resume asks for it (ttydirect)
    pub async fn next_epoch(&mut self) -> std::io::Result<()> {
        self.send(NEXT_EPOCH, &[]).await
    }

    /// Whether the app may type: what the keeper hands the next node.
    #[allow(dead_code)] // until terminals.rs's resume says it (ttydirect)
    pub async fn keys_on(&mut self, on: bool) -> std::io::Result<()> {
        self.send(KEYS_ON, &[on as u8]).await
    }

    /// The node has the output up to `to`: the keeper needn't keep it.
    #[allow(dead_code)] // until terminals.rs's resume uses it (ttydirect)
    pub async fn ack(&mut self, to: u64) -> std::io::Result<()> {
        self.send(ACK, &to.to_be_bytes()).await
    }
}

/// The terminals whose keepers are in `dir` and answer: their ids. It never connects (that would take the
/// node's place), and removes a socket whose keeper's gone.
pub async fn found(dir: &Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut ids = Vec::new();
    for e in entries.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let Some(id) = name.strip_suffix(".sock") else { continue };
        if check_id(id).is_err() {
            continue;
        }
        if alive(dir, id) {
            ids.push(id.to_string());
        } else {
            let _ = std::fs::remove_file(e.path());
            // and what the node kept beside it (sessions.rs: its bracketed paste)
            let _ = std::fs::remove_file(dir.join(format!("{id}.paste")));
        }
    }
    ids.sort();
    ids
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A short folder of its own (a socket's path is at most 103 bytes on a Mac).
    struct Scratch(PathBuf);

    impl Scratch {
        fn new(tag: &str) -> Scratch {
            let p = std::env::temp_dir().join(format!("tku{}{tag}", std::process::id()));
            let _ = std::fs::remove_dir_all(&p);
            std::fs::create_dir_all(&p).unwrap();
            Scratch(p)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn held(id: &str, kind: &str) -> Held {
        Held {
            id: id.into(),
            kind: kind.into(),
            handle: None,
            target: "/tmp".into(),
            key: "a2V5".into(),
            epoch: 0,
            signer: Some("SHA256:abc".into()),
            plain_keys: false,
            keys: true,
            opened: 1_760_000_000,
        }
    }

    #[tokio::test]
    async fn messages_survive_a_cancelled_recv_and_one_too_long_ends_them() {
        let (a, b) = tokio::net::UnixStream::pair().unwrap();
        let (r, _w) = a.into_split();
        let (_r2, mut w2) = b.into_split();
        let mut reader = Reader(r, Frames::default());
        let mut out = 7u64.to_be_bytes().to_vec();
        out.extend_from_slice(b"hello");
        let m = message(OUTPUT, &out);
        // half a message, a recv given up on, then the rest
        w2.write_all(&m[..6]).await.unwrap();
        assert!(tokio::time::timeout(Duration::from_millis(50), reader.recv()).await.is_err());
        w2.write_all(&m[6..]).await.unwrap();
        w2.write_all(&message(HELD, &serde_json::to_vec(&held("term_1", "shell")).unwrap())).await.unwrap();
        w2.write_all(&message(EPOCH, &3u32.to_be_bytes())).await.unwrap();
        w2.write_all(&message(EXITED, b"the shell exited (0)")).await.unwrap();
        assert_eq!(reader.recv().await, Some(FromKeeper::Output { at: 7, bytes: b"hello".to_vec() }));
        assert_eq!(reader.recv().await, Some(FromKeeper::Held(held("term_1", "shell"))));
        assert_eq!(reader.recv().await, Some(FromKeeper::Epoch(3)));
        assert_eq!(reader.recv().await, Some(FromKeeper::Exited("the shell exited (0)".into())));
        // output without its offset isn't a message
        w2.write_all(&message(OUTPUT, b"abc")).await.unwrap();
        assert_eq!(reader.recv().await, None);
        let mut long = vec![OUTPUT];
        long.extend_from_slice(&((MAX_PAYLOAD + 1) as u32).to_be_bytes());
        w2.write_all(&long).await.unwrap();
        assert_eq!(reader.recv().await, None);
    }

    #[test]
    fn held_never_shows_its_key() {
        let shown = format!("{:?}", FromKeeper::Held(held("term_1", "shell")));
        assert!(!shown.contains("a2V5"), "{shown}");
    }

    #[tokio::test]
    async fn the_writer_sends_whole_messages_even_after_a_call_given_up_on() {
        let (a, b) = tokio::net::UnixStream::pair().unwrap();
        let (_r, w) = a.into_split();
        let (mut r2, _w2) = b.into_split();
        let mut writer = Writer(w, Vec::new());
        // more keys than the socket holds, nobody reading: the call's given up on partway
        let keys = vec![b'k'; 4 * MAX_PAYLOAD + 10];
        assert!(tokio::time::timeout(Duration::from_millis(100), writer.keys(&keys)).await.is_err());
        let reading = tokio::spawn(async move {
            let mut frames = Frames::default();
            let mut got = Vec::new();
            while let Some(m) = frames.recv(&mut r2).await {
                let last = m.0 == ACK;
                got.push(m);
                if last {
                    break;
                }
            }
            got
        });
        writer.resize(132, 43).await.unwrap();
        writer.setup(&held("term_1", "shell")).await.unwrap();
        writer.next_epoch().await.unwrap();
        writer.keys_on(false).await.unwrap();
        writer.hangup().await.unwrap();
        writer.ack(1 << 40).await.unwrap();
        let got = reading.await.unwrap();
        let kinds: Vec<u8> = got.iter().map(|m| m.0).collect();
        assert_eq!(kinds, [KEYS, KEYS, KEYS, KEYS, KEYS, RESIZE, SETUP, NEXT_EPOCH, KEYS_ON, HANGUP, ACK]);
        assert_eq!(got[..5].iter().map(|m| m.1.len()).sum::<usize>(), keys.len());
        assert_eq!(got[5].1, [0, 132, 0, 43]);
        assert!(serde_json::from_slice::<Held>(&got[6].1).unwrap() == held("term_1", "shell"));
        assert_eq!((got[7].1.len(), &got[8].1[..], got[9].1.len()), (0, &[0u8][..], 0));
        assert_eq!(got[10].1, (1u64 << 40).to_be_bytes());
    }

    #[tokio::test]
    async fn found_lists_live_keepers_without_connecting_and_clears_dead_ones() {
        let dir = Scratch::new("found");
        // term_1: a live keeper (its log locked); a connection would take its node's place, so none may come
        let live = UnixListener::bind(socket_path(&dir.0, "term_1")).unwrap();
        let lock = std::fs::File::create(log_path(&dir.0, "term_1")).unwrap();
        assert_eq!(unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) }, 0);
        // term_2: a socket left by a keeper that's gone, its log there but not locked
        drop(UnixListener::bind(socket_path(&dir.0, "term_2")).unwrap());
        std::fs::write(log_path(&dir.0, "term_2"), "pointman term-keep: something\n").unwrap();
        // term_3: no log at all
        drop(UnixListener::bind(socket_path(&dir.0, "term_3")).unwrap());
        assert_eq!(found(&dir.0).await, vec!["term_1".to_string()]);
        assert!(socket_path(&dir.0, "term_1").exists());
        assert!(!socket_path(&dir.0, "term_2").exists() && !socket_path(&dir.0, "term_3").exists());
        assert!(log_path(&dir.0, "term_2").exists(), "a log says why: it stays");
        let accepted = tokio::time::timeout(Duration::from_millis(100), live.accept()).await;
        assert!(accepted.is_err(), "found connected to a keeper");
        // unlocked, not just closed: a child another test is forking shares the lock until it execs
        assert_eq!(unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_UN) }, 0);
        drop(lock);
        assert!(found(&dir.0).await.is_empty());
        assert!(found(&dir.0.join("nothing")).await.is_empty());
    }

    /// This test binary as a keeper, for [`start`]'s tests (a binary crate's unit tests have no `pointman`
    /// to run): a script that runs [`a_keeper_for_start`] alone with `term-keep`'s arguments in
    /// `TERMKEEP_ARGS`. It's a keeper as the node's are, which answers only this program: this test binary.
    fn keeper_exe(dir: &Path) -> PathBuf {
        let exe = dir.join("keeper");
        let me = std::env::current_exe().unwrap();
        let script = format!(
            "#!/bin/sh\nshift\nTERMKEEP_ARGS=\"$(printf '%s\\n' \"$@\")\" exec '{}' termkeep::tests::a_keeper_for_start \
             --exact --nocapture --test-threads 1\n",
            me.display()
        );
        std::fs::write(&exe, script).unwrap();
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
        exe
    }

    #[test]
    fn a_keeper_for_start() {
        let Ok(args) = std::env::var("TERMKEEP_ARGS") else { return };
        let args: Vec<&str> = args.lines().collect();
        let arg = |k: &str| args.iter().position(|a| *a == k).map(|i| args[i + 1].to_string());
        std::process::exit(keep(Spec {
            dir: arg("--dir").unwrap().into(),
            id: arg("--id").unwrap(),
            shell: arg("--shell").map(PathBuf::from),
            command: arg("--command"),
            folder: arg("--folder").unwrap().into(),
            cols: arg("--cols").unwrap().parse().unwrap(),
            rows: arg("--rows").unwrap().parse().unwrap(),
            alone: Duration::from_secs(arg("--alone-secs").unwrap().parse().unwrap()),
            node_exe: arg("--node-exe").unwrap().into(),
        }))
    }

    fn spec(dir: &Path, id: &str, shell: Option<&str>) -> Spec {
        Spec {
            dir: dir.join("t"),
            id: id.into(),
            shell: shell.map(PathBuf::from),
            command: None,
            folder: dir.to_path_buf(),
            cols: 80,
            rows: 24,
            alone: ALONE,
            // this test binary: the keeper's program, and the node's
            node_exe: std::env::current_exe().unwrap(),
        }
    }

    #[test]
    fn a_build_signed_ad_hoc_doesnt_outlive_updates_but_a_debug_one_keeps_terminals() {
        // cargo's builds are signed ad hoc (no team) on a Mac; a debug one keeps its terminals all the same
        #[cfg(target_os = "macos")]
        assert!(!peer::outlives_updates());
        assert_eq!(outlives_updates(), cfg!(debug_assertions) || cfg!(target_os = "linux"));
    }

    /// `TERMKEEP_TEAM_OF=<a binary> cargo test team_of -- --ignored`: the team that signed it, as the node
    /// reads its own (a node installed signed by a team keeps its terminals through updates).
    #[cfg(target_os = "macos")]
    #[test]
    #[ignore]
    fn team_of() {
        use core_foundation::base::TCFType;
        use security_framework::os::macos::code_signing::{Flags, SecStaticCode};
        let path = std::env::var("TERMKEEP_TEAM_OF").expect("TERMKEEP_TEAM_OF");
        let url = core_foundation::url::CFURL::from_path(&path, false).unwrap();
        let code = SecStaticCode::from_path(&url, Flags::NONE).unwrap();
        println!("{path}: team {:?}", peer::team_of(code.as_concrete_TypeRef().cast()));
    }

    /// ttyapp (6653 [7832]): the 05:24 update on 11 Oct dropped term_36, its keeper refused with "the code
    /// on disk does not match what is running". A program (a copy of this test binary, signed ad hoc as cargo
    /// signs it) connects and runs on while an update moves another file in where it runs from: its code no
    /// longer checks against its file, but a node adopting it asks only for its user. (Copies of Apple's own
    /// programs are killed when they start.)
    #[cfg(target_os = "macos")]
    #[test]
    fn a_keeper_whose_file_an_update_replaced_is_still_adopted() {
        use std::os::fd::AsRawFd;
        let dir = Scratch::new("replaced");
        let prog = dir.0.join("prog");
        std::fs::copy(std::env::current_exe().unwrap(), &prog).unwrap();
        let program = peer::Program::of_file(&prog).unwrap();
        let other = peer::Program::of_file(std::path::Path::new("/bin/cat")).unwrap();
        let adopting = peer::Program::to_adopt().unwrap();
        let sock = dir.0.join("s");
        let listener = std::os::unix::net::UnixListener::bind(&sock).unwrap();
        listener.set_nonblocking(true).unwrap();
        let mut child = std::process::Command::new(&prog)
            .args(["--exact", "termkeep::tests::connects_and_waits", "--ignored", "--test-threads=1"])
            .env("TERMKEEP_CONNECT", &sock)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let since = std::time::Instant::now();
        let conn = loop {
            match listener.accept() {
                Ok((conn, _)) => break conn,
                Err(_) if since.elapsed() < Duration::from_secs(20) => std::thread::sleep(Duration::from_millis(20)),
                Err(e) => panic!("the copy didn't connect: {e}"),
            }
        };
        let fd = conn.as_raw_fd();
        assert_eq!(program.check(fd), Ok(()));
        assert!(other.check(fd).is_err(), "another program isn't it");
        assert_eq!(adopting.check(fd), Ok(()));

        // the update: another program's file moved in where it runs from
        let next = dir.0.join("prog.next");
        std::fs::copy("/bin/cat", &next).unwrap();
        std::fs::rename(&next, &prog).unwrap();
        let replaced = program.check(fd).unwrap_err();
        assert!(replaced.contains("does not match what is running"), "as at 05:24: {replaced}");
        assert_eq!(adopting.check(fd), Ok(()), "a node adopting it still takes it");
        let _ = child.kill();
        let _ = child.wait();
    }

    /// The other end in `a_keeper_whose_file_an_update_replaced_is_still_adopted`, in a copy of this binary:
    /// connects to the socket it's given and waits there.
    #[cfg(target_os = "macos")]
    #[test]
    #[ignore]
    fn connects_and_waits() {
        let Ok(sock) = std::env::var("TERMKEEP_CONNECT") else { return };
        let _conn = std::os::unix::net::UnixStream::connect(sock).unwrap();
        std::thread::sleep(Duration::from_secs(60));
    }

    /// The keeper's next message, within 10 s.
    async fn next(reader: &mut Reader) -> Option<FromKeeper> {
        tokio::time::timeout(Duration::from_secs(10), reader.recv()).await.expect("nothing from the keeper in 10 s")
    }

    /// Output until `want` is in it, acked as it comes, or what came in 10 s; and where it got to.
    async fn until(reader: &mut Reader, writer: &mut Writer, want: &str) -> (String, u64) {
        let mut seen = Vec::new();
        let mut to = 0;
        let _ = tokio::time::timeout(Duration::from_secs(10), async {
            while let Some(FromKeeper::Output { at, bytes }) = reader.recv().await {
                seen.extend(&bytes);
                to = at + bytes.len() as u64;
                writer.ack(to).await.unwrap();
                if String::from_utf8_lossy(&seen).contains(want) {
                    break;
                }
            }
        })
        .await;
        (String::from_utf8_lossy(&seen).into_owned(), to)
    }

    #[tokio::test]
    async fn start_then_the_node_sets_it_up_types_moves_the_epoch_and_comes_back() {
        let dir = Scratch::new("start");
        let exe = keeper_exe(&dir.0);
        // `cat` for a shell: what's typed comes back, and no profile is read
        let cat = cat_shell(&dir.0.join("bin"));
        let spec = spec(&dir.0, "term_9", Some(cat.as_str()));
        let terms = spec.dir.clone();
        start(&exe, &spec).await.unwrap();
        assert_eq!(std::fs::metadata(&terms).unwrap().permissions().mode() & 0o777, 0o700);
        let sock = std::fs::symlink_metadata(socket_path(&terms, "term_9")).unwrap();
        assert_eq!(sock.permissions().mode() & 0o777, 0o600);
        assert!(!terms.join("term_9.bind").exists());
        assert_eq!(found(&terms).await, vec!["term_9".to_string()]);
        let err = start(&exe, &spec).await.unwrap_err();
        assert!(err.contains("is taken"), "{err}");

        // this test is the keeper's own program, so it's let in, and the keeper is checked to be one too
        let (mut reader, mut writer) = connect(&terms, "term_9").await.unwrap();
        writer.setup(&held("term_9", "shell")).await.unwrap();
        assert_eq!(next(&mut reader).await, Some(FromKeeper::Held(held("term_9", "shell"))));
        writer.keys(b"ping-1\n").await.unwrap();
        let (seen, _) = until(&mut reader, &mut writer, "ping-1\r\nping-1").await;
        assert!(seen.contains("ping-1\r\nping-1"), "{seen:?}");
        writer.next_epoch().await.unwrap();
        assert_eq!(next(&mut reader).await, Some(FromKeeper::Epoch(1)));
        writer.keys_on(false).await.unwrap();
        drop((reader, writer));

        // the next node gets what it holds: the epoch and keys as they are now
        let (mut reader, mut writer) = connect(&terms, "term_9").await.unwrap();
        let mut now = held("term_9", "shell");
        (now.epoch, now.keys) = (1, false);
        assert_eq!(next(&mut reader).await, Some(FromKeeper::Held(now)));
        writer.hangup().await.unwrap();
        assert_eq!(next(&mut reader).await, None);
        // gone, with its socket and its (empty) log
        for _ in 0..100 {
            if !log_path(&terms, "term_9").exists() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert!(!socket_path(&terms, "term_9").exists());
        assert!(!log_path(&terms, "term_9").exists());
        assert!(found(&terms).await.is_empty());
    }

    thread_local! {
        static FORKS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    }

    extern "C" fn forking() {
        FORKS.with(|f| f.set(f.get() + 1));
    }

    /// How many times this thread has called fork(): `pthread_atfork`'s prepare runs in the thread that forks,
    /// and posix_spawn runs no fork handlers.
    fn forks_here() -> usize {
        static COUNTED: std::sync::Once = std::sync::Once::new();
        // SAFETY: a handler that only counts, in a thread-local
        COUNTED.call_once(|| assert_eq!(unsafe { libc::pthread_atfork(Some(forking), None, None) }, 0));
        FORKS.with(|f| f.get())
    }

    /// The pid at the other end of a keeper's socket.
    fn peer_pid(reader: &Reader) -> libc::pid_t {
        let fd = reader.0.as_ref().as_raw_fd();
        #[cfg(target_os = "macos")]
        {
            let mut pid: libc::pid_t = 0;
            let mut len = std::mem::size_of::<libc::pid_t>() as libc::socklen_t;
            // SAFETY: getsockopt fills at most `len` bytes of `pid`
            let r = unsafe {
                libc::getsockopt(fd, libc::SOL_LOCAL, libc::LOCAL_PEERPID, (&mut pid as *mut libc::pid_t).cast(), &mut len)
            };
            assert_eq!(r, 0, "{}", std::io::Error::last_os_error());
            pid
        }
        #[cfg(target_os = "linux")]
        {
            let mut cred = libc::ucred { pid: 0, uid: 0, gid: 0 };
            let mut len = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
            // SAFETY: getsockopt fills at most `len` bytes of `cred`
            let r = unsafe {
                libc::getsockopt(fd, libc::SOL_SOCKET, libc::SO_PEERCRED, (&mut cred as *mut libc::ucred).cast(), &mut len)
            };
            assert_eq!(r, 0, "{}", std::io::Error::last_os_error());
            cred.pid
        }
    }

    /// Sets the keeper up as a node would, checks it's in a session of its own, then hangs it up.
    async fn alone_then_hung_up(dir: &Path, id: &str) {
        let (mut reader, mut writer) = connect(dir, id).await.unwrap();
        let pid = peer_pid(&reader);
        // SAFETY: getsid takes a pid
        assert_eq!(unsafe { libc::getsid(pid) }, pid, "terminal {id}'s keeper isn't in a session of its own");
        writer.setup(&held(id, "shell")).await.unwrap();
        assert_eq!(next(&mut reader).await, Some(FromKeeper::Held(held(id, "shell"))));
        writer.hangup().await.unwrap();
        assert_eq!(next(&mut reader).await, None);
    }

    #[tokio::test]
    async fn a_keeper_starts_without_a_fork_in_a_session_of_its_own() {
        // fork() from the node, which has many threads, runs libSystem's fork handlers in the child, and one
        // aborted there (_os_once_gate_corruption_abort in _notify_fork_child) while another thread was in a
        // once-init (loupe, thread 9175 [9191]). posix_spawn runs none: std uses it when there's no pre_exec.
        use std::os::unix::process::CommandExt;
        let before = forks_here();
        let mut forked = std::process::Command::new("/bin/sh");
        forked.arg("-c").arg("exit 0");
        // SAFETY: does nothing
        unsafe { forked.pre_exec(|| Ok(())) };
        assert!(forked.status().unwrap().success());
        assert_eq!(forks_here(), before + 1, "a fork is counted");

        let dir = Scratch::new("spawn");
        let exe = keeper_exe(&dir.0);
        let cat = cat_shell(&dir.0.join("bin"));
        let spec = spec(&dir.0, "term_8", Some(cat.as_str()));
        let before = forks_here();
        start(&exe, &spec).await.unwrap();
        assert_eq!(forks_here(), before, "the keeper was started with fork(), not posix_spawn");
        alone_then_hung_up(&spec.dir, "term_8").await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn keepers_start_together_while_other_threads_are_busy() {
        let dir = Scratch::new("many");
        let exe = keeper_exe(&dir.0);
        let cat = cat_shell(&dir.0.join("bin"));
        // other threads in libc the while: the time zone (libnotify's), users, the environment
        let busy = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
        let threads: Vec<_> = (0..4)
            .map(|_| {
                let busy = busy.clone();
                std::thread::spawn(move || {
                    while busy.load(std::sync::atomic::Ordering::Relaxed) {
                        // SAFETY: localtime_r and getpwuid_r fill what they're given
                        unsafe {
                            let now = libc::time(std::ptr::null_mut());
                            let mut tm: libc::tm = std::mem::zeroed();
                            libc::localtime_r(&now, &mut tm);
                            let mut pw: libc::passwd = std::mem::zeroed();
                            let mut buf = [0 as libc::c_char; 1024];
                            let mut out = std::ptr::null_mut();
                            libc::getpwuid_r(libc::getuid(), &mut pw, buf.as_mut_ptr(), buf.len(), &mut out);
                        }
                        let _ = std::env::var_os("HOME");
                    }
                })
            })
            .collect();
        let ids: Vec<String> = (0..8).map(|i| format!("term_{}", 100 + i)).collect();
        let starts: Vec<_> = ids
            .iter()
            .map(|id| {
                let (exe, spec) = (exe.clone(), spec(&dir.0, id, Some(cat.as_str())));
                tokio::spawn(async move { start(&exe, &spec).await })
            })
            .collect();
        let mut failed = Vec::new();
        for (id, s) in ids.iter().zip(starts) {
            if let Err(why) = s.await.unwrap() {
                failed.push(format!("{id}: {why}"));
            }
        }
        busy.store(false, std::sync::atomic::Ordering::Relaxed);
        for t in threads {
            t.join().unwrap();
        }
        assert!(failed.is_empty(), "{failed:?}");
        for id in &ids {
            alone_then_hung_up(&dir.0.join("t"), id).await;
        }
    }

    #[tokio::test]
    async fn start_wont_take_a_socket_name_thats_there() {
        let dir = Scratch::new("taken");
        let exe = keeper_exe(&dir.0);
        let cat = cat_shell(&dir.0.join("bin"));
        let spec = spec(&dir.0, "term_5", Some(cat.as_str()));
        std::fs::create_dir_all(&spec.dir).unwrap();
        // someone's socket where the keeper's would go: nothing of theirs is touched
        let theirs = UnixListener::bind(socket_path(&spec.dir, "term_5")).unwrap();
        let err = start(&exe, &spec).await.unwrap_err();
        assert!(err.contains("is taken"), "{err}");
        assert!(socket_path(&spec.dir, "term_5").exists());
        assert!(tokio::time::timeout(Duration::from_millis(100), theirs.accept()).await.is_err());
    }

    #[tokio::test]
    async fn start_says_why_a_keeper_couldnt_start() {
        let dir = Scratch::new("why");
        let exe = keeper_exe(&dir.0);
        let spec = spec(&dir.0, "term_4", Some(&dir.0.join("no-such-shell").display().to_string()));
        let err = start(&exe, &spec).await.unwrap_err();
        assert!(err.contains("no-such-shell"), "{err}");
        assert!(!socket_path(&spec.dir, "term_4").exists());
        assert!(!spec.dir.join("term_4.bind").exists());
        let bad = Spec { id: "../x".into(), ..spec };
        assert!(start(&exe, &bad).await.unwrap_err().contains("isn't a terminal's id"));
    }

    /// `perl`, as a program that isn't this one, running `script` with the socket's path as its argument.
    fn perl(script: &str, path: &Path) -> Option<std::process::Child> {
        std::process::Command::new("perl")
            .args(["-MIO::Socket::UNIX", "-e", script])
            .arg(path)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .spawn()
            .map_err(|e| eprintln!("no perl to be another program ({e}): skipped"))
            .ok()
    }

    /// A "shell" that's `cat` (whatever folder it's in: nixos has no /bin/cat, and its multicall coreutils
    /// won't take the login name `-cat`): a script that runs it by its full path.
    fn cat_shell(dir: &Path) -> String {
        let path = std::env::var_os("PATH").unwrap_or_default();
        let cat = std::env::split_paths(&path).map(|d| d.join("cat")).find(|c| c.is_file()).expect("a cat on PATH");
        std::fs::create_dir_all(dir).unwrap();
        let script = dir.join("cat.sh");
        std::fs::write(&script, format!("#!/bin/sh\nexec {} \"$@\"\n", cat.display())).unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        script.to_string_lossy().into_owned()
    }

    #[tokio::test]
    async fn another_program_is_refused_and_never_takes_the_nodes_place() {
        let dir = Scratch::new("peer");
        let exe = keeper_exe(&dir.0);
        let cat = cat_shell(&dir.0.join("bin"));
        let spec = spec(&dir.0, "term_6", Some(cat.as_str()));
        start(&exe, &spec).await.unwrap();
        let (mut reader, mut writer) = connect(&spec.dir, "term_6").await.unwrap();
        writer.setup(&held("term_6", "shell")).await.unwrap();
        assert!(matches!(next(&mut reader).await, Some(FromKeeper::Held(_))));
        // another program connects and types: it reads nothing (not even the key), and the shell gets nothing
        let sock = socket_path(&spec.dir, "term_6");
        // SIGPIPE ignored: on Linux the keeper can close it before it writes, which killed it there before its read
        // (irohnix, thread 15619 [16564]: 2 runs in 5 on nixos)
        let script = r#"$SIG{PIPE} = "IGNORE";
            my $s = IO::Socket::UNIX->new(Type => SOCK_STREAM(), Peer => $ARGV[0]) or die;
            my $k = "rm -rf x\n"; print $s pack("CN", 2, length $k) . $k; my $n = sysread($s, my $b, 1 << 16);
            print defined $n ? "read $n\n" : "error $!\n";"#;
        let Some(stranger) = perl(script, &sock) else { return };
        let out = tokio::task::spawn_blocking(move || stranger.wait_with_output().unwrap()).await.unwrap();
        // nothing read: the end of it, or (Linux, as it was closed with what the stranger wrote unread) a reset
        let said = String::from_utf8_lossy(&out.stdout).trim().to_string();
        assert!(said == "read 0" || said.starts_with("error Connection reset"), "{out:?}");
        // the node's still the node
        writer.keys(b"still-here\n").await.unwrap();
        let (seen, _) = until(&mut reader, &mut writer, "still-here\r\nstill-here").await;
        assert!(seen.contains("still-here\r\nstill-here") && !seen.contains("rm -rf"), "{seen:?}");
        let log = std::fs::read_to_string(log_path(&spec.dir, "term_6")).unwrap();
        assert!(log.contains("refused a connection from pid") && log.contains("perl"), "{log}");
        writer.hangup().await.unwrap();
        assert_eq!(next(&mut reader).await, None);
    }

    #[tokio::test]
    async fn connect_wont_talk_to_a_socket_another_program_put_there() {
        let dir = Scratch::new("fake");
        std::fs::create_dir_all(&dir.0).unwrap();
        let sock = socket_path(&dir.0, "term_8");
        let script = r#"my $l = IO::Socket::UNIX->new(Type => SOCK_STREAM(), Local => $ARGV[0], Listen => 1) or die;
            print "up\n"; STDOUT->flush; my $c = $l->accept; my $n = sysread($c, my $b, 1 << 16); print "read $n\n";"#;
        let Some(mut fake) = perl(script, &sock) else { return };
        let mut up = String::new();
        std::io::BufRead::read_line(&mut std::io::BufReader::new(fake.stdout.as_mut().unwrap()), &mut up).unwrap();
        let err = connect(&dir.0, "term_8").await.err().expect("connected to another program's socket");
        assert_eq!(err.kind(), std::io::ErrorKind::PermissionDenied, "{err}");
        let out = tokio::task::spawn_blocking(move || fake.wait_with_output().unwrap()).await.unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "read 0");
    }
}
