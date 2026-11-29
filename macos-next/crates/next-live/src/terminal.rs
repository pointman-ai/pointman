//! A terminal's frames on a live board (docs/dev/terminals.md; docs/dev/stream.md, "Terminals on the stream"): the
//! node's `term` frames, opened in turn under the terminal's key, become the Board's [`TermFrame`]s, and what you type
//! goes back sealed in `term` frames of its own. It is the app's side that node/src/cli/attach.rs has (its `Reader`
//! and `Up`), over the stream's typed Frames (protocol 2: `{"term": …}`, `{"termCtl": …}`) instead of attach's socket.
//!
//! - **Sealing:** ChaCha20-Poly1305 under the key, no associated data; the nonce is the direction (big-endian u32: 0
//!   app → node, 1 node → app) then the frame's seq (big-endian u64). Each side counts its own seq from 0.
//! - **In turn:** a frame whose seq was taken already is dropped (the relay can send one twice); one that skips a seq,
//!   or doesn't open at the seq that's due, closes the terminal: some of it went missing, or it isn't ours.
//! - **Resume:** `resumed {epoch}` moves both ways to that epoch's key (HKDF-SHA256 of the terminal's, info
//!   `pointman-term-epoch-v1` ‖ epoch) and counts from 0 again; for 10 s a frame still sealed under the old epoch's
//!   key is dropped rather than closing it.
//! - **Up:** nothing is sent before the node says `opened` (a frame it hasn't the terminal for is dropped, and the
//!   next one's seq would be wrong); what's typed waits. A signed terminal's keys carry a tag, and its controls go
//!   sealed (terminals-signing.md), as attach sends them.
//! - **Who drives:** an agent let read or type in a shell goes only sealed (`{op: "driver", handle, until, mode}`, or
//!   `handle: null` to take it back), never in the clear; the node's word on it (`termCtl.driver`) is kept for every
//!   view.
//!
//! The key never leaves this module but sealed, and nothing here logs what a frame holds.

use std::sync::mpsc::{Receiver, channel};
use std::sync::Arc;

use crate::locks::Mutex;
use std::time::{Duration, Instant};

use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use chacha20poly1305::aead::{Aead, KeyInit};
use chacha20poly1305::{ChaCha20Poly1305, Key, Nonce};
use next_board::{DriverMode, TermDriver, TermFrame, TermInput, TerminalStream, pb};
use serde_json::{Map, Value, json};
use sha2::Sha256;
use zeroize::Zeroizing;

/// App → node.
pub const TO_NODE: u32 = 0;
/// Node → app.
pub const TO_APP: u32 = 1;
/// A signed terminal's frames start with what they carry: keystrokes, or a control as JSON.
const KEYS_TAG: u8 = 0x00;
const CONTROL_TAG: u8 = 0x01;
/// The most one frame carries from here (the node takes up to 64 KiB).
const CHUNK: usize = 16 * 1024;
/// What waits to be typed until the node has opened the terminal.
const MAX_QUEUED: usize = 64 * 1024;
/// How long after a resume a frame sealed under the epoch before is dropped rather than closing.
const OLD_EPOCH_GRACE: Duration = Duration::from_secs(10);
/// The node takes at most this in one frame: anything longer isn't one.
const MAX_DATA: usize = 64 * 1024 + 16;

/// A frame's nonce: the direction, then its seq, big-endian.
pub fn nonce(direction: u32, seq: u64) -> [u8; 12] {
    let mut n = [0u8; 12];
    n[..4].copy_from_slice(&direction.to_be_bytes());
    n[4..].copy_from_slice(&seq.to_be_bytes());
    n
}

/// The key frames are sealed with in `epoch`: epoch 0's is the terminal's own.
pub fn epoch_key(key: &[u8; 32], epoch: u32) -> Zeroizing<[u8; 32]> {
    if epoch == 0 {
        return Zeroizing::new(*key);
    }
    let mut info = b"pointman-term-epoch-v1".to_vec();
    info.extend_from_slice(&epoch.to_be_bytes());
    let mut out = Zeroizing::new([0u8; 32]);
    hkdf::Hkdf::<Sha256>::new(None, key).expand(&info, &mut *out).expect("32 bytes is HKDF-SHA256's to give");
    out
}

/// One epoch's cipher.
pub struct Sealer(ChaCha20Poly1305);

impl Sealer {
    pub fn new(key: &[u8; 32]) -> Self {
        Sealer(ChaCha20Poly1305::new(Key::from_slice(key)))
    }

    /// A frame's `data`: base64 of the ciphertext and its 16-byte tag.
    pub fn seal(&self, direction: u32, seq: u64, plain: &[u8]) -> String {
        B64.encode(self.0.encrypt(Nonce::from_slice(&nonce(direction, seq)), plain).expect("sealing never fails"))
    }

    pub fn open(&self, direction: u32, seq: u64, data: &str) -> Option<Vec<u8>> {
        if data.len() > MAX_DATA.div_ceil(3) * 4 {
            return None;
        }
        let raw = B64.decode(data).ok()?;
        self.0.decrypt(Nonce::from_slice(&nonce(direction, seq)), raw.as_slice()).ok()
    }
}

/// What one frame from the stream says about this terminal.
#[derive(Debug, PartialEq)]
pub enum Heard {
    /// the program's output, for the screen
    Bytes(Vec<u8>),
    Opened { cols: Option<u64>, rows: Option<u64> },
    /// it's closed: why
    Closed(String),
    /// its node went: the terminal waits for it
    Away,
    /// its node took it up again, in this epoch; `screen`: the screen is drawn again whole next (a reattach's)
    Resumed(u32, bool),
    /// who may read or type in it now, as the node says: set, renewed, taken back or run out (`None`)
    Driver(Option<TermDriver>),
    /// a frame out of turn, or one that doesn't open: the terminal can't go on
    Broken(String),
    /// another terminal's, a frame taken already, or an op that changes nothing here
    Other,
}

/// A frame's terminal, if it's a terminal's: `(id, "term" | "termCtl", its body)`.
fn terminal_frame(f: &Value) -> Option<(&str, &str, &Map<String, Value>)> {
    let (kind, body) = f.as_object()?.iter().find(|(k, _)| *k == "term" || *k == "termCtl")?;
    let body = body.as_object()?;
    let id = body.get("terminal")?.get("id")?.as_str()?;
    Some((id, kind.as_str(), body))
}

/// The terminal a frame from the stream is for (`{"term": {"terminal": {"id": …}}}`, or a `termCtl`'s), if it's a
/// terminal's.
pub fn frame_terminal(f: &Value) -> Option<&str> {
    terminal_frame(f).map(|(id, _, _)| id)
}

/// The node's word on who may read or type (`termCtl.driver`, stream.proto's TermCtlFrame.Driver, in proto JSON: the
/// agent's name, `until` a timestamp, `mode` DRIVER_MODE_READ or _TYPE): an agent until a time, or nobody, as Swift reads
/// it (no agent, or no `until`; a mode it doesn't know is typing). None: not a word at all.
fn driver_word(op: &Value) -> Option<Option<TermDriver>> {
    let d: pb::term_ctl_frame::Driver = serde_json::from_value(op.clone()).ok()?;
    let handle = d.agent.as_option().map(|a| a.name.clone()).filter(|h| !h.is_empty());
    let (Some(handle), Some(until)) = (handle, d.until.as_option().map(|t| t.seconds)) else { return Some(None) };
    let mode = if d.mode.as_known() == Some(pb::terminal::DriverMode::DRIVER_MODE_READ) { DriverMode::Read } else { DriverMode::Type };
    Some(Some(TermDriver { handle, until, mode }))
}

/// A number as the standard JSON gives it: an int64 is a string, and 0 may be left out.
fn number(v: Option<&Value>) -> Option<u64> {
    match v {
        None | Some(Value::Null) => Some(0),
        Some(Value::String(s)) => s.parse().ok(),
        Some(v) => v.as_u64(),
    }
}

/// The node's frames for one terminal, opened in turn.
pub struct Reader {
    id: String,
    key: Zeroizing<[u8; 32]>,
    epoch: u32,
    sealer: Sealer,
    /// the epoch before the last resume's sealer, until when its stragglers are dropped
    old: Option<(Sealer, Instant)>,
    next: u64,
}

impl Reader {
    pub fn new(id: &str, key: &[u8; 32], epoch: u32) -> Reader {
        Reader { id: id.into(), key: Zeroizing::new(*key), epoch, sealer: Sealer::new(&epoch_key(key, epoch)), old: None, next: 0 }
    }

    pub fn take(&mut self, f: &Value, now: Instant) -> Heard {
        let Some((id, kind, body)) = terminal_frame(f) else { return Heard::Other };
        if id != self.id {
            return Heard::Other;
        }
        if kind == "term" {
            let (Some(seq), Some(data)) = (number(body.get("seq")), body.get("data").and_then(|d| d.as_str())) else {
                return Heard::Broken("a frame from the node without its seq".into());
            };
            if seq < self.next {
                // the relay sent one twice: taken already
                return Heard::Other;
            }
            if seq == self.next
                && let Some(bytes) = self.sealer.open(TO_APP, seq, data)
            {
                self.next += 1;
                return Heard::Bytes(bytes);
            }
            if self.old.as_ref().is_some_and(|(s, until)| now < *until && s.open(TO_APP, seq, data).is_some()) {
                // still in flight from before the resume: not a reason to close
                return Heard::Other;
            }
            return if seq != self.next {
                Heard::Broken(format!("the node's frame {seq} came when {} was due: some of what it sent went missing", self.next))
            } else {
                Heard::Broken("a frame from the node didn't open with this terminal's key".into())
            };
        }
        let reason = |op: &Value| op.get("reason").and_then(|r| r.as_str()).filter(|r| !r.is_empty()).unwrap_or("closed").to_string();
        if let Some(op) = body.get("opened") {
            return Heard::Opened { cols: op.get("cols").and_then(|c| c.as_u64()), rows: op.get("rows").and_then(|r| r.as_u64()) };
        }
        if let Some(op) = body.get("closed").or_else(|| body.get("close")) {
            return Heard::Closed(reason(op));
        }
        if body.contains_key("away") {
            return Heard::Away;
        }
        if let Some(op) = body.get("driver") {
            return driver_word(op).map_or(Heard::Other, Heard::Driver);
        }
        if let Some(op) = body.get("resumed") {
            return match op.get("epoch").and_then(|e| e.as_u64()).and_then(|e| u32::try_from(e).ok()) {
                Some(epoch) if epoch > self.epoch => {
                    let screen = op.get("screen").and_then(|v| v.as_bool()).unwrap_or(false);
                    let new = Sealer::new(&epoch_key(&self.key, epoch));
                    let old = std::mem::replace(&mut self.sealer, new);
                    self.old = Some((old, now + OLD_EPOCH_GRACE));
                    self.epoch = epoch;
                    self.next = 0;
                    Heard::Resumed(epoch, screen)
                }
                _ => Heard::Other,
            };
        }
        Heard::Other
    }
}

/// What goes up the stream: a Frame, as the app's stream sends it.
pub type Send = Arc<dyn Fn(Value) + std::marker::Send + Sync>;

/// The app's frames for one terminal: sealed in order, one seq each, tagged when the terminal is signed.
pub struct Writer {
    id: String,
    key: Zeroizing<[u8; 32]>,
    sealer: Sealer,
    seq: u64,
    signed: bool,
    opened: bool,
    closed: bool,
    queued: Vec<u8>,
    /// a reattach is out: until its `resumed` (or this time, for a node that never answers), typing waits and nothing
    /// is sealed, since the node is moving to a new epoch
    reattaching: Option<Instant>,
    send: Send,
}

impl Writer {
    /// `seq` is the next one to send (0 for a terminal just opened).
    pub fn new(id: &str, key: &[u8; 32], epoch: u32, seq: u64, signed: bool, send: Send) -> Writer {
        Writer {
            id: id.into(),
            key: Zeroizing::new(*key),
            sealer: Sealer::new(&epoch_key(key, epoch)),
            seq,
            signed,
            opened: false,
            closed: false,
            queued: vec![],
            reattaching: None,
            send,
        }
    }

    /// Its app is back (a second view of it): the node moves it to its next epoch and draws the screen again
    /// (terminals.md, "Reattaching"). A plain control, since core holds it while the node is away; it only moves the
    /// epoch on, so a forged one gives nothing away. Typing waits for the `resumed`, at most until `until`.
    pub fn reattach(&mut self, until: Instant) {
        if self.closed {
            return;
        }
        self.reattaching = Some(until);
        (self.send)(json!({"termCtl": {"terminal": {"id": self.id}, "reattach": {}}}));
    }

    /// No `resumed` came in time (a node from before reattach): what's typed goes on in this epoch.
    pub fn tick(&mut self, now: Instant) {
        if self.reattaching.is_some_and(|until| now >= until) {
            self.reattaching = None;
            self.flush();
        }
    }

    fn flush(&mut self) {
        let queued = std::mem::take(&mut self.queued);
        if !queued.is_empty() {
            self.keys(&queued);
        }
    }

    fn frame(&mut self, plain: &[u8]) {
        let data = self.sealer.seal(TO_NODE, self.seq, plain);
        let mut term = json!({"terminal": {"id": self.id}, "data": data});
        if self.seq > 0 {
            term["seq"] = self.seq.to_string().into();
        }
        self.seq += 1;
        (self.send)(json!({ "term": term }));
    }

    /// What's typed, in frames of at most [`CHUNK`]; kept until the node has opened the terminal.
    pub fn keys(&mut self, bytes: &[u8]) {
        if self.closed {
            return;
        }
        if !self.opened || self.reattaching.is_some() {
            let room = MAX_QUEUED.saturating_sub(self.queued.len());
            self.queued.extend_from_slice(&bytes[..bytes.len().min(room)]);
            return;
        }
        for part in bytes.chunks(CHUNK) {
            if self.signed {
                let mut b = Vec::with_capacity(part.len() + 1);
                b.push(KEYS_TAG);
                b.extend_from_slice(part);
                self.frame(&b);
            } else {
                self.frame(part);
            }
        }
    }

    /// `resize`, `keys` or `close`: sealed in a frame for a signed terminal, where core can't forge it, else as core
    /// relays it.
    pub fn control(&mut self, op: &str, fields: Value) {
        if self.closed || (self.signed && !self.opened) || self.reattaching.is_some() {
            return;
        }
        if self.signed {
            let mut m = fields.as_object().cloned().unwrap_or_default();
            m.insert("op".into(), op.into());
            let mut b = vec![CONTROL_TAG];
            b.extend(serde_json::to_vec(&Value::Object(m)).unwrap_or_default());
            self.frame(&b);
            return;
        }
        (self.send)(json!({"termCtl": {"terminal": {"id": self.id}, op: fields}}));
    }

    /// Lets an agent read or type until a time, or takes it back (`None`): only ever sealed, as the node takes it, since
    /// core mustn't be able to make one (Swift's TermControl.driver has no clear form). An unsigned terminal sends
    /// nothing; nor does one not opened yet, mid-reattach or closed. Whether it went, so the strip shows only a word the
    /// node was sent.
    pub fn driver(&mut self, to: Option<&TermDriver>) -> bool {
        if !self.signed || !self.opened || self.closed || self.reattaching.is_some() {
            return false;
        }
        let fields = match to {
            Some(d) => json!({"handle": d.handle, "until": d.until, "mode": d.mode.word()}),
            None => json!({"handle": null}),
        };
        self.control("driver", fields);
        true
    }

    /// The node said `opened`: what was typed before goes now.
    pub fn opened(&mut self) {
        self.opened = true;
        self.flush();
    }

    /// The node resumed the terminal: from now on, `epoch`'s key, counting from 0.
    pub fn resume(&mut self, epoch: u32) {
        self.sealer = Sealer::new(&epoch_key(&self.key, epoch));
        self.seq = 0;
        if self.reattaching.take().is_some() {
            self.flush();
        }
    }

    /// Closing from here: the node's (sealed, when signed), then core's own, so it records why. Nothing goes after.
    pub fn close(&mut self, reason: &str) {
        if self.closed {
            return;
        }
        if self.signed && self.opened {
            self.control("close", json!({"reason": reason}));
        }
        (self.send)(json!({"termCtl": {"terminal": {"id": self.id}, "close": {"reason": reason}}}));
        self.closed = true;
    }
}

/// The Board's input for a live terminal: its writes and resizes, sealed and sent.
struct Input(Arc<Mutex<Writer>>);

impl TermInput for Input {
    fn write(&self, bytes: &[u8]) {
        self.0.lock().unwrap().keys(bytes);
    }

    fn resize(&self, cols: u16, rows: u16) {
        self.0.lock().unwrap().control("resize", json!({"cols": cols, "rows": rows}));
    }

    fn driver(&self, to: Option<&TermDriver>) -> bool {
        self.0.lock().unwrap().driver(to)
    }
}

/// An exit code where the reason gives one (`the shell exited (0)`), else 0.
pub fn exit_code(reason: &str) -> i32 {
    reason.rsplit_once('(').and_then(|(_, n)| n.strip_suffix(')')).and_then(|n| n.trim().parse().ok()).unwrap_or(0)
}

/// How long a reattach waits for its `resumed` before typing goes on in the epoch it has (the SwiftUI app's
/// reattachWait): a node from before reattach never answers one.
pub const REATTACH_WAIT: Duration = Duration::from_secs(15);
/// What a terminal prints before its first view, kept for that view; past this, the view asks for the screen again.
const MOST_BACKLOG: usize = 256 * 1024;
/// The emulator's reset, before a screen that's drawn again whole (as the SwiftUI app does on `resumed` with `screen`).
const RESET: &[u8] = b"\x1bc";

/// Where a terminal's output goes: the view showing it, else kept until its first view.
struct Out {
    view: Option<std::sync::mpsc::Sender<TermFrame>>,
    backlog: Vec<u8>,
    overflowed: bool,
    viewed: bool,
    closed: Option<i32>,
    /// the node's last word on who may read or type: each view hears it as it comes, and a later view at once
    driver: Option<TermDriver>,
}

impl Out {
    fn bytes(&mut self, b: Vec<u8>) {
        if let Some(v) = &self.view {
            if v.send(TermFrame::Bytes(b)).is_err() {
                self.view = None; // its pane went
            }
        } else if !self.viewed {
            if self.backlog.len() + b.len() <= MOST_BACKLOG {
                self.backlog.extend(b);
            } else {
                self.overflowed = true;
            }
        }
    }

    fn driver(&mut self, d: Option<TermDriver>) {
        self.driver = d.clone();
        if let Some(v) = &self.view
            && v.send(TermFrame::Driver(d)).is_err()
        {
            self.view = None;
        }
    }

    fn close(&mut self, code: i32) {
        self.closed = Some(code);
        self.driver = None;
        if let Some(v) = self.view.take() {
            let _ = v.send(TermFrame::Closed(code));
        }
    }
}

/// One terminal opened from here, for its whole life: one reader of the node's frames and one writer, whatever views
/// come and go (the SwiftUI app's terminal outlives its views the same way). Its first view gets what it printed
/// before. A later one (its pane made again, or opened again after Done) **reattaches**: the node moves the terminal
/// to its next epoch and draws its screen again (terminals.md, "Reattaching"), so the view starts where the terminal
/// is, on the same terminal and key, with no new open. The view before it hears no more.
pub struct Hub {
    writer: Arc<Mutex<Writer>>,
    out: Arc<Mutex<Out>>,
    wait: Duration,
}

impl Hub {
    /// `incoming`: the frames the app's stream hears for it (anything else in it is skipped); `send`: the frames that
    /// go up. A frame that breaks it closes the terminal at the node too, and the screen says why.
    pub fn new(id: &str, key: &[u8; 32], epoch: u32, signed: bool, incoming: Receiver<Value>, send: Send) -> Hub {
        Hub::with_wait(id, key, epoch, signed, incoming, send, REATTACH_WAIT)
    }

    /// [`Hub::new`], waiting `wait` for a reattach's `resumed`.
    pub fn with_wait(id: &str, key: &[u8; 32], epoch: u32, signed: bool, incoming: Receiver<Value>, send: Send, wait: Duration) -> Hub {
        let writer = Arc::new(Mutex::new(Writer::new(id, key, epoch, 0, signed, send)));
        let out = Arc::new(Mutex::new(Out { view: None, backlog: vec![], overflowed: false, viewed: false, closed: None, driver: None }));
        let mut reader = Reader::new(id, key, epoch);
        let (w, o) = (writer.clone(), out.clone());
        std::thread::Builder::new()
            .name(format!("live terminal {id}"))
            .spawn(move || {
                loop {
                    let f = match incoming.recv_timeout(Duration::from_millis(100)) {
                        Ok(f) => f,
                        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                            w.lock().unwrap().tick(Instant::now());
                            continue;
                        }
                        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return,
                    };
                    match reader.take(&f, Instant::now()) {
                        Heard::Bytes(b) => o.lock().unwrap().bytes(b),
                        Heard::Opened { .. } => w.lock().unwrap().opened(),
                        Heard::Resumed(epoch, screen) => {
                            w.lock().unwrap().resume(epoch);
                            if screen {
                                o.lock().unwrap().bytes(RESET.to_vec());
                            }
                        }
                        Heard::Driver(d) => o.lock().unwrap().driver(d),
                        Heard::Closed(reason) => {
                            o.lock().unwrap().close(exit_code(&reason));
                            return;
                        }
                        Heard::Broken(why) => {
                            w.lock().unwrap().close(&why);
                            let mut o = o.lock().unwrap();
                            o.bytes(format!("\r\n\x1b[31m{why}\x1b[0m\r\n").into_bytes());
                            o.close(-1);
                            return;
                        }
                        Heard::Away | Heard::Other => {}
                    }
                }
            })
            .expect("a thread for the terminal's frames");
        Hub { writer, out, wait }
    }

    /// A view of it: its bytes from now (the first, from its start too; a later one, its screen drawn again) and
    /// where what's typed goes. One that's closed says so at once.
    pub fn view(&self) -> TerminalStream {
        let (tx, rx) = channel();
        let input: Arc<dyn TermInput> = Arc::new(Input(self.writer.clone()));
        let mut out = self.out.lock().unwrap();
        let first = !out.viewed;
        out.viewed = true;
        if let Some(code) = out.closed {
            // what it printed before it closed is still its first view's
            let before = std::mem::take(&mut out.backlog);
            if first && !before.is_empty() {
                let _ = tx.send(TermFrame::Bytes(before));
            }
            let _ = tx.send(TermFrame::Closed(code));
            return TerminalStream { frames: rx, input };
        }
        if first && !out.overflowed {
            let before = std::mem::take(&mut out.backlog);
            if !before.is_empty() {
                let _ = tx.send(TermFrame::Bytes(before));
            }
        } else {
            out.backlog = vec![];
            self.writer.lock().unwrap().reattach(Instant::now() + self.wait);
        }
        if out.driver.is_some() {
            let _ = tx.send(TermFrame::Driver(out.driver.clone()));
        }
        out.view = Some(tx);
        TerminalStream { frames: rx, input }
    }
}

/// One view of a terminal that has only one ([`Hub`] for one that's shown again).
pub fn stream(id: &str, key: &[u8; 32], epoch: u32, signed: bool, incoming: Receiver<Value>, send: Send) -> TerminalStream {
    Hub::new(id, key, epoch, signed, incoming, send).view()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The recorded session (tests/fixtures/term_session.jsonl): what a node sends an app for an agent's session,
    /// sealed by CryptoKit as the apps seal (record_term_session.swift), under a key of 32 nines.
    const RECORDED: &str = include_str!("../tests/fixtures/term_session.jsonl");
    const KEY: [u8; 32] = [9; 32];

    fn frames() -> Vec<Value> {
        RECORDED.lines().map(|l| serde_json::from_str(l).unwrap()).collect()
    }

    fn hex(b: &[u8]) -> String {
        b.iter().map(|x| format!("{x:02x}")).collect()
    }

    /// The node's known answers (node/src/terminals.rs), which Python's and CryptoKit's give too.
    #[test]
    fn the_sealing_is_the_nodes() {
        assert_eq!(nonce(TO_APP, 1), [0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 1]);
        assert_eq!(Sealer::new(&KEY).seal(TO_NODE, 5, b"ls -la\r"), "IyoYiro8KQvvsor3Pz6BdOFsIi7uBGo=");
        assert_eq!(Sealer::new(&[0; 32]).seal(TO_NODE, 0, b""), B64.encode([0x4e, 0xb9, 0x72, 0xc9, 0xa8, 0xfb, 0x3a, 0x1b, 0x38, 0x2b, 0xb4, 0xd3, 0x6f, 0x5f, 0xfa, 0xd1]));
        assert_eq!(*epoch_key(&KEY, 0), KEY);
        assert_eq!(hex(&*epoch_key(&KEY, 1)), "09f407ba72fbe37969293c0c5b86af4a6fe4bd12dd75c2245343ddd95c213ec2");
        assert_eq!(hex(&*epoch_key(&KEY, 2)), "cfb53a099f9afd3cf9c205b41af1310c6638e657f9c435bcaabe1710dc347ff3");
    }

    #[test]
    fn the_recorded_session_reads_in_turn_through_a_resume() {
        let mut r = Reader::new("term_7", &KEY, 0);
        let now = Instant::now();
        let heard: Vec<Heard> = frames().iter().map(|f| r.take(f, now)).collect();
        let text = |s: &str| Heard::Bytes(s.as_bytes().to_vec());
        assert_eq!(
            heard,
            vec![
                Heard::Opened { cols: Some(100), rows: Some(30) },
                text("\x1b[2J\x1b[H\x1b[1m> \x1b[0mVEL-47\r\n"),
                text("\x1b[32m\u{25cf}\x1b[0m Read(lib.rs)\r\n"),
                Heard::Other, // the same frame again
                Heard::Other, // term_9's
                text("  Read 977 lines\r\n"),
                Heard::Away,
                Heard::Resumed(1, true),
                text("\x1b[2J\x1b[Hback\r\n"),
                Heard::Other, // epoch 0's straggler, within the grace
                text("\x1b[32m\u{25cf}\x1b[0m Done\r\n"),
                Heard::Closed("the session ended".into()),
            ]
        );
    }

    #[test]
    fn a_frame_out_of_turn_or_under_another_key_breaks_it() {
        let f = frames();
        let mut r = Reader::new("term_7", &KEY, 0);
        let now = Instant::now();
        // the snapshot (seq 0) went missing: seq 1 comes when 0 is due
        assert!(matches!(r.take(&f[2], now), Heard::Broken(why) if why.contains("frame 1 came when 0 was due")));
        let mut other = Reader::new("term_7", &[8; 32], 0);
        assert!(matches!(other.take(&f[1], now), Heard::Broken(why) if why.contains("didn't open")));
        // a straggler after the grace is no longer one
        let mut r = Reader::new("term_7", &KEY, 0);
        for x in &f[..=8] {
            r.take(x, now);
        }
        assert!(matches!(r.take(&f[9], now + OLD_EPOCH_GRACE), Heard::Broken(_)));
        // the stream's fixtures (proto/fixtures/stream): the node's controls as core relays them
        let fixture: Value = serde_json::from_str(include_str!("../../../../proto/fixtures/stream/term_ctl.json")).unwrap();
        let mut r = Reader::new("term_7", &KEY, 0);
        let by = |name: &str| fixture["frames"].as_array().unwrap().iter().find(|x| x["name"] == name).unwrap()["typed"].clone();
        assert_eq!(r.take(&by("opened"), now), Heard::Opened { cols: Some(100), rows: Some(30) });
        assert_eq!(r.take(&by("closed"), now), Heard::Closed("the shell exited (0)".into()));
        assert_eq!(r.take(&by("closed from core"), now), Heard::Closed("gone".into()));
        assert_eq!(r.take(&by("away"), now), Heard::Away);
        assert_eq!(r.take(&by("resumed"), now), Heard::Resumed(2, true));
        assert_eq!(exit_code("the shell exited (3)"), 3);
        assert_eq!(exit_code("idle"), 0);
    }

    fn collect() -> (Send, Arc<Mutex<Vec<Value>>>) {
        let sent = Arc::new(Mutex::new(vec![]));
        let s = sent.clone();
        (Arc::new(move |v| s.lock().unwrap().push(v)), sent)
    }

    #[test]
    fn typing_waits_for_opened_then_goes_sealed_in_turn() {
        let (send, sent) = collect();
        let mut w = Writer::new("term_7", &KEY, 0, 5, false, send);
        w.keys(b"ls -la\r");
        assert!(sent.lock().unwrap().is_empty(), "nothing before the node has opened it");
        w.opened();
        w.control("resize", json!({"cols": 100, "rows": 30}));
        w.keys(b"x");
        let got = sent.lock().unwrap().clone();
        // the node's known answer: "ls -la\r" as frame 5
        assert_eq!(got[0], json!({"term": {"terminal": {"id": "term_7"}, "seq": "5", "data": "IyoYiro8KQvvsor3Pz6BdOFsIi7uBGo="}}));
        let fixture: Value = serde_json::from_str(include_str!("../../../../proto/fixtures/stream/term_ctl.json")).unwrap();
        assert_eq!(got[1], fixture["frames"][0]["typed"], "resize, as the stream's fixture has it");
        assert_eq!(Sealer::new(&KEY).open(TO_NODE, 6, got[2]["term"]["data"].as_str().unwrap()).unwrap(), b"x");
        // resumed: epoch 1's key, from 0 (seq left out, as the standard JSON leaves a 0)
        w.resume(1);
        w.keys(b"y");
        let up = sent.lock().unwrap()[3].clone();
        assert!(up["term"].get("seq").is_none());
        assert_eq!(Sealer::new(&epoch_key(&KEY, 1)).open(TO_NODE, 0, up["term"]["data"].as_str().unwrap()).unwrap(), b"y");
        w.close("closed in the app");
        w.keys(b"z");
        let got = sent.lock().unwrap().clone();
        assert_eq!(got.len(), 5, "nothing after close");
        assert_eq!(got[4], fixture["frames"][2]["typed"]);
    }

    #[test]
    fn a_signed_terminals_keys_are_tagged_and_its_controls_sealed() {
        let (send, sent) = collect();
        let mut w = Writer::new("term_7", &KEY, 0, 0, true, send);
        w.opened();
        w.keys(b"a");
        w.control("resize", json!({"cols": 80, "rows": 24}));
        let got = sent.lock().unwrap().clone();
        let s = Sealer::new(&KEY);
        assert_eq!(s.open(TO_NODE, 0, got[0]["term"]["data"].as_str().unwrap()).unwrap(), [KEYS_TAG, b'a']);
        let ctl = s.open(TO_NODE, 1, got[1]["term"]["data"].as_str().unwrap()).unwrap();
        assert_eq!(ctl[0], CONTROL_TAG);
        assert_eq!(serde_json::from_slice::<Value>(&ctl[1..]).unwrap(), json!({"op": "resize", "cols": 80, "rows": 24}));
    }

    /// The control a frame from here seals, unsealed: its tag, then its JSON.
    fn sealed_control(f: &Value, seq: u64) -> Value {
        let b = Sealer::new(&KEY).open(TO_NODE, seq, f["term"]["data"].as_str().unwrap()).unwrap();
        assert_eq!(b[0], CONTROL_TAG, "a control, not keys");
        serde_json::from_slice(&b[1..]).unwrap()
    }

    #[test]
    fn a_driver_goes_only_sealed_and_only_once_the_node_can_take_it() {
        let scene = TermDriver { handle: "scene".into(), until: 1_791_043_600, mode: DriverMode::Type };
        let panels = TermDriver { handle: "panels".into(), until: 1_791_047_200, mode: DriverMode::Read };
        let (send, sent) = collect();
        let mut w = Writer::new("term_7", &KEY, 0, 0, true, send);
        assert!(!w.driver(Some(&scene)), "not before the node has opened it: it would go nowhere");
        w.opened();
        assert!(w.driver(Some(&scene)) && w.driver(Some(&panels)) && w.driver(None));
        let got = sent.lock().unwrap().clone();
        assert_eq!(got.len(), 3, "{got:?}");
        assert!(got.iter().all(|f| f.get("termCtl").is_none()), "none in the clear");
        // node/src/terminals.rs's driver_control takes these
        assert_eq!(sealed_control(&got[0], 0), json!({"op": "driver", "handle": "scene", "until": 1_791_043_600, "mode": "type"}));
        assert_eq!(sealed_control(&got[1], 1), json!({"op": "driver", "handle": "panels", "until": 1_791_047_200, "mode": "read"}));
        assert_eq!(sealed_control(&got[2], 2), json!({"op": "driver", "handle": null}));
        // mid-reattach, and after close: nothing
        w.reattach(Instant::now() + Duration::from_secs(5));
        assert!(!w.driver(None));
        w.resume(1);
        w.close("closed in the app");
        let n = sent.lock().unwrap().len();
        assert!(!w.driver(Some(&scene)));
        assert_eq!(sent.lock().unwrap().len(), n);

        // a terminal that isn't signed: core would relay a control in the clear, so a driver sends nothing at all
        let (send, sent) = collect();
        let mut w = Writer::new("term_7", &KEY, 0, 0, false, send);
        w.opened();
        assert!(!w.driver(Some(&scene)) && !w.driver(None));
        assert!(sent.lock().unwrap().is_empty(), "no frame leaves");
    }

    #[test]
    fn the_nodes_word_on_who_drives_is_read_and_kept_for_each_view() {
        let fixture: Value = serde_json::from_str(include_str!("../../../../proto/fixtures/stream/term_ctl.json")).unwrap();
        let by = |name: &str| fixture["frames"].as_array().unwrap().iter().find(|x| x["name"] == name).unwrap()["typed"].clone();
        let scene = TermDriver { handle: "scene".into(), until: 1_791_043_600, mode: DriverMode::Type };
        let mut r = Reader::new("term_7", &KEY, 0);
        let now = Instant::now();
        assert_eq!(r.take(&by("driver"), now), Heard::Driver(Some(scene.clone())), "2026-10-03T16:06:40Z, as the node said 1791043600");
        assert_eq!(r.take(&by("driver: nobody"), now), Heard::Driver(None));
        let read = ctl("driver", json!({"agent": {"name": "panels"}, "until": "2026-10-03T16:06:40Z", "mode": "DRIVER_MODE_READ"}));
        assert_eq!(r.take(&read, now), Heard::Driver(Some(TermDriver { handle: "panels".into(), until: 1_791_043_600, mode: DriverMode::Read })));
        assert_eq!(r.take(&ctl("driver", json!({"agent": {"name": "panels"}})), now), Heard::Driver(None), "no until: nobody, as Swift reads it");
        assert_eq!(r.take(&ctl("driver", json!({"agent": {"name": ""}, "until": "2026-10-03T16:06:40Z"})), now), Heard::Driver(None));

        // kept per terminal: the view showing it hears it as it comes, a later view at once
        let (in_tx, in_rx) = channel();
        let (send, _sent) = collect();
        let hub = Hub::new("term_7", &KEY, 0, true, in_rx, send);
        in_tx.send(ctl("opened", json!({}))).unwrap();
        let first = hub.view();
        in_tx.send(by("driver")).unwrap();
        assert_eq!(first.frames.recv_timeout(Duration::from_secs(5)).unwrap(), TermFrame::Driver(Some(scene.clone())));
        let second = hub.view();
        assert_eq!(second.frames.recv_timeout(Duration::from_secs(1)).unwrap(), TermFrame::Driver(Some(scene)));
        in_tx.send(by("driver: nobody")).unwrap();
        assert_eq!(second.frames.recv_timeout(Duration::from_secs(5)).unwrap(), TermFrame::Driver(None), "taken back, or run out");
    }

    /// The whole way: the recorded frames in, the Board's stream out, what's typed sent up once opened.
    #[test]
    fn the_board_stream_from_the_recorded_frames() {
        let (in_tx, in_rx) = channel();
        let (send, sent) = collect();
        let s = stream("term_7", &KEY, 0, false, in_rx, send);
        s.input.write(b"ls -la\r");
        for f in frames() {
            in_tx.send(f).unwrap();
        }
        let mut screen = vec![];
        let mut code = None;
        while let Ok(f) = s.frames.recv_timeout(Duration::from_secs(5)) {
            match f {
                TermFrame::Bytes(b) => screen.extend(b),
                TermFrame::Closed(c) => {
                    code = Some(c);
                    break;
                }
                TermFrame::Driver(_) => {}
            }
        }
        let screen = String::from_utf8(screen).unwrap();
        assert!(screen.starts_with("\x1b[2J\x1b[H\x1b[1m> \x1b[0mVEL-47\r\n") && screen.ends_with("\x1b[0m Done\r\n"), "{screen:?}");
        assert_eq!(screen.matches("Read(lib.rs)").count(), 1, "the frame sent twice shows once");
        assert!(!screen.contains("not ours") && !screen.contains("late from before"));
        assert_eq!(code, Some(0));
        let up = sent.lock().unwrap().clone();
        assert_eq!(up.len(), 1, "typed before opened, sent once it was");
        assert_eq!(Sealer::new(&KEY).open(TO_NODE, 0, up[0]["term"]["data"].as_str().unwrap()).unwrap(), b"ls -la\r");
    }

    /// The node's frame for term_7, sealed for the app under `epoch`'s key at `seq`.
    fn node_frame(epoch: u32, seq: u64, text: &str) -> Value {
        let data = Sealer::new(&epoch_key(&KEY, epoch)).seal(TO_APP, seq, text.as_bytes());
        let mut term = json!({"terminal": {"id": "term_7"}, "data": data});
        if seq > 0 {
            term["seq"] = seq.to_string().into();
        }
        json!({ "term": term })
    }

    fn ctl(op: &str, body: Value) -> Value {
        json!({"termCtl": {"terminal": {"id": "term_7"}, op: body}})
    }

    /// What a view shows until it shows `want`.
    fn until(frames: &Receiver<TermFrame>, want: &str) -> String {
        let mut got = vec![];
        while !String::from_utf8_lossy(&got).contains(want) {
            match frames.recv_timeout(Duration::from_secs(5)) {
                Ok(TermFrame::Bytes(b)) => got.extend(b),
                other => panic!("waiting for {want:?}, got {other:?} after {:?}", String::from_utf8_lossy(&got)),
            }
        }
        String::from_utf8(got).unwrap()
    }

    fn reattaches(sent: &Arc<Mutex<Vec<Value>>>) -> usize {
        sent.lock().unwrap().iter().filter(|f| f["termCtl"].get("reattach").is_some()).count()
    }

    #[test]
    fn a_second_view_reattaches_and_starts_from_the_screen_the_node_draws_again() {
        let (in_tx, in_rx) = channel();
        let (send, sent) = collect();
        let hub = Hub::new("term_7", &KEY, 0, true, in_rx, send);
        in_tx.send(ctl("opened", json!({"cols": 80, "rows": 24}))).unwrap();
        in_tx.send(node_frame(0, 0, "before any view\r\n")).unwrap();
        std::thread::sleep(Duration::from_millis(150));
        let first = hub.view();
        until(&first.frames, "before any view");
        in_tx.send(node_frame(0, 1, "seen by the first\r\n")).unwrap();
        until(&first.frames, "seen by the first");
        assert_eq!(reattaches(&sent), 0, "the first view needs no reattach: it has everything");

        // its pane is made again (opened again after Done): the same terminal, no new open
        let second = hub.view();
        assert_eq!(reattaches(&sent), 1);
        assert_eq!(sent.lock().unwrap().last().unwrap(), &json!({"termCtl": {"terminal": {"id": "term_7"}, "reattach": {}}}),
                   "a plain control: core holds it while the node is away, and it only moves the epoch on");
        second.input.write(b"ls\r");
        second.input.resize(100, 30);
        let before = sent.lock().unwrap().len();
        assert_eq!(before, 1, "typing and resizing wait while the node moves to its next epoch");

        // the node: resumed in epoch 1 with the screen, then the screen drawn again, counting from 0
        in_tx.send(ctl("resumed", json!({"epoch": 1, "screen": true}))).unwrap();
        in_tx.send(node_frame(0, 2, "late from before\r\n")).unwrap(); // in flight under epoch 0: dropped
        in_tx.send(node_frame(1, 0, "the screen again\r\n")).unwrap();
        let got = until(&second.frames, "the screen again");
        assert!(got.starts_with("\x1bc"), "the emulator reset before the screen drawn whole: {got:?}");
        assert!(!got.contains("seen by the first") && !got.contains("late from before"), "{got:?}");
        // what was typed went up in epoch 1, from seq 0, tagged as keys
        let up = sent.lock().unwrap().clone();
        let typed = up.iter().find(|f| f.get("term").is_some()).expect("the typing, once resumed");
        assert!(typed["term"].get("seq").is_none(), "seq 0 of the new epoch");
        let plain = Sealer::new(&epoch_key(&KEY, 1)).open(TO_NODE, 0, typed["term"]["data"].as_str().unwrap()).unwrap();
        assert_eq!(plain, b"\x00ls\r");
        // the first view hears no more
        assert!(matches!(first.frames.recv_timeout(Duration::from_millis(300)), Err(std::sync::mpsc::RecvTimeoutError::Disconnected)));
    }

    #[test]
    fn a_reattach_no_node_answers_lets_typing_go_on_in_its_epoch() {
        let (in_tx, in_rx) = channel();
        let (send, sent) = collect();
        let hub = Hub::with_wait("term_7", &KEY, 0, false, in_rx, send, Duration::from_millis(200));
        in_tx.send(ctl("opened", json!({}))).unwrap();
        std::thread::sleep(Duration::from_millis(100));
        let _first = hub.view();
        let second = hub.view();
        second.input.write(b"x");
        assert_eq!(sent.lock().unwrap().len(), 1, "only the reattach, for now");
        std::thread::sleep(Duration::from_millis(600));
        let up = sent.lock().unwrap().clone();
        assert_eq!(up.len(), 2, "{up:?}");
        assert_eq!(Sealer::new(&KEY).open(TO_NODE, 0, up[1]["term"]["data"].as_str().unwrap()).unwrap(), b"x",
                   "a node from before reattach: it goes on in epoch 0");
    }

    #[test]
    fn a_view_after_it_closed_hears_so_at_once() {
        let (in_tx, in_rx) = channel();
        let (send, sent) = collect();
        let hub = Hub::new("term_7", &KEY, 0, false, in_rx, send);
        in_tx.send(ctl("opened", json!({}))).unwrap();
        in_tx.send(node_frame(0, 0, "bye\r\n")).unwrap();
        in_tx.send(ctl("closed", json!({"reason": "the shell exited (2)"}))).unwrap();
        std::thread::sleep(Duration::from_millis(150));
        // its first view still gets what it printed, then that it closed
        let v = hub.view();
        assert!(matches!(v.frames.recv_timeout(Duration::from_secs(1)), Ok(TermFrame::Bytes(ref b)) if b == b"bye\r\n"));
        assert!(matches!(v.frames.recv_timeout(Duration::from_secs(1)), Ok(TermFrame::Closed(2))));
        // a later one, only that
        let again = hub.view();
        assert!(matches!(again.frames.recv_timeout(Duration::from_secs(1)), Ok(TermFrame::Closed(2))));
        assert_eq!(reattaches(&sent), 0, "nothing asked of a terminal that's gone");
    }
}
