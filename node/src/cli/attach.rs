//! `pointman attach` (P9, MB-346; docs/dev/panes.md, "Terminals: built in, or your own"; the handoff
//! agreed in thread 5179 [5194], [5206], [5215]): a terminal the Pointman app opened, in your own terminal
//! app. The app keeps the terminal on its stream, since core relays a terminal's frames only for the app
//! that opened it, and passes them to and from here over a socket it made for this one attach:
//!
//! 1. attach connects and says hello: `{"v": 1, "pid", "tty"}` (and `"ticket"`, from
//!    `$POINTMAN_ATTACH_TICKET`, when it's `--port` on 127.0.0.1 rather than a socket).
//! 2. The app checks it's this user and this process, deletes the socket, and sends one line:
//!    `{"v": 1, "terminal", "key", "signed", "seq_up", "cols", "rows"}` (and `kind`, `machine`, `handle`
//!    when it has them).
//! 3. From then on, `term` and `term_ctl` frames both ways, one a line, exactly as on the stream: the app
//!    forwards them unchanged. Sealing is here (terminals.rs's: ChaCha20-Poly1305 under the key, the nonce
//!    the direction and the seq), so core and the node don't change.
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

use crate::terminals::{Sealer, TO_APP, TO_NODE};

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

/// The app's key line. (No Debug: it holds the key.)
pub struct Handoff {
    pub terminal: String,
    pub key: [u8; 32],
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
    if v["v"] != 1 {
        bail!("the app speaks version {} of the handoff, and this pointman speaks 1: pointman upgrade", v["v"]);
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
    sealer: Sealer,
    id: String,
    seq: u64,
    signed: bool,
}

impl<W: Write> Up<W> {
    pub fn new(out: W, h: &Handoff) -> Self {
        Up { out, sealer: Sealer::new(&h.key), id: h.terminal.clone(), seq: h.seq_up, signed: h.signed }
    }

    fn line(&mut self, v: &Value) -> io::Result<()> {
        let mut bytes = serde_json::to_vec(v)?;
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
    /// a frame out of turn, or one that doesn't open: someone else's, so the terminal closes
    Broken(String),
    Other,
}

/// The node's frames, as the app passes them on: each opened in turn, from seq 0.
pub struct Reader {
    sealer: Sealer,
    id: String,
    next: u64,
}

impl Reader {
    pub fn new(h: &Handoff) -> Self {
        Reader { sealer: Sealer::new(&h.key), id: h.terminal.clone(), next: 0 }
    }

    pub fn take(&mut self, line: &[u8]) -> Down {
        let Ok(f) = serde_json::from_slice::<Value>(line) else { return Down::Other };
        if f["id"] != self.id.as_str() {
            return Down::Other;
        }
        // a control's fields sit beside its op, or under it ({"op": "opened", "opened": {"cols": …}})
        let field = |k: &str| {
            let op = f["op"].as_str().unwrap_or_default();
            [&f[k], &f[op][k], &f["args"][k]].into_iter().find(|v| !v.is_null()).cloned().unwrap_or(Value::Null)
        };
        match f["t"].as_str() {
            Some("term") => {
                let (Some(seq), Some(data)) = (f["seq"].as_u64(), f["data"].as_str()) else {
                    return Down::Broken("a frame from the node without its seq".into());
                };
                if seq != self.next {
                    return Down::Broken(format!(
                        "the node's frame {seq} came when {} was due: some of what it sent went missing",
                        self.next
                    ));
                }
                match self.sealer.open(TO_APP, seq, data) {
                    Some(bytes) => {
                        self.next += 1;
                        Down::Output(bytes)
                    }
                    None => Down::Broken("a frame from the node didn't open with this terminal's key".into()),
                }
            }
            Some("term_ctl") => match f["op"].as_str() {
                Some("opened") => Down::Opened { cols: field("cols").as_u64(), rows: field("rows").as_u64() },
                Some("closed" | "close") => {
                    Down::Closed(field("reason").as_str().filter(|r| !r.is_empty()).unwrap_or("closed").to_string())
                }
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
    let mut hello = json!({"v": 1, "pid": std::process::id(), "tty": tty_name()});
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
        if WINCH.swap(false, Ordering::Relaxed) && opened && !session {
            if let Some((cols, rows)) = tty_size() {
                let _ = up.control("resize", json!({"cols": cols, "rows": rows}));
                last_up = Instant::now();
            }
        }
        if opened && last_up.elapsed() >= BEAT {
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
                        Typed::Keys(k) if !opened => {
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
        serde_json::to_vec(&json!({"v": 1, "terminal": "term_7", "key": B64.encode([7u8; 32]), "signed": signed,
                                   "seq_up": 3, "cols": 120, "rows": 40}))
        .unwrap()
    }

    fn open(f: &Value, direction: u32) -> Vec<u8> {
        let c = ChaCha20Poly1305::new(Key::from_slice(&[7u8; 32]));
        let n = crate::terminals::nonce(direction, f["seq"].as_u64().unwrap());
        c.decrypt(Nonce::from_slice(&n), B64.decode(f["data"].as_str().unwrap()).unwrap().as_slice()).unwrap()
    }

    fn sent(buf: &[u8]) -> Vec<Value> {
        buf.split(|b| *b == b'\n').filter(|l| !l.is_empty()).map(|l| serde_json::from_slice(l).unwrap()).collect()
    }

    #[test]
    fn the_key_line_is_read_and_checked() {
        let h = handoff(&line(true)).unwrap();
        assert_eq!((h.terminal.as_str(), h.signed, h.seq_up, h.kind.as_str()), ("term_7", true, 3, "shell"));
        assert_eq!(h.key, [7u8; 32]);
        assert!(handoff(br#"{"v": 2, "terminal": "t", "key": ""}"#).err().unwrap().to_string().contains("version 2"));
        let short = json!({"v": 1, "terminal": "t", "key": B64.encode([1u8; 16])});
        assert!(handoff(&serde_json::to_vec(&short).unwrap()).is_err());
        assert!(handoff(br#"{"v": 1, "key": "AAAA"}"#).is_err());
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
        let frame = |seq: u64, text: &str| {
            serde_json::to_vec(
                &json!({"t": "term", "id": "term_7", "seq": seq, "data": node.seal(TO_APP, seq, text.as_bytes())}),
            )
            .unwrap()
        };
        let mut r = Reader::new(&h);
        let opened = br#"{"t": "term_ctl", "id": "term_7", "op": "opened", "cols": 100, "rows": 30}"#;
        assert_eq!(r.take(opened), Down::Opened { cols: Some(100), rows: Some(30) });
        assert_eq!(r.take(&frame(0, "$ ")), Down::Output(b"$ ".to_vec()));
        assert_eq!(r.take(&frame(1, "ok")), Down::Output(b"ok".to_vec()));
        // another terminal's frames aren't this one's business
        assert_eq!(r.take(br#"{"t": "term", "id": "term_8", "seq": 9, "data": ""}"#), Down::Other);
        assert!(matches!(r.take(&frame(5, "late")), Down::Broken(_)));
        let mut r = Reader::new(&h);
        let other = Sealer::new(&[8u8; 32]);
        let wrong = json!({"t": "term", "id": "term_7", "seq": 0, "data": other.seal(TO_APP, 0, b"x")});
        assert!(matches!(r.take(&serde_json::to_vec(&wrong).unwrap()), Down::Broken(_)));
        let closed = br#"{"t": "term_ctl", "id": "term_7", "op": "closed", "reason": "the shell exited (0)"}"#;
        assert_eq!(r.take(closed), Down::Closed("the shell exited (0)".into()));
        assert_eq!(
            r.take(br#"{"t": "term_ctl", "id": "term_7", "op": "close", "close": {"reason": "idle"}}"#),
            Down::Closed("idle".into())
        );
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
