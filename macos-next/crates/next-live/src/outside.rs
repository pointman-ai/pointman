//! A terminal opened from here in your own terminal app (VEL-105 step 5b; the Mac app's AttachRelay.swift and its
//! TerminalSession relay, P9, MB-346; docs/dev/panes.md, "Terminals: built in, or your own"; the handoff agreed with
//! pm-cli in thread 5179). The app opens the terminal as always and keeps it on its stream, since core relays a
//! terminal's frames only for the app that opened it. The chosen app runs `pointman attach --socket <path>`
//! (next_board::TerminalApp::launch), and the app relays:
//!
//! 1. A Unix socket in a 0700 folder of its own, the socket 0600. One connection only: from this user (`getpeereid`),
//!    from the process its hello names (LOCAL_PEERPID), and from a process the started app is an ancestor of (anyone
//!    can read the socket's path with `ps`; an agent the node runs doesn't descend from Ghostty). The socket and its
//!    folder go as soon as one is taken.
//! 2. attach says hello, `{"v": 2, "pid", "tty"}`. The app sends one line, `{"v": 2, "terminal", "key", "epoch",
//!    "signed", "seq_up", "cols", "rows", "kind", "machine", "handle"}`, then the node's frames so far, then the rest as
//!    they come. attach's frames (this terminal's `term` and `termCtl` only) go up the stream as they come. attach
//!    holds the key and seals; core and the node don't change.
//! 3. Linked: closing either closes both. The node's `closed` ends attach (its socket shut). attach gone (its window
//!    closed, or it quit) or the pane's Close closes the terminal at the node: sealed after attach's last frame for a
//!    signed one, so the node takes it, then core's own.
//!
//! The key is never on a command line, in the environment or a file: it goes over the socket once. Nothing here logs
//! what a frame holds.

use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::Shutdown;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant};

use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use next_board::terminal_apps::{Outside, TerminalApp};
use next_board::{TermFrame, TermInput, TerminalStream};
use serde_json::{Value, json};
use zeroize::{Zeroize, Zeroizing};

use crate::locks::Mutex;
use crate::terminal;

/// The handoff's version: 2, frames as on the stream's protocol 2 (node/src/cli/attach.rs's VERSION).
const VERSION: u64 = 2;
/// How long the app waits for attach to connect, and for its hello once it has (Swift's).
const WAIT: Duration = Duration::from_secs(30);
const HELLO_WAIT: Duration = Duration::from_secs(5);
/// The node's frames kept for attach until it connects (Swift's).
const MOST_KEPT: usize = 4096;
/// A line from attach over this isn't a frame (attach's own limit).
const MAX_LINE: usize = 4 << 20;
/// A line to attach that can't go for this long: attach went or stopped reading, and the terminal closes.
const WRITE_WAIT: Duration = Duration::from_secs(30);
/// How often the node's frames' thread looks whether the terminal ended without a frame from the node.
const ENDED_CHECK: Duration = Duration::from_secs(1);

/// How a terminal app is started on a socket: the pid attach will descend from, or why not. The Mac's is NSWorkspace's
/// ([`launch`]); tests give their own, which starts no app.
pub type Launcher = Arc<dyn Fn(TerminalApp, &Path) -> Result<i32, String> + Send + Sync>;

/// Tells the board its pane has something new to show (linked, ended, or why it couldn't open): its version goes up.
pub type Changed = Arc<dyn Fn() + Send + Sync>;

/// Settings' pick and how apps start, as the board keeps them.
#[derive(Default)]
pub struct Here {
    /// the settings file's `[terminal] app` word, as the app last handed it over
    pub picked: Mutex<String>,
    /// tests': the apps installed, and how they start; None: macOS's (terminal_apps.rs, [`launch`])
    pub installed: Mutex<Option<Vec<TerminalApp>>>,
    pub launcher: Mutex<Option<Launcher>>,
}

impl Here {
    /// Where a terminal opened now opens: the pick, while it's installed, else Pointman's own pane.
    pub fn app(&self) -> TerminalApp {
        let picked = self.picked.lock().unwrap().clone();
        if TerminalApp::from_id(&picked).is_none_or(|a| a == TerminalApp::Pointman) {
            return TerminalApp::Pointman;
        }
        let installed = self.installed.lock().unwrap().clone().unwrap_or_else(crate::terminal_apps::here);
        TerminalApp::chosen(&picked, &installed)
    }

    pub fn launcher(&self) -> Launcher {
        if let Some(l) = self.launcher.lock().unwrap().clone() {
            return l;
        }
        let mac: Launcher = Arc::new(launch);
        mac
    }
}

/// What a terminal's handoff says besides its key, for attach to title its window ("@velocity's session on mac-m4").
#[derive(Clone, Debug, Default)]
pub struct Titled {
    /// "shell" or "session"
    pub kind: &'static str,
    pub machine: String,
    pub handle: Option<String>,
}

/// One terminal relayed to attach, for its whole life.
pub struct Link {
    id: String,
    app: TerminalApp,
    signed: bool,
    titled: Titled,
    up: terminal::Send,
    changed: Changed,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    /// the terminal's key, until it ends
    key: Option<Zeroizing<[u8; 32]>>,
    /// attach's lines, once it's linked: its writer thread writes them in order (nothing waits on attach while holding
    /// this state), and shuts its socket once this goes
    peer: Option<Sender<Zeroizing<Vec<u8>>>>,
    /// the node's frames until attach connects
    kept: Vec<Value>,
    /// the node has opened it (`opened`, or output)
    opened: bool,
    /// the epoch the node last resumed it in: attach counts its own seq from 0 in it
    epoch: u32,
    /// the last seq attach sent in that epoch
    last_seq: Option<u64>,
    /// the app started: what its window is brought forward by
    pid: Option<i32>,
    /// it ended, with this code
    ended: Option<i32>,
    /// it couldn't open in the app, and why
    failed: Option<String>,
    /// the pane's: told `Closed` when it ends
    view: Option<Sender<TermFrame>>,
}

impl Link {
    /// Relays `id` to attach in `app`: the node's frames from `incoming`, attach's up by `up`, and `changed` each time
    /// its pane has something new to show. The app is started on a socket under `base` on a thread of its own.
    #[allow(clippy::too_many_arguments)]
    pub fn start(
        id: &str,
        key: Zeroizing<[u8; 32]>,
        signed: bool,
        app: TerminalApp,
        titled: Titled,
        incoming: Receiver<Value>,
        up: terminal::Send,
        changed: Changed,
        launcher: Launcher,
        base: PathBuf,
    ) -> Arc<Link> {
        let state = Mutex::new(State { key: Some(key), ..State::default() });
        let link = Arc::new(Link { id: id.into(), app, signed, titled, up, changed, state });
        let l = link.clone();
        // until it ends, by the node's frame or otherwise (a node that never answers keeps neither it nor its key)
        let _ = std::thread::Builder::new().name(format!("live outside {id}")).spawn(move || {
            loop {
                let more = match incoming.recv_timeout(ENDED_CHECK) {
                    Ok(f) => l.from_node(f),
                    Err(RecvTimeoutError::Timeout) => !l.ended(),
                    Err(RecvTimeoutError::Disconnected) => false,
                };
                if !more {
                    return;
                }
            }
        });
        let l = link.clone();
        let _ = std::thread::Builder::new().name(format!("live attach {id}")).spawn(move || connect(&l, &launcher, &base));
        link
    }

    /// What its pane shows.
    pub fn outside(&self) -> Outside {
        let st = self.state.lock().unwrap();
        Outside { app: self.app, linked: st.peer.is_some(), failed: st.failed.clone() }
    }

    /// The pane's stream: nothing but its end (`Closed`) once attach or the node ends it. Typing goes nowhere: it's
    /// typed in the app. One that couldn't open there never ends this way: the pane says why instead.
    pub fn view(&self) -> TerminalStream {
        let (tx, rx) = channel();
        let mut st = self.state.lock().unwrap();
        let failed = st.failed.is_some();
        match st.ended {
            Some(code) if !failed => {
                let _ = tx.send(TermFrame::Closed(code));
            }
            Some(_) => {}
            None => st.view = Some(tx),
        }
        TerminalStream { frames: rx, input: Arc::new(NoInput) }
    }

    /// Brings the app's window forward (the pane's "In Ghostty ↗"): the instance started for it, else the app's first.
    pub fn bring_forward(&self) {
        let pid = self.state.lock().unwrap().pid;
        bring_forward(self.app, pid);
    }

    /// The pane's Close: attach's window goes (its socket shut), and the terminal at its node.
    pub fn close(&self) {
        let mut st = self.state.lock().unwrap();
        if st.ended.is_some() {
            return;
        }
        self.close_node(&st);
        self.end(&mut st, 0);
    }

    /// A frame from the node: to attach, or kept until it connects. False once it has ended.
    fn from_node(&self, f: Value) -> bool {
        let mut guard = self.state.lock().unwrap();
        let st = &mut *guard;
        if st.ended.is_some() {
            return false;
        }
        let ctl = f.get("termCtl");
        if f.get("term").is_some() || ctl.is_some_and(|c| c.get("opened").is_some()) {
            st.opened = true;
        }
        if let Some(epoch) = ctl.and_then(|c| c.get("resumed")).and_then(|r| number(&r["epoch"])).and_then(|e| u32::try_from(e).ok()) {
            // attach moves to it as it reads this, and counts from 0 again
            st.epoch = epoch;
            st.last_seq = None;
        }
        let closed = ctl.and_then(|c| c.get("closed").or_else(|| c.get("close"))).map(|c| c["reason"].as_str().unwrap_or("").to_string());
        if let Some(peer) = &st.peer {
            // on its way: one that doesn't go means attach went, and its writer or reader says so
            if let Ok(line) = serde_json::to_vec(&f) {
                let _ = peer.send(Zeroizing::new(line));
            }
        } else if st.kept.len() < MOST_KEPT {
            st.kept.push(f);
        }
        match closed {
            Some(reason) => {
                self.end(st, terminal::exit_code(&reason));
                false
            }
            None => true,
        }
    }

    /// A line from attach: this terminal's `term` or `termCtl`, up the stream as it came; anything else is dropped.
    fn from_attach(&self, line: &[u8]) {
        let Ok(v) = serde_json::from_slice::<Value>(line) else { return };
        let Some((kind, body)) = this_terminals(&v, &self.id) else { return };
        let mut st = self.state.lock().unwrap();
        if st.ended.is_some() {
            return;
        }
        if kind == "term" {
            st.last_seq = Some(number(&body["seq"]).unwrap_or(0));
        }
        (self.up)(json!({ kind: body.clone() }));
        if kind == "termCtl" && body.get("close").is_some() {
            // closed in the app (Ctrl-] .): attach has told the node itself
            self.end(&mut st, 0);
        }
    }

    /// attach connected: it gets the key line, then what the node sent so far, then the rest as it comes, all in order
    /// by its writer thread.
    fn linked(self: &Arc<Self>, peer: UnixStream) -> Result<(), String> {
        let mut st = self.state.lock().unwrap();
        if st.ended.is_some() {
            return Err("it closed meanwhile".into());
        }
        let Some(key) = &st.key else { return Err("it closed meanwhile".into()) };
        let (lines, rx) = channel();
        let _ = lines.send(self.handoff(key));
        for f in std::mem::take(&mut st.kept) {
            if let Ok(line) = serde_json::to_vec(&f) {
                let _ = lines.send(Zeroizing::new(line));
            }
        }
        let l = self.clone();
        std::thread::Builder::new()
            .name(format!("live attach writes {}", self.id))
            .spawn(move || write_to_attach(&l, peer, rx))
            .map_err(|e| format!("Couldn't start its writer ({e})."))?;
        st.peer = Some(lines);
        drop(st);
        (self.changed)();
        Ok(())
    }

    /// The line attach gets first: the terminal, its key, and where the counts are (the start: what was kept goes after
    /// it, from the node's first frame). The key's text is wiped wherever it was put: its encoding, the JSON's string,
    /// and the line, made big enough up front that it's never moved.
    fn handoff(&self, key: &[u8; 32]) -> Zeroizing<Vec<u8>> {
        let encoded = Zeroizing::new(B64.encode(key));
        let mut line = json!({
            "v": VERSION, "terminal": self.id, "key": encoded.as_str(), "epoch": 0, "signed": self.signed,
            "seq_up": 0, "cols": 120, "rows": 40, "kind": self.titled.kind, "machine": self.titled.machine,
        });
        if let Some(h) = &self.titled.handle {
            line["handle"] = h.clone().into();
        }
        // a character escaped in JSON is at most 6 bytes
        let words = self.id.len() + self.titled.machine.len() + self.titled.handle.as_ref().map_or(0, String::len);
        let mut bytes = Zeroizing::new(Vec::with_capacity(512 + 6 * words));
        let _ = serde_json::to_writer(&mut *bytes, &line);
        if let Value::String(k) = &mut line["key"] {
            k.zeroize();
        }
        bytes
    }

    /// attach went (its window closed, or it quit, or it stopped reading): the terminal closes too.
    fn attach_gone(&self) {
        let mut st = self.state.lock().unwrap();
        if st.ended.is_some() {
            return;
        }
        self.close_node(&st);
        self.end(&mut st, 0);
    }

    /// It couldn't open in the app: the terminal closes at its node, and the pane says why (it isn't told it ended).
    fn failed(&self, why: String) {
        let mut st = self.state.lock().unwrap();
        if st.ended.is_some() {
            return;
        }
        self.close_node(&st);
        st.failed = Some(why);
        st.view = None;
        self.end(&mut st, -1);
    }

    /// The close at its node: sealed after attach's last frame in its epoch for a signed one the node has opened, then
    /// core's own, so it records why (terminal::Writer::close).
    fn close_node(&self, st: &State) {
        let Some(key) = &st.key else { return };
        let seq = st.last_seq.map_or(0, |s| s + 1);
        let mut w = terminal::Writer::new(&self.id, key, st.epoch, seq, self.signed, self.up.clone());
        if st.opened {
            w.opened();
        }
        w.close("app");
    }

    /// It ended: attach's writer writes what's on its way and shuts its socket, the key goes, and the pane is told.
    fn end(&self, st: &mut State, code: i32) {
        st.ended = Some(code);
        st.kept.clear();
        st.peer = None;
        st.key = None;
        if let Some(v) = st.view.take() {
            let _ = v.send(TermFrame::Closed(code));
        }
        (self.changed)();
    }

    fn ended(&self) -> bool {
        self.state.lock().unwrap().ended.is_some()
    }
}

/// Starts the app on a socket, waits for attach, hands it the terminal and passes its frames up until it goes. Anything
/// that fails before attach has it closes the terminal and says why.
fn connect(link: &Arc<Link>, launcher: &Launcher, base: &Path) {
    let run = || -> Result<(), String> {
        let listener = Listener::listen(base)?;
        let pid = launcher(link.app, listener.path())?;
        link.state.lock().unwrap().pid = Some(pid);
        let (_hello, peer, mut reader) = listener.accept(WAIT, Some(pid), &|| link.ended())?;
        link.linked(peer)?;
        while let Ok(Some(line)) = read_line(&mut reader) {
            link.from_attach(&line);
        }
        link.attach_gone();
        Ok(())
    };
    if let Err(why) = run() {
        eprintln!("pointman-next: a terminal in {}: {why}", link.app.name());
        link.failed(format!("Couldn't open it in {}: {why}", link.app.name()));
    }
}

/// attach's writer: its lines in order, until the link lets go of them (it ended) or one can't go within
/// [`WRITE_WAIT`]; then its socket is shut, which ends attach. One that can't go means attach went or stopped reading:
/// the terminal closes, and if attach never had the key line, the pane says why. Nothing waits on it but this thread.
fn write_to_attach(link: &Link, mut socket: UnixStream, lines: Receiver<Zeroizing<Vec<u8>>>) {
    let _ = socket.set_write_timeout(Some(WRITE_WAIT));
    let mut first = true;
    for line in lines {
        if let Err(e) = write_bytes(&mut socket, &line) {
            let _ = socket.shutdown(Shutdown::Both);
            if first {
                link.failed(format!("Couldn't open it in {}: attach went before it had the terminal ({e})", link.app.name()));
            } else {
                link.attach_gone();
            }
            return;
        }
        first = false;
    }
    let _ = socket.shutdown(Shutdown::Both);
}

/// What's typed in its pane goes nowhere: it's typed in the app.
struct NoInput;

impl TermInput for NoInput {
    fn write(&self, _bytes: &[u8]) {}
    fn resize(&self, _cols: u16, _rows: u16) {}
}

/// A frame that's this terminal's `term` or `termCtl` and nothing else: its kind and body.
fn this_terminals<'a>(v: &'a Value, id: &str) -> Option<(&'static str, &'a Value)> {
    let o = v.as_object().filter(|o| o.len() == 1)?;
    if terminal::frame_terminal(v) != Some(id) {
        return None;
    }
    o.get("term").map(|b| ("term", b)).or_else(|| o.get("termCtl").map(|b| ("termCtl", b)))
}

/// A number as the stream's JSON has it: a string for 64 bits, or a number.
fn number(v: &Value) -> Option<u64> {
    v.as_u64().or_else(|| v.as_str()?.parse().ok())
}

fn write_bytes(w: &mut impl Write, line: &[u8]) -> io::Result<()> {
    w.write_all(line)?;
    w.write_all(b"\n")?;
    w.flush()
}

/// One line, without its newline; None at the end. A line over [`MAX_LINE`] is an error.
fn read_line(r: &mut impl BufRead) -> io::Result<Option<Vec<u8>>> {
    let mut line = vec![];
    let n = r.by_ref().take(MAX_LINE as u64 + 1).read_until(b'\n', &mut line)?;
    if n == 0 {
        return Ok(None);
    }
    if line.last() == Some(&b'\n') {
        line.pop();
    } else if line.len() > MAX_LINE {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "a line from attach over 4 MiB"));
    }
    Ok(Some(line))
}

// ---------------------------------------------------------------- the socket

/// What attach says first: who it is (its `tty` too, which nothing here needs).
#[derive(Debug, PartialEq)]
pub struct Hello {
    pub pid: i32,
}

/// attach's first line, `{"v": 2, "pid", "tty"}`; None for anything else (an attach from before speaks 1).
pub fn hello(line: &[u8]) -> Option<Hello> {
    let v: Value = serde_json::from_slice(line).ok()?;
    if v["v"].as_u64() != Some(VERSION) {
        return None;
    }
    let pid = i32::try_from(v["pid"].as_i64()?).ok()?;
    Some(Hello { pid })
}

/// The socket for one attach, in a folder only this user can enter: both go once it's taken, or dropped.
pub struct Listener {
    listener: Option<UnixListener>,
    path: PathBuf,
    folder: PathBuf,
}

impl Listener {
    /// A socket in a new 0700 folder under `base`.
    pub fn listen(base: &Path) -> Result<Listener, String> {
        use rand_core::RngCore;
        use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
        let folder = base.join(format!("pm-{:08x}", rand_core::OsRng.next_u32()));
        std::fs::DirBuilder::new().mode(0o700).create(&folder).map_err(|e| format!("Couldn't make the socket's folder ({e})."))?;
        let path = folder.join("a");
        // a sockaddr_un's path is 104 bytes on macOS, its last a NUL
        if path.as_os_str().len() >= 104 {
            let _ = std::fs::remove_dir(&folder);
            return Err("The socket's path is too long for a Unix socket.".into());
        }
        let listener = match UnixListener::bind(&path) {
            Ok(l) => l,
            Err(e) => {
                let _ = std::fs::remove_dir(&folder);
                return Err(format!("Couldn't listen on the socket ({e})."));
            }
        };
        // the folder keeps everyone else out already; the socket is this user's alone too
        let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
        Ok(Listener { listener: Some(listener), path, folder })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Waits up to `wait` for attach, or until `gone`: one connection, from this user and the process its hello names,
    /// a descendant of `ancestor` when given. The socket and its folder go as soon as one is taken, so nothing else
    /// can connect after.
    pub fn accept(mut self, wait: Duration, ancestor: Option<i32>, gone: &dyn Fn() -> bool) -> Result<(Hello, UnixStream, BufReader<UnixStream>), String> {
        let listener = self.listener.take().ok_or("The socket isn't listening.")?;
        listener.set_nonblocking(true).map_err(|e| format!("The socket can't wait ({e})."))?;
        let until = Instant::now() + wait;
        let stream = loop {
            match listener.accept() {
                Ok((s, _)) => break s,
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                    if gone() {
                        return Err("It closed before your terminal app connected.".into());
                    }
                    if Instant::now() >= until {
                        return Err(format!("Your terminal app didn't connect within {} s.", wait.as_secs()));
                    }
                    std::thread::sleep(Duration::from_millis(50));
                }
                Err(e) => return Err(format!("The connection failed ({e}).")),
            }
        };
        drop(listener);
        self.remove();
        // macOS hands an accepted socket the listener's non-blocking
        stream.set_nonblocking(false).map_err(|e| format!("The connection failed ({e})."))?;
        if !peer::is_me(&stream) {
            return Err("Something that isn't you connected, so it was turned away.".into());
        }
        let pid = peer::pid(&stream);
        if let Some(a) = ancestor
            && !pid.is_some_and(|p| descends(p, a))
        {
            return Err("Something other than your terminal app connected, so it was turned away.".into());
        }
        let _ = stream.set_read_timeout(Some(HELLO_WAIT));
        let mut reader = BufReader::new(stream.try_clone().map_err(|e| format!("The connection failed ({e})."))?);
        let said = read_line(&mut reader).ok().flatten().and_then(|l| hello(&l));
        let Some(h) = said.filter(|h| pid.is_none_or(|p| p == h.pid)) else {
            return Err("pointman attach didn't say hello as expected.".into());
        };
        // the clone is the same socket: no wait for what attach sends from now on
        let _ = stream.set_read_timeout(None);
        Ok((h, stream, reader))
    }

    fn remove(&self) {
        let _ = std::fs::remove_file(&self.path);
        // Terminal's and iTerm2's file removes itself as it starts; one that never ran goes here
        let _ = std::fs::remove_file(self.folder.join("attach.command"));
        let _ = std::fs::remove_dir(&self.folder);
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        self.remove();
    }
}

/// Whether `pid` is `ancestor` or one of its descendants, by its parents (as Swift's `descends`).
pub fn descends(pid: i32, ancestor: i32) -> bool {
    let mut at = pid;
    for _ in 0..64 {
        if at == ancestor {
            return true;
        }
        match peer::parent(at) {
            Some(p) if at > 1 && p != at => at = p,
            _ => return false,
        }
    }
    false
}

#[cfg(target_os = "macos")]
mod peer {
    use std::os::fd::AsRawFd;
    use std::os::unix::net::UnixStream;

    /// The other end is this user (`getpeereid`).
    pub fn is_me(s: &UnixStream) -> bool {
        let (mut uid, mut gid): (libc::uid_t, libc::gid_t) = (0, 0);
        // SAFETY: getpeereid fills the two ids of a connected socket
        unsafe { libc::getpeereid(s.as_raw_fd(), &mut uid, &mut gid) == 0 && uid == libc::getuid() }
    }

    /// The other end's process (LOCAL_PEERPID).
    pub fn pid(s: &UnixStream) -> Option<i32> {
        let mut pid: libc::pid_t = 0;
        let mut len = std::mem::size_of::<libc::pid_t>() as libc::socklen_t;
        // SAFETY: LOCAL_PEERPID writes a pid_t, `len` its size
        let got = unsafe {
            libc::getsockopt(s.as_raw_fd(), libc::SOL_LOCAL, libc::LOCAL_PEERPID, &mut pid as *mut libc::pid_t as *mut libc::c_void, &mut len)
        };
        (got == 0).then_some(pid)
    }

    /// A process's parent, any user's (proc_pidinfo's short BSD info; Swift reads KERN_PROC_PID). The full BSD info is
    /// only your own processes': Terminal, Ghostty and iTerm2 run attach under root's /usr/bin/login.
    pub fn parent(pid: i32) -> Option<i32> {
        // SAFETY: proc_bsdshortinfo is plain data, and proc_pidinfo writes at most its size
        unsafe {
            let mut info: libc::proc_bsdshortinfo = std::mem::zeroed();
            let size = std::mem::size_of::<libc::proc_bsdshortinfo>() as libc::c_int;
            let n = libc::proc_pidinfo(pid, libc::PROC_PIDT_SHORTBSDINFO, 0, &mut info as *mut libc::proc_bsdshortinfo as *mut libc::c_void, size);
            (n == size).then_some(info.pbsi_ppid as i32)
        }
    }
}

/// Elsewhere (Pointman Next is a Mac app): nothing is known of the other end, so nothing is let in.
#[cfg(not(target_os = "macos"))]
mod peer {
    use std::os::unix::net::UnixStream;

    pub fn is_me(_s: &UnixStream) -> bool {
        false
    }

    pub fn pid(_s: &UnixStream) -> Option<i32> {
        None
    }

    pub fn parent(_pid: i32) -> Option<i32> {
        None
    }
}

// ---------------------------------------------------------------- the app

/// Starts `app` on the socket with NSWorkspace, as TerminalApps.swift's `open`: a new instance running attach (Ghostty,
/// WezTerm, kitty), or the app opening a `.command` beside the socket (Terminal, iTerm2). Its pid, or why not.
#[cfg(target_os = "macos")]
pub fn launch(app: TerminalApp, socket: &Path) -> Result<i32, String> {
    use block2::RcBlock;
    use next_board::terminal_apps::Launch;
    use objc2_app_kit::{NSRunningApplication, NSWorkspace, NSWorkspaceOpenConfiguration};
    use objc2_foundation::{NSArray, NSError, NSString, NSURL};
    let not_here = || format!("{} isn't installed on this Mac.", app.name());
    let (Some(bundle), Some(how)) = (app.bundle_id(), app.launch(&socket.to_string_lossy())) else { return Err(not_here()) };
    let ws = NSWorkspace::sharedWorkspace();
    let url = ws.URLForApplicationWithBundleIdentifier(&NSString::from_str(bundle)).ok_or_else(not_here)?;
    let config = NSWorkspaceOpenConfiguration::configuration();
    config.setActivates(true);
    let (tx, rx) = channel::<Result<i32, String>>();
    let done = RcBlock::new(move |running: *mut NSRunningApplication, error: *mut NSError| {
        // SAFETY: AppKit hands a running app or an error, each good for the call
        let got = match unsafe { running.as_ref() } {
            Some(r) => Ok(r.processIdentifier()),
            None => Err(unsafe { error.as_ref() }.map(|e| e.localizedDescription().to_string()).unwrap_or_else(|| "it didn't start".into())),
        };
        let _ = tx.send(got);
    });
    match how {
        Launch::Arguments(args) => {
            let args: Vec<_> = args.iter().map(|a| NSString::from_str(a)).collect();
            config.setArguments(&NSArray::from_retained_slice(&args));
            config.setCreatesNewApplicationInstance(true);
            ws.openApplicationAtURL_configuration_completionHandler(&url, &config, Some(&*done));
        }
        Launch::CommandFile(script) => {
            use std::os::unix::fs::PermissionsExt;
            let file = socket.with_file_name("attach.command");
            std::fs::write(&file, script).map_err(|e| format!("Couldn't write attach's file ({e})."))?;
            let _ = std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o700));
            let f = NSURL::fileURLWithPath(&NSString::from_str(&file.to_string_lossy()));
            ws.openURLs_withApplicationAtURL_configuration_completionHandler(&NSArray::from_retained_slice(&[f]), &url, &config, Some(&*done));
        }
    }
    match rx.recv_timeout(WAIT) {
        Ok(Ok(pid)) => Ok(pid),
        Ok(Err(why)) => Err(format!("{} didn't open: {why}", app.name())),
        Err(_) => Err(format!("{} didn't open.", app.name())),
    }
}

#[cfg(not(target_os = "macos"))]
pub fn launch(app: TerminalApp, _socket: &Path) -> Result<i32, String> {
    Err(format!("{} isn't on this computer.", app.name()))
}

/// Brings the app forward: the instance started for the terminal, else the app's first.
#[cfg(target_os = "macos")]
fn bring_forward(app: TerminalApp, pid: Option<i32>) {
    use objc2_app_kit::{NSApplicationActivationOptions, NSRunningApplication};
    use objc2_foundation::NSString;
    let running = pid.and_then(NSRunningApplication::runningApplicationWithProcessIdentifier).or_else(|| {
        app.bundle_id().and_then(|b| NSRunningApplication::runningApplicationsWithBundleIdentifier(&NSString::from_str(b)).firstObject())
    });
    if let Some(r) = running {
        let _ = r.activateWithOptions(NSApplicationActivationOptions::ActivateAllWindows);
    }
}

#[cfg(not(target_os = "macos"))]
fn bring_forward(_app: TerminalApp, _pid: Option<i32>) {}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    //! The relay with a stand-in for the app and for attach: a launcher that starts nothing, and this process
    //! connecting to the socket as attach would. No app opens, and no real `pointman attach` runs.
    use super::*;
    use crate::terminal::{Sealer, TO_NODE, epoch_key};
    use std::sync::atomic::{AtomicUsize, Ordering};

    const KEY: [u8; 32] = [7; 32];

    fn write_line(w: &mut impl Write, f: &Value) -> io::Result<()> {
        write_bytes(w, &serde_json::to_vec(f)?)
    }

    fn until(what: &str, f: impl Fn() -> bool) {
        let end = Instant::now() + Duration::from_secs(5);
        while !f() {
            assert!(Instant::now() < end, "waited for {what}");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// A relay for term_7, signed, in Ghostty; what went up; where the node's frames go in; and how often its pane was
    /// told to draw again.
    fn relay(launcher: Launcher) -> (Arc<Link>, Arc<std::sync::Mutex<Vec<Value>>>, Sender<Value>, Arc<AtomicUsize>) {
        let sent = Arc::new(std::sync::Mutex::new(vec![]));
        let s = sent.clone();
        let up: terminal::Send = Arc::new(move |f: Value| s.lock().unwrap().push(f));
        let told = Arc::new(AtomicUsize::new(0));
        let t = told.clone();
        let changed: Changed = Arc::new(move || {
            t.fetch_add(1, Ordering::SeqCst);
        });
        let (tx, rx) = channel();
        let titled = Titled { kind: "shell", machine: "mac-m4".into(), handle: None };
        let link = Link::start("term_7", Zeroizing::new(KEY), true, TerminalApp::Ghostty, titled, rx, up, changed, launcher, std::env::temp_dir());
        (link, sent, tx, told)
    }

    /// Stands in for the app: attach (this process) connects to the socket it's given and says hello; the socket's
    /// other end comes back on `attach`. Its pid is this process's own, so attach descends from it.
    fn app_running_attach(attach: Sender<(UnixStream, BufReader<UnixStream>)>) -> Launcher {
        let attach = std::sync::Mutex::new(attach);
        Arc::new(move |app: TerminalApp, socket: &Path| -> Result<i32, String> {
            assert_eq!(app, TerminalApp::Ghostty);
            let mut s = UnixStream::connect(socket).unwrap();
            // a read that never comes fails the test rather than hanging it (the clone is the same socket)
            s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
            write_line(&mut s, &json!({"v": 2, "pid": std::process::id(), "tty": "/dev/ttys009"})).unwrap();
            let r = BufReader::new(s.try_clone().unwrap());
            attach.lock().unwrap().send((s, r)).unwrap();
            Ok(std::process::id() as i32)
        })
    }

    fn line(r: &mut BufReader<UnixStream>) -> Value {
        serde_json::from_slice(&read_line(r).unwrap().unwrap()).unwrap()
    }

    #[test]
    fn hello_is_attachs_first_line_in_version_2() {
        assert_eq!(hello(br#"{"v": 2, "pid": 41, "tty": "/dev/ttys009"}"#), Some(Hello { pid: 41 }));
        assert_eq!(hello(br#"{"v": 1, "pid": 41}"#), None, "an attach from before");
        assert_eq!(hello(b"hello"), None);
        let me = std::process::id() as i32;
        assert!(descends(me, me));
        assert!(descends(me, 1), "everything descends from launchd");
        assert!(!descends(me, 999_999));
        assert!(peer::parent(me).is_some());
        // root's processes too (Terminal's /usr/bin/login, which attach runs under): launchd's parent is the kernel
        assert_eq!(peer::parent(1), Some(0), "read as any user's");
    }

    #[test]
    fn attach_gets_the_key_line_then_the_nodes_frames_and_its_own_go_up() {
        let (tx, rx) = channel();
        let (link, sent, node, told) = relay(app_running_attach(tx));
        // the node answers before attach is there: kept for it
        node.send(json!({"termCtl": {"terminal": {"id": "term_7"}, "opened": {"cols": 120, "rows": 40}}})).unwrap();
        let (mut s, mut r) = rx.recv_timeout(Duration::from_secs(5)).unwrap();
        let first = line(&mut r);
        assert_eq!((first["v"].as_u64(), first["terminal"].as_str(), first["signed"].as_bool()), (Some(2), Some("term_7"), Some(true)));
        assert_eq!((first["epoch"].as_u64(), first["seq_up"].as_u64(), first["kind"].as_str(), first["machine"].as_str()), (Some(0), Some(0), Some("shell"), Some("mac-m4")));
        assert_eq!(B64.decode(first["key"].as_str().unwrap()).unwrap(), KEY);
        assert_eq!(line(&mut r)["termCtl"]["opened"]["cols"], 120, "what was kept, after the key line");
        until("linked", || link.outside().linked);
        assert_eq!(link.outside(), Outside { app: TerminalApp::Ghostty, linked: true, failed: None });
        until("its pane told it's linked", || told.load(Ordering::SeqCst) == 1);
        // live: the node's to attach, attach's up the stream; another terminal's or anything else, dropped
        node.send(json!({"term": {"terminal": {"id": "term_7"}, "data": "AAAA"}})).unwrap();
        assert_eq!(line(&mut r)["term"]["data"], "AAAA");
        write_line(&mut s, &json!({"term": {"terminal": {"id": "term_7"}, "seq": "2", "data": "BBBB"}})).unwrap();
        write_line(&mut s, &json!({"term": {"terminal": {"id": "term_8"}, "data": "CCCC"}})).unwrap();
        write_line(&mut s, &json!({"pane": {"id": "pane_1"}})).unwrap();
        until("attach's frame", || !sent.lock().unwrap().is_empty());
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(*sent.lock().unwrap(), [json!({"term": {"terminal": {"id": "term_7"}, "seq": "2", "data": "BBBB"}})]);
        // attach goes (its window closed): the terminal closes at its node, sealed after attach's last frame, then core's
        let view = link.view();
        drop((s, r));
        until("closed", || sent.lock().unwrap().len() == 3);
        let up = sent.lock().unwrap().clone();
        assert_eq!(up[1]["term"]["seq"], "3");
        let plain = Sealer::new(&epoch_key(&KEY, 0)).open(TO_NODE, 3, up[1]["term"]["data"].as_str().unwrap()).unwrap();
        assert_eq!(plain[0], 0x01, "a control");
        assert_eq!(serde_json::from_slice::<Value>(&plain[1..]).unwrap(), json!({"op": "close", "reason": "app"}));
        assert_eq!(up[2], json!({"termCtl": {"terminal": {"id": "term_7"}, "close": {"reason": "app"}}}));
        assert_eq!(view.frames.recv_timeout(Duration::from_secs(5)).unwrap(), TermFrame::Closed(0), "its pane ends");
        assert!(!link.outside().linked);
        until("its pane told it ended", || told.load(Ordering::SeqCst) == 2);
    }

    #[test]
    fn the_nodes_closed_ends_attach_and_the_panes_close_ends_both() {
        // the node closes it: attach's socket is shut, nothing goes up
        let (tx, rx) = channel();
        let (link, sent, node, _) = relay(app_running_attach(tx));
        let (_s, mut r) = rx.recv_timeout(Duration::from_secs(5)).unwrap();
        line(&mut r);
        until("linked", || link.outside().linked);
        let view = link.view();
        node.send(json!({"termCtl": {"terminal": {"id": "term_7"}, "closed": {"reason": "the shell exited (3)"}}})).unwrap();
        assert_eq!(line(&mut r)["termCtl"]["closed"]["reason"], "the shell exited (3)", "attach hears why");
        assert_eq!(read_line(&mut r).unwrap(), None, "then its socket ends");
        assert_eq!(view.frames.recv_timeout(Duration::from_secs(5)).unwrap(), TermFrame::Closed(3));
        assert!(sent.lock().unwrap().is_empty());

        // the pane's Close: attach's socket ends, and the node is told; nothing was opened, so nothing's sealed
        let (tx, rx) = channel();
        let (link, sent, _node, _) = relay(app_running_attach(tx));
        let (_s, mut r) = rx.recv_timeout(Duration::from_secs(5)).unwrap();
        line(&mut r);
        until("linked", || link.outside().linked);
        link.close();
        assert_eq!(read_line(&mut r).unwrap(), None);
        assert_eq!(*sent.lock().unwrap(), [json!({"termCtl": {"terminal": {"id": "term_7"}, "close": {"reason": "app"}}})]);
        link.close();
        assert_eq!(sent.lock().unwrap().len(), 1, "once");
    }

    #[test]
    fn an_app_that_doesnt_open_or_something_else_connecting_closes_it_and_says_why() {
        let (link, sent, _node, told) = relay(Arc::new(|_: TerminalApp, _: &Path| -> Result<i32, String> { Err("Ghostty isn't installed on this Mac.".into()) }));
        until("why", || link.outside().failed.is_some());
        until("its pane told why", || told.load(Ordering::SeqCst) == 1);
        assert_eq!(link.outside().failed.as_deref(), Some("Couldn't open it in Ghostty: Ghostty isn't installed on this Mac."));
        assert_eq!(*sent.lock().unwrap(), [json!({"termCtl": {"terminal": {"id": "term_7"}, "close": {"reason": "app"}}})]);
        let view = link.view();
        assert!(view.frames.recv_timeout(Duration::from_millis(200)).is_err(), "no end for the pane: it says why instead");

        // something that doesn't descend from the app it started connects first: turned away, and the socket's gone
        let path = Arc::new(std::sync::Mutex::new(PathBuf::new()));
        let p = path.clone();
        let (link, _sent, _node, _) = relay(Arc::new(move |_: TerminalApp, socket: &Path| -> Result<i32, String> {
            *p.lock().unwrap() = socket.to_path_buf();
            let mut s = UnixStream::connect(socket).unwrap();
            write_line(&mut s, &json!({"v": 2, "pid": std::process::id()})).unwrap();
            std::mem::forget(s);
            Ok(999_999)
        }));
        until("why", || link.outside().failed.is_some());
        assert!(link.outside().failed.unwrap().ends_with("Something other than your terminal app connected, so it was turned away."));
        let socket = path.lock().unwrap().clone();
        assert!(!socket.exists() && !socket.parent().unwrap().exists(), "the socket and its folder are gone");
    }

    #[test]
    fn attach_that_stops_reading_never_holds_up_its_pane_or_close() {
        let (tx, rx) = channel();
        let (link, sent, node, _) = relay(app_running_attach(tx));
        let (_s, mut r) = rx.recv_timeout(Duration::from_secs(5)).unwrap();
        line(&mut r);
        until("linked", || link.outside().linked);
        // attach reads nothing more: far more than its socket holds comes its way
        let data = "A".repeat(64 << 10);
        for _ in 0..64 {
            node.send(json!({"term": {"terminal": {"id": "term_7"}, "data": data}})).unwrap();
        }
        std::thread::sleep(Duration::from_millis(300));
        // the pane reads where it is and closes it, on a thread of its own: one that waits on attach fails, not hangs
        let (done, answer) = channel();
        let l = link.clone();
        std::thread::spawn(move || {
            let linked = l.outside().linked;
            l.close();
            let _ = done.send(linked);
        });
        assert_eq!(answer.recv_timeout(Duration::from_secs(5)), Ok(true), "neither waited on attach");
        assert_eq!(sent.lock().unwrap().last(), Some(&json!({"termCtl": {"terminal": {"id": "term_7"}, "close": {"reason": "app"}}})));
        assert!(!link.outside().linked);
    }
}
