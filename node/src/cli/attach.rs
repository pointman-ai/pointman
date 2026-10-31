//! `pointman attach` (P9, MB-346; docs/dev/panes.md, "Terminals: built in, or your own"; the handoff
//! agreed in thread 5179 [5194], [5206], [5215]): a terminal the Pointman app opened, in your own terminal
//! app. The app keeps the terminal on its stream, since core relays a terminal's frames only for the app
//! that opened it, and passes them to and from here over a socket it made for this one attach:
//!
//! 1. attach connects and says hello: `{"v": 2, "pid", "tty"}` (and `"ticket"`, from
//!    `$POINTMAN_ATTACH_TICKET`, when it's `--port` on 127.0.0.1 rather than a socket).
//! 2. The app checks it's this user and this process, deletes the socket, and sends one line:
//!    `{"v": 2, "terminal", "key", "epoch", "signed", "seq_up", "cols", "rows"}` (and `kind`, `machine`,
//!    `handle` when it has them). Version 2 is the stream's protocol 2 (TYPES-12): 1 had today's frames.
//! 3. From then on, terminal frames both ways, one a line, exactly as on the stream: stream.proto's Frame in
//!    the standard JSON, a TermFrame or a TermCtlFrame (`{"term": …}`, `{"termCtl": …}`), which the app
//!    forwards unchanged. attach builds and reads today's `term` and `term_ctl` objects and frames.rs turns
//!    them into Frames and back at the line, as stream.rs does. Sealing is here (terminals.rs's:
//!    ChaCha20-Poly1305 under the key, the nonce the direction and the seq), so core and the node don't
//!    change; a signed terminal's sealed controls are JSON inside the ciphertext, never a frame.
//!
//! Resume (docs/dev/terminals.md, "Resume"): while the node is away (`term_ctl away`) what's typed waits;
//! on `term_ctl resumed {epoch}` both ways switch to that epoch's key and count from 0 again, and for 10 s a
//! frame still sealed under the old one is dropped rather than closing the terminal. The app keeps the
//! direct paths and their acks, so attach only ever sees the node's frames in order.
//!
//! What's typed goes to the node raw, but for `Ctrl-]`, which starts one of attach's own: `.` closes,
//! `k` takes (or gives back) a session's keys, `Ctrl-]` again types one. Nothing goes up before the node
//! has said `opened`: a frame it hasn't the terminal for is dropped, and the next one's seq would be wrong.
//! The key is never on a command line, in the environment or a file, and nothing it opens is logged.

use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Context, Result};
use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use clap::Args;
use serde_json::{json, Map, Value};
use zeroize::Zeroize;

use crate::frames;
use crate::terminals::{epoch_key, Sealer, TO_APP, TO_NODE};

#[derive(Args)]
#[command(
    after_help = "The Pointman app runs this in your terminal app, when Settings › Terminals › Open terminals in \
                        names one: there's nothing to type. In it, Ctrl-] then . closes the terminal, Ctrl-] then k \
                        takes a session's keys (or gives them back), and Ctrl-] twice types one."
)]
pub struct AttachArgs {
    /// The app's socket for this terminal (it goes once attach connects)
    #[arg(long, value_name = "PATH", required_unless_present = "port", conflicts_with = "port")]
    pub socket: Option<PathBuf>,
    /// The app's port on 127.0.0.1, where it can't offer a socket; the ticket is in $POINTMAN_ATTACH_TICKET
    #[arg(long)]
    pub port: Option<u16>,
}

/// A signed terminal's frames start with what they carry: keystrokes, or a control as JSON.
pub const KEYS_TAG: u8 = 0x00;
pub const CONTROL_TAG: u8 = 0x01;
/// Ctrl-], before one of attach's own keys.
const ESCAPE: u8 = 0x1d;
/// An empty frame this often says attach is still there (the node closes a terminal 15 minutes idle).
const BEAT: Duration = Duration::from_secs(300);
/// The most one frame carries from here (the node takes up to 64 KiB).
const CHUNK: usize = 16 * 1024;
/// What waits to be typed until the node has opened the terminal.
const MAX_QUEUED: usize = 64 * 1024;
/// A line from the app longer than this isn't a frame (the stream's own limit is 1 MiB).
const MAX_LINE: usize = 4 << 20;
/// The handoff's version: 2, frames as on the stream's protocol 2.
const VERSION: u32 = 2;
/// How long after a resume a frame sealed under the epoch before is dropped rather than closing.
const OLD_EPOCH_GRACE: Duration = Duration::from_secs(10);

/// The app's key line. (No Debug: it holds the key.)
pub struct Handoff {
    pub terminal: String,
    /// the terminal's own key (epoch 0's)
    pub key: [u8; 32],
    /// the epoch the terminal is in when attach starts (0 until its node has resumed it)
    pub epoch: u32,
    pub signed: bool,
    pub seq_up: u64,
    /// `shell` or `session` (a shell, when the app doesn't say)
    pub kind: String,
    pub machine: Option<String>,
    pub handle: Option<String>,
}

impl Drop for Handoff {
    fn drop(&mut self) {
        self.key.zeroize();
    }
}

pub fn handoff(line: &[u8]) -> Result<Handoff> {
    let v: Value = serde_json::from_slice(line).context("the app's first line isn't JSON")?;
    if v["v"] != VERSION {
        let update = if v["v"].as_u64().is_some_and(|n| n > u64::from(VERSION)) {
            "pointman upgrade"
        } else {
            "update the Pointman app"
        };
        bail!("the app speaks version {} of the handoff, and this pointman speaks {VERSION}: {update}", v["v"]);
    }
    let terminal = v["terminal"].as_str().filter(|t| !t.is_empty()).ok_or_else(|| anyhow!("no terminal"))?;
    let mut raw = B64.decode(v["key"].as_str().unwrap_or_default()).unwrap_or_default();
    let key: Result<[u8; 32], _> = raw.as_slice().try_into();
    raw.zeroize();
    let key = key.map_err(|_| anyhow!("the terminal's key isn't 32 bytes"))?;
    let text = |k: &str| v[k].as_str().filter(|s| !s.is_empty()).map(str::to_string);
    Ok(Handoff {
        terminal: terminal.to_string(),
        key,
        epoch: v["epoch"].as_u64().and_then(|e| u32::try_from(e).ok()).unwrap_or(0),
        signed: v["signed"].as_bool().unwrap_or(false),
        seq_up: v["seq_up"].as_u64().unwrap_or(0),
        kind: text("kind").unwrap_or_else(|| "shell".into()),
        machine: text("machine"),
        handle: text("handle"),
    })
}

/// attach's side of the frames: sealed in order, one seq each, tagged when the terminal is signed.
pub struct Up<W: Write> {
    out: W,
    key: zeroize::Zeroizing<[u8; 32]>,
    sealer: Sealer,
    id: String,
    seq: u64,
    signed: bool,
}

impl<W: Write> Up<W> {
    pub fn new(out: W, h: &Handoff) -> Self {
        let sealer = Sealer::new(&zeroize::Zeroizing::new(epoch_key(&h.key, h.epoch)));
        Up { out, key: zeroize::Zeroizing::new(h.key), sealer, id: h.terminal.clone(), seq: h.seq_up, signed: h.signed }
    }

    /// The node resumed the terminal: from now on, `epoch`'s key, counting from 0.
    pub fn resume(&mut self, epoch: u32) {
        self.sealer = Sealer::new(&zeroize::Zeroizing::new(epoch_key(&self.key, epoch)));
        self.seq = 0;
    }

    /// One of today's frames, as the line the app passes on: its Frame.
    fn line(&mut self, v: &Value) -> io::Result<()> {
        let f = frames::typed(v).ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "not a terminal's frame"))?;
        let mut bytes = serde_json::to_vec(&f)?;
        bytes.push(b'\n');
        self.out.write_all(&bytes)?;
        self.out.flush()
    }

    fn frame(&mut self, plain: &[u8]) -> io::Result<()> {
        let data = self.sealer.seal(TO_NODE, self.seq, plain);
        let f = json!({"t": "term", "id": self.id, "seq": self.seq, "data": data});
        self.seq += 1;
        self.line(&f)
    }

    /// What's typed, in frames of at most [`CHUNK`].
    pub fn keys(&mut self, bytes: &[u8]) -> io::Result<()> {
        for part in bytes.chunks(CHUNK) {
            if self.signed {
                let mut b = Vec::with_capacity(part.len() + 1);
                b.push(KEYS_TAG);
                b.extend_from_slice(part);
                self.frame(&b)?;
            } else {
                self.frame(part)?;
            }
        }
        Ok(())
    }

    /// The keepalive: an empty frame, untagged either way.
    pub fn beat(&mut self) -> io::Result<()> {
        self.frame(&[])
    }

    /// `resize`, `keys` or `close`: sealed in a frame for a signed terminal, where core can't forge it,
    /// else as core relays it.
    pub fn control(&mut self, op: &str, fields: Value) -> io::Result<()> {
        let mut m = match fields {
            Value::Object(m) => m,
            _ => Map::new(),
        };
        m.insert("op".into(), op.into());
        if self.signed {
            let mut b = vec![CONTROL_TAG];
            b.extend(serde_json::to_vec(&Value::Object(m))?);
            return self.frame(&b);
        }
        m.insert("t".into(), "term_ctl".into());
        m.insert("id".into(), self.id.clone().into());
        self.line(&Value::Object(m))
    }

    /// Closing: the node's (sealed, when signed), then core's own, so it records why.
    pub fn close(&mut self, reason: &str) -> io::Result<()> {
        if self.signed {
            self.control("close", json!({"reason": reason}))?;
        }
        self.line(&json!({"t": "term_ctl", "id": self.id, "op": "close", "reason": reason}))
    }
}

/// What the node's side says, read from the app's lines.
#[derive(Debug, PartialEq)]
pub enum Down {
    /// output, opened, to go to the screen
    Output(Vec<u8>),
    Opened {
        cols: Option<u64>,
        rows: Option<u64>,
    },
    Closed(String),
    /// its node went: the terminal waits for it (`term_ctl away`)
    Away,
    /// its node came back and took the terminal up again, in this epoch
    Resumed(u32),
    /// a frame out of turn, or one that doesn't open: someone else's, so the terminal closes
    Broken(String),
    Other,
}

/// The node's frames, as the app passes them on: each opened in turn, from seq 0.
pub struct Reader {
    key: zeroize::Zeroizing<[u8; 32]>,
    epoch: u32,
    sealer: Sealer,
    /// the epoch before the last resume's sealer, until when its stragglers are dropped
    old: Option<(Sealer, Instant)>,
    id: String,
    next: u64,
}

impl Reader {
    pub fn new(h: &Handoff) -> Self {
        let sealer = Sealer::new(&zeroize::Zeroizing::new(epoch_key(&h.key, h.epoch)));
        Reader {
            key: zeroize::Zeroizing::new(h.key),
            epoch: h.epoch,
            sealer,
            old: None,
            id: h.terminal.clone(),
            next: 0,
        }
    }

    pub fn take(&mut self, line: &[u8]) -> Down {
        self.take_at(line, Instant::now())
    }

    /// A frame sealed under the epoch before the last resume, within [`OLD_EPOCH_GRACE`] of it.
    fn straggler(&self, seq: u64, data: &str, now: Instant) -> bool {
        self.old.as_ref().is_some_and(|(s, until)| now < *until && s.open(TO_APP, seq, data).is_some())
    }

    pub fn take_at(&mut self, line: &[u8], now: Instant) -> Down {
        // a Frame, read as today's object
        let read = std::str::from_utf8(line).ok().and_then(|l| frames::read(l).ok());
        let Some(f) = read.as_ref().and_then(frames::today) else { return Down::Other };
        if f["id"] != self.id.as_str() {
            return Down::Other;
        }
        let field = |k: &str| f[k].clone();
        match f["t"].as_str() {
            Some("term") => {
                let (Some(seq), Some(data)) = (f["seq"].as_u64(), f["data"].as_str()) else {
                    return Down::Broken("a frame from the node without its seq".into());
                };
                let opened = (seq == self.next).then(|| self.sealer.open(TO_APP, seq, data)).flatten();
                match opened {
                    Some(bytes) => {
                        self.next += 1;
                        Down::Output(bytes)
                    }
                    // still in flight from before the resume: not this epoch's, and not a reason to close
                    None if self.straggler(seq, data, now) => Down::Other,
                    None if seq != self.next => Down::Broken(format!(
                        "the node's frame {seq} came when {} was due: some of what it sent went missing",
                        self.next
                    )),
                    None => Down::Broken("a frame from the node didn't open with this terminal's key".into()),
                }
            }
            Some("term_ctl") => match f["op"].as_str() {
                Some("opened") => Down::Opened { cols: field("cols").as_u64(), rows: field("rows").as_u64() },
                Some("closed" | "close") => {
                    Down::Closed(field("reason").as_str().filter(|r| !r.is_empty()).unwrap_or("closed").to_string())
                }
                Some("away") => Down::Away,
                Some("resumed") => match field("epoch").as_u64().and_then(|e| u32::try_from(e).ok()) {
                    Some(epoch) if epoch > self.epoch => {
                        let new = Sealer::new(&zeroize::Zeroizing::new(epoch_key(&self.key, epoch)));
                        let old = std::mem::replace(&mut self.sealer, new);
                        self.old = Some((old, now + OLD_EPOCH_GRACE));
                        self.epoch = epoch;
                        self.next = 0;
                        Down::Resumed(epoch)
                    }
                    _ => Down::Other,
                },
                _ => Down::Other,
            },
            _ => Down::Other,
        }
    }
}

/// Typed bytes through Ctrl-]: what goes to the node, and attach's own keys.
#[derive(Debug, PartialEq)]
pub enum Typed {
    Keys(Vec<u8>),
    Close,
    ToggleKeys,
    Help,
}

#[derive(Default)]
pub struct Escapes {
    pending: bool,
}

impl Escapes {
    pub fn feed(&mut self, bytes: &[u8]) -> Vec<Typed> {
        let mut out = vec![];
        let mut keys = vec![];
        let flush = |keys: &mut Vec<u8>, out: &mut Vec<Typed>| {
            if !keys.is_empty() {
                out.push(Typed::Keys(std::mem::take(keys)));
            }
        };
        for &b in bytes {
            if self.pending {
                self.pending = false;
                match b {
                    ESCAPE => keys.push(ESCAPE),
                    b'.' => {
                        flush(&mut keys, &mut out);
                        out.push(Typed::Close);
                    }
                    b'k' | b'K' => {
                        flush(&mut keys, &mut out);
                        out.push(Typed::ToggleKeys);
                    }
                    _ => {
                        flush(&mut keys, &mut out);
                        out.push(Typed::Help);
                    }
                }
            } else if b == ESCAPE {
                self.pending = true;
            } else {
                keys.push(b);
            }
        }
        flush(&mut keys, &mut out);
        out
    }
}

// ------------------------------------------------------------------------------- the terminal here

static WINCH: AtomicBool = AtomicBool::new(false);
static QUIT: AtomicBool = AtomicBool::new(false);

extern "C" fn on_winch(_: libc::c_int) {
    WINCH.store(true, Ordering::Relaxed);
}

extern "C" fn on_quit(_: libc::c_int) {
    QUIT.store(true, Ordering::Relaxed);
}

/// The tty in raw mode while attached, as it was after.
struct Raw(Option<libc::termios>);

impl Raw {
    fn on() -> Raw {
        // SAFETY: tcgetattr/tcsetattr read and set fd 0's terminal state, here only when it's a tty
        unsafe {
            if libc::isatty(0) != 1 {
                return Raw(None);
            }
            let mut was: libc::termios = std::mem::zeroed();
            if libc::tcgetattr(0, &mut was) != 0 {
                return Raw(None);
            }
            let mut raw = was;
            libc::cfmakeraw(&mut raw);
            libc::tcsetattr(0, libc::TCSANOW, &raw);
            Raw(Some(was))
        }
    }
}

impl Drop for Raw {
    fn drop(&mut self) {
        if let Some(was) = self.0 {
            // SAFETY: puts back the state read in on()
            unsafe { libc::tcsetattr(0, libc::TCSANOW, &was) };
        }
    }
}

fn tty_name() -> Option<String> {
    // SAFETY: ttyname returns a static buffer (or null), read at once
    unsafe {
        let p = libc::ttyname(0);
        (!p.is_null()).then(|| std::ffi::CStr::from_ptr(p).to_string_lossy().into_owned())
    }
}

fn tty_size() -> Option<(u64, u64)> {
    // SAFETY: TIOCGWINSZ fills a winsize
    unsafe {
        let mut w: libc::winsize = std::mem::zeroed();
        (libc::ioctl(0, libc::TIOCGWINSZ, &mut w) == 0 && w.ws_col > 0 && w.ws_row > 0)
            .then_some((w.ws_col as u64, w.ws_row as u64))
    }
}

/// A line of attach's own on the screen (raw mode: \r\n).
fn say(text: &str) {
    let mut e = io::stderr();
    let _ = write!(e, "\r\n[pointman] {text}\r\n");
    let _ = e.flush();
}

enum Event {
    Down(Down),
    /// the app closed the socket: it quit, or closed the terminal
    Gone,
    Typed(Vec<u8>),
    /// this terminal's input ended (its window closed)
    StdinEnd,
}

trait Duplex: Read + Write + Send {
    fn reader(&self) -> io::Result<Box<dyn Read + Send>>;
    fn timeout(&self, t: Option<Duration>) -> io::Result<()>;
}

impl Duplex for UnixStream {
    fn reader(&self) -> io::Result<Box<dyn Read + Send>> {
        Ok(Box::new(self.try_clone()?))
    }
    fn timeout(&self, t: Option<Duration>) -> io::Result<()> {
        self.set_read_timeout(t)
    }
}

impl Duplex for std::net::TcpStream {
    fn reader(&self) -> io::Result<Box<dyn Read + Send>> {
        Ok(Box::new(self.try_clone()?))
    }
    fn timeout(&self, t: Option<Duration>) -> io::Result<()> {
        self.set_read_timeout(t)
    }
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
        return Err(io::Error::new(io::ErrorKind::InvalidData, "a line from the app over 4 MiB"));
    }
    Ok(Some(line))
}

pub fn run(a: AttachArgs) -> Result<()> {
    let conn: Box<dyn Duplex> = match (&a.socket, a.port) {
        (Some(path), _) => Box::new(
            UnixStream::connect(path)
                .with_context(|| format!("connecting to the Pointman app at {} (it waits 30 s)", path.display()))?,
        ),
        (None, Some(port)) => Box::new(
            std::net::TcpStream::connect(("127.0.0.1", port))
                .with_context(|| format!("connecting to the Pointman app on port {port}"))?,
        ),
        (None, None) => bail!("attach needs --socket (or --port)"),
    };
    let code = attach(conn)?;
    std::process::exit(code)
}

fn attach(conn: Box<dyn Duplex>) -> Result<i32> {
    let mut hello = json!({"v": VERSION, "pid": std::process::id(), "tty": tty_name()});
    if let Ok(t) = std::env::var("POINTMAN_ATTACH_TICKET") {
        hello["ticket"] = t.into();
        std::env::remove_var("POINTMAN_ATTACH_TICKET"); // nothing started from here inherits it
    }
    let mut lines = BufReader::new(conn.reader()?);
    let mut conn = conn;
    let mut first = serde_json::to_vec(&hello)?;
    first.push(b'\n');
    // before the hello: macOS refuses a socket option (EINVAL) once the app has closed its end, which it
    // may do as soon as it has read the hello
    conn.timeout(Some(Duration::from_secs(30)))?;
    conn.write_all(&first).context("saying hello to the Pointman app")?;
    let line = read_line(&mut lines)
        .context("waiting for the Pointman app")?
        .ok_or_else(|| anyhow!("the Pointman app turned this attach away (only the process it started may attach)"))?;
    // it fails only when the app has gone already, and then the next read ends anyway
    let _ = conn.timeout(None);
    let h = handoff(&line)?;
    drop(line);

    let what = match (h.kind.as_str(), &h.handle, &h.machine) {
        ("session", Some(handle), Some(m)) => format!("@{handle}'s session on {m}"),
        ("session", Some(handle), None) => format!("@{handle}'s session"),
        (kind, _, Some(m)) => format!("a {kind} on {m}"),
        (kind, _, None) => format!("a {kind} ({})", h.terminal),
    };
    let session = h.kind == "session";
    let mut up = Up::new(conn, &h);
    let mut reader = Reader::new(&h);
    drop(h);

    // the window's title says what it is, and the first line how to leave
    print!("\x1b]0;Pointman · {what}\x07");
    let _ = io::stdout().flush();
    say(&format!(
        "{what}: Ctrl-] then . closes it{}",
        if session { ", Ctrl-] then k takes the keys (read-only until then)" } else { "" }
    ));
    let raw = Raw::on();
    // SAFETY: the handlers only set flags the loop below reads
    unsafe {
        libc::signal(libc::SIGWINCH, on_winch as *const () as libc::sighandler_t);
        libc::signal(libc::SIGHUP, on_quit as *const () as libc::sighandler_t);
        libc::signal(libc::SIGTERM, on_quit as *const () as libc::sighandler_t);
    }

    let (tx, rx) = mpsc::channel::<Event>();
    let to_main = tx.clone();
    std::thread::spawn(move || {
        let mut out = io::stdout();
        loop {
            match read_line(&mut lines) {
                Ok(Some(line)) => match reader.take(&line) {
                    // output straight to the screen, here, so nothing waits on the loop
                    Down::Output(bytes) => {
                        if out.write_all(&bytes).and_then(|_| out.flush()).is_err() {
                            let _ = to_main.send(Event::StdinEnd);
                            return;
                        }
                    }
                    Down::Other => {}
                    d => {
                        let end = matches!(d, Down::Closed(_) | Down::Broken(_));
                        let _ = to_main.send(Event::Down(d));
                        if end {
                            return;
                        }
                    }
                },
                _ => {
                    let _ = to_main.send(Event::Gone);
                    return;
                }
            }
        }
    });
    std::thread::spawn(move || {
        let mut input = io::stdin();
        let mut buf = vec![0u8; CHUNK];
        loop {
            match input.read(&mut buf) {
                Ok(0) | Err(_) => {
                    let _ = tx.send(Event::StdinEnd);
                    return;
                }
                Ok(n) => {
                    if tx.send(Event::Typed(buf[..n].to_vec())).is_err() {
                        return;
                    }
                }
            }
        }
    });

    let mut opened = false;
    // its node is away: what's typed waits until it's back (core drops what's sent meanwhile)
    let mut away = false;
    let mut keys_on = !session;
    let mut queued: Vec<u8> = vec![];
    let mut hinted = false;
    let mut escapes = Escapes::default();
    let mut last_up = Instant::now();
    let ended = |up: &mut Up<Box<dyn Duplex>>, why: &str| {
        let _ = up.close(why);
        // the app closes its end once it has passed it on
        std::thread::sleep(Duration::from_millis(200));
    };
    let code = loop {
        if QUIT.swap(false, Ordering::Relaxed) {
            ended(&mut up, "its window closed");
            break 0;
        }
        if opened && !session && !away && WINCH.swap(false, Ordering::Relaxed) {
            if let Some((cols, rows)) = tty_size() {
                let _ = up.control("resize", json!({"cols": cols, "rows": rows}));
                last_up = Instant::now();
            }
        }
        if opened && !away && last_up.elapsed() >= BEAT {
            if up.beat().is_err() {
                say("the Pointman app is gone, so this terminal closed");
                break 1;
            }
            last_up = Instant::now();
        }
        let ev = match rx.recv_timeout(Duration::from_millis(250)) {
            Ok(ev) => ev,
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            Err(mpsc::RecvTimeoutError::Disconnected) => break 1,
        };
        match ev {
            Event::Down(Down::Opened { cols, rows }) => {
                if !opened {
                    opened = true;
                    // a shell takes this window's size; a session's pane is the agent's, and keeps its own
                    if let (false, Some((c, r))) = (session, tty_size()) {
                        if (Some(c), Some(r)) != (cols, rows) {
                            let _ = up.control("resize", json!({"cols": c, "rows": r}));
                        }
                    }
                    if !queued.is_empty() && up.keys(&std::mem::take(&mut queued)).is_err() {
                        break 1;
                    }
                    last_up = Instant::now();
                }
            }
            Event::Down(Down::Closed(reason)) => {
                say(&format!("closed: {reason}"));
                break 0;
            }
            Event::Down(Down::Away) => {
                if !away {
                    away = true;
                    say("its node went away (an update?): waiting up to a minute for it, the shell still there");
                }
            }
            Event::Down(Down::Resumed(epoch)) => {
                up.resume(epoch);
                if away {
                    away = false;
                    say("back: the same shell carries on");
                }
                if opened && !queued.is_empty() && up.keys(&std::mem::take(&mut queued)).is_err() {
                    break 1;
                }
                last_up = Instant::now();
            }
            Event::Down(Down::Broken(why)) => {
                say(&format!("{why}, so it was closed"));
                ended(&mut up, "a frame out of turn");
                break 1;
            }
            Event::Down(_) => {}
            Event::Gone => {
                say("the Pointman app closed this terminal (or quit)");
                break 0;
            }
            Event::StdinEnd => {
                ended(&mut up, "its window closed");
                break 0;
            }
            Event::Typed(bytes) => {
                let mut stop = false;
                for t in escapes.feed(&bytes) {
                    match t {
                        Typed::Keys(k) if !keys_on => {
                            if !hinted {
                                say("read-only: Ctrl-] then k takes the keys");
                                hinted = true;
                            }
                            drop(k);
                        }
                        Typed::Keys(k) if !opened || away => {
                            if queued.len() + k.len() <= MAX_QUEUED {
                                queued.extend_from_slice(&k);
                            }
                        }
                        Typed::Keys(k) => {
                            if up.keys(&k).is_err() {
                                stop = true;
                                break;
                            }
                            last_up = Instant::now();
                        }
                        Typed::Close => {
                            ended(&mut up, "closed in the terminal");
                            say("closed");
                            stop = true;
                            break;
                        }
                        Typed::ToggleKeys if session && !opened => say("not open yet: try again in a moment"),
                        Typed::ToggleKeys if session => {
                            keys_on = !keys_on;
                            let _ = up.control("keys", json!({"on": keys_on}));
                            last_up = Instant::now();
                            say(if keys_on { "you have the keys" } else { "read-only again" });
                        }
                        Typed::ToggleKeys => say("a shell has the keys already"),
                        Typed::Help => say("after Ctrl-]: . closes, k takes a session's keys, Ctrl-] types one"),
                    }
                }
                if stop {
                    break 0;
                }
            }
        }
    };
    drop(raw);
    Ok(code)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chacha20poly1305::aead::{Aead, KeyInit};
    use chacha20poly1305::{ChaCha20Poly1305, Key, Nonce};

    fn line(signed: bool) -> Vec<u8> {
        serde_json::to_vec(&json!({"v": 2, "terminal": "term_7", "key": B64.encode([7u8; 32]), "signed": signed,
                                   "seq_up": 3, "cols": 120, "rows": 40}))
        .unwrap()
    }

    fn open(f: &Value, direction: u32) -> Vec<u8> {
        let c = ChaCha20Poly1305::new(Key::from_slice(&[7u8; 32]));
        let n = crate::terminals::nonce(direction, f["seq"].as_u64().unwrap());
        c.decrypt(Nonce::from_slice(&n), B64.decode(f["data"].as_str().unwrap()).unwrap().as_slice()).unwrap()
    }

    /// What attach wrote, each line a Frame, as today's object.
    fn sent(buf: &[u8]) -> Vec<Value> {
        let today = |l: &[u8]| frames::today(&frames::read(std::str::from_utf8(l).unwrap()).unwrap()).unwrap();
        buf.split(|b| *b == b'\n').filter(|l| !l.is_empty()).map(today).collect()
    }

    /// One of today's frames as the app passes it on: its Frame's line.
    fn wire(today: &[u8]) -> Vec<u8> {
        let v: Value = serde_json::from_slice(today).unwrap();
        serde_json::to_vec(&frames::typed(&v).unwrap_or_else(|| panic!("{v} isn't a frame"))).unwrap()
    }

    #[test]
    fn the_key_line_is_read_and_checked() {
        let h = handoff(&line(true)).unwrap();
        assert_eq!((h.terminal.as_str(), h.signed, h.seq_up, h.kind.as_str()), ("term_7", true, 3, "shell"));
        assert_eq!(h.key, [7u8; 32]);
        let old = handoff(br#"{"v": 1, "terminal": "t", "key": ""}"#).err().unwrap().to_string();
        assert!(old.contains("version 1") && old.contains("speaks 2"), "{old}");
        let short = json!({"v": 2, "terminal": "t", "key": B64.encode([1u8; 16])});
        assert!(handoff(&serde_json::to_vec(&short).unwrap()).is_err());
        assert!(handoff(br#"{"v": 2, "key": "AAAA"}"#).is_err());
    }

    #[test]
    fn a_signed_terminal_tags_keys_and_seals_its_controls() {
        let h = handoff(&line(true)).unwrap();
        let mut buf = vec![];
        let mut up = Up::new(&mut buf, &h);
        up.keys(b"ls\n").unwrap();
        up.control("resize", json!({"cols": 80, "rows": 24})).unwrap();
        up.beat().unwrap();
        up.close("closed in the terminal").unwrap();
        let f = sent(&buf);
        assert_eq!(f.len(), 5, "{f:?}");
        // seqs follow on from the app's, one each, all from the app's direction
        assert_eq!(f.iter().take(4).map(|f| f["seq"].as_u64().unwrap()).collect::<Vec<_>>(), [3, 4, 5, 6]);
        assert_eq!(open(&f[0], TO_NODE), b"\x00ls\n");
        let ctl = open(&f[1], TO_NODE);
        assert_eq!(ctl[0], CONTROL_TAG);
        assert_eq!(
            serde_json::from_slice::<Value>(&ctl[1..]).unwrap(),
            json!({"cols": 80, "rows": 24, "op": "resize"})
        );
        assert_eq!(open(&f[2], TO_NODE), b"", "the keepalive is empty, untagged");
        let close = open(&f[3], TO_NODE);
        assert_eq!(serde_json::from_slice::<Value>(&close[1..]).unwrap()["op"], "close");
        // and core's own close, in the clear, so it records why
        assert_eq!(f[4], json!({"t": "term_ctl", "id": "term_7", "op": "close", "reason": "closed in the terminal"}));
        // each line a Frame, as on the stream
        let lines: Vec<Value> =
            buf.split(|b| *b == b'\n').filter(|l| !l.is_empty()).map(|l| serde_json::from_slice(l).unwrap()).collect();
        assert_eq!(lines[0]["term"]["terminal"], json!({"id": "term_7"}));
        assert_eq!(lines[0]["term"]["seq"], "3");
        assert_eq!(
            lines[4],
            json!({"termCtl": {"terminal": {"id": "term_7"}, "close": {"reason": "closed in the terminal"}}})
        );
    }

    #[test]
    fn an_unsigned_terminal_types_raw_and_sends_controls_in_the_clear() {
        let h = handoff(&line(false)).unwrap();
        let mut buf = vec![];
        let mut up = Up::new(&mut buf, &h);
        up.keys(&vec![b'x'; CHUNK + 5]).unwrap();
        up.control("keys", json!({"on": true})).unwrap();
        up.close("bye").unwrap();
        let f = sent(&buf);
        assert_eq!(f.len(), 4, "a long paste goes in two frames, then the two controls");
        assert_eq!(open(&f[0], TO_NODE).len(), CHUNK);
        assert_eq!(open(&f[1], TO_NODE), b"xxxxx");
        assert_eq!(f[2], json!({"t": "term_ctl", "id": "term_7", "op": "keys", "on": true}));
        assert_eq!(f[3]["op"], "close");
    }

    #[test]
    fn the_nodes_frames_open_in_turn_and_anything_else_is_broken() {
        let h = handoff(&line(true)).unwrap();
        let node = Sealer::new(&[7u8; 32]);
        let frame =
            |seq: u64, text: &str| {
                wire(&serde_json::to_vec(
                &json!({"t": "term", "id": "term_7", "seq": seq, "data": node.seal(TO_APP, seq, text.as_bytes())}),
            )
            .unwrap())
            };
        let mut r = Reader::new(&h);
        let opened = wire(br#"{"t": "term_ctl", "id": "term_7", "op": "opened", "cols": 100, "rows": 30}"#);
        assert_eq!(r.take(&opened), Down::Opened { cols: Some(100), rows: Some(30) });
        assert_eq!(r.take(&frame(0, "$ ")), Down::Output(b"$ ".to_vec()));
        assert_eq!(r.take(&frame(1, "ok")), Down::Output(b"ok".to_vec()));
        // another terminal's frames aren't this one's business
        assert_eq!(r.take(&wire(br#"{"t": "term", "id": "term_8", "seq": 9, "data": ""}"#)), Down::Other);
        // nor is a line in today's JSON, which isn't a Frame
        assert_eq!(r.take(br#"{"t": "term_ctl", "id": "term_7", "op": "closed", "reason": "x"}"#), Down::Other);
        assert!(matches!(r.take(&frame(5, "late")), Down::Broken(_)));
        let mut r = Reader::new(&h);
        let other = Sealer::new(&[8u8; 32]);
        let wrong = json!({"t": "term", "id": "term_7", "seq": 0, "data": other.seal(TO_APP, 0, b"x")});
        assert!(matches!(r.take(&wire(&serde_json::to_vec(&wrong).unwrap())), Down::Broken(_)));
        let closed = wire(br#"{"t": "term_ctl", "id": "term_7", "op": "closed", "reason": "the shell exited (0)"}"#);
        assert_eq!(r.take(&closed), Down::Closed("the shell exited (0)".into()));
        assert_eq!(
            r.take(br#"{"termCtl": {"terminal": {"id": "term_7"}, "close": {"reason": "idle"}}}"#),
            Down::Closed("idle".into())
        );
        assert_eq!(r.take(br#"{"termCtl": {"terminal": {"id": "term_7"}, "close": {}}}"#), Down::Closed("closed".into()));
    }

    /// Terminal resume (docs/dev/terminals.md, "Resume"): the epoch's key both ways, from seq 0, and the old
    /// epoch's stragglers dropped for a while. Key and vector are ttydirect's (thread 6653 [6739]).
    #[test]
    fn a_resumed_terminal_goes_on_under_the_epochs_key() {
        let key = [9u8; 32];
        let hex = |k: [u8; 32]| k.iter().map(|b| format!("{b:02x}")).collect::<String>();
        assert_eq!(hex(epoch_key(&key, 1)), "09f407ba72fbe37969293c0c5b86af4a6fe4bd12dd75c2245343ddd95c213ec2");
        let line = |epoch: Option<u32>| {
            let mut v = json!({"v": 2, "terminal": "term_7", "key": B64.encode(key), "signed": false, "seq_up": 4});
            if let Some(e) = epoch {
                v["epoch"] = e.into();
            }
            serde_json::to_vec(&v).unwrap()
        };
        assert_eq!(handoff(&line(None)).unwrap().epoch, 0, "a terminal never resumed");
        let h = handoff(&line(Some(0))).unwrap();
        let frame = |epoch: u32, seq: u64, text: &str| {
            let s = Sealer::new(&epoch_key(&key, epoch));
            wire(
                &serde_json::to_vec(
                    &json!({"t": "term", "id": "term_7", "seq": seq, "data": s.seal(TO_APP, seq, text.as_bytes())}),
                )
                .unwrap(),
            )
        };
        let ctl = |op: &str, more: Value| {
            let mut v = json!({"t": "term_ctl", "id": "term_7", "op": op});
            v.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            wire(&serde_json::to_vec(&v).unwrap())
        };

        let mut r = Reader::new(&h);
        assert_eq!(r.take(&frame(0, 0, "$ ")), Down::Output(b"$ ".to_vec()));
        assert_eq!(r.take(&frame(0, 1, "a")), Down::Output(b"a".to_vec()));
        assert_eq!(r.take(&ctl("away", json!({}))), Down::Away);
        let t = Instant::now();
        assert_eq!(r.take_at(&ctl("resumed", json!({"epoch": 1})), t), Down::Resumed(1));
        // what the keeper held, under epoch 1 from seq 0
        assert_eq!(r.take_at(&frame(1, 0, "held"), t), Down::Output(b"held".to_vec()));
        // one still in flight from epoch 0 is dropped, not a reason to close, even at the seq that's due
        assert_eq!(r.take_at(&frame(0, 2, "old"), t), Down::Other);
        assert_eq!(r.take_at(&frame(0, 1, "old"), t + Duration::from_secs(9)), Down::Other);
        assert_eq!(r.take_at(&frame(1, 1, "new"), t), Down::Output(b"new".to_vec()));
        // after the grace, or a frame no epoch here sealed, it's broken as before
        assert!(matches!(r.take_at(&frame(0, 3, "late"), t + Duration::from_secs(11)), Down::Broken(_)));
        // a resume that isn't newer changes nothing
        assert_eq!(r.take_at(&ctl("resumed", json!({"epoch": 1})), t), Down::Other);

        // attach's side: epoch 1's key, counting from 0 again
        let mut buf = vec![];
        let mut up = Up::new(&mut buf, &h);
        up.keys(b"x").unwrap();
        up.resume(1);
        up.keys(b"y").unwrap();
        let f = sent(&buf);
        assert_eq!((f[0]["seq"].as_u64(), f[1]["seq"].as_u64()), (Some(4), Some(0)));
        let open_up = |epoch: u32, f: &Value| {
            Sealer::new(&epoch_key(&key, epoch)).open(TO_NODE, f["seq"].as_u64().unwrap(), f["data"].as_str().unwrap())
        };
        assert_eq!(open_up(0, &f[0]).as_deref(), Some(&b"x"[..]));
        assert_eq!(open_up(1, &f[1]).as_deref(), Some(&b"y"[..]));
        assert_eq!(open_up(0, &f[1]), None, "never the old key from seq 0 again");

        // attaching to a terminal resumed before: its epoch from the first line, both ways
        let h2 = handoff(&line(Some(2))).unwrap();
        assert_eq!(Reader::new(&h2).take(&frame(2, 0, "hi")), Down::Output(b"hi".to_vec()));
        let mut buf = vec![];
        Up::new(&mut buf, &h2).keys(b"z").unwrap();
        assert_eq!(open_up(2, &sent(&buf)[0]).as_deref(), Some(&b"z"[..]));
    }

    #[test]
    fn ctrl_bracket_starts_attachs_own_keys() {
        let mut e = Escapes::default();
        assert_eq!(e.feed(b"ab"), [Typed::Keys(b"ab".to_vec())]);
        assert_eq!(e.feed(b"x\x1d.y"), [Typed::Keys(b"x".to_vec()), Typed::Close, Typed::Keys(b"y".to_vec())]);
        assert_eq!(e.feed(b"\x1d\x1d"), [Typed::Keys(vec![ESCAPE])]);
        // split across reads
        assert_eq!(e.feed(b"\x1d"), []);
        assert_eq!(e.feed(b"k"), [Typed::ToggleKeys]);
        assert_eq!(e.feed(b"\x1dz"), [Typed::Help]);
    }
}
