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
//!
//! The key never leaves this module but sealed, and nothing here logs what a frame holds.

use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use chacha20poly1305::aead::{Aead, KeyInit};
use chacha20poly1305::{ChaCha20Poly1305, Key, Nonce};
use next_board::{TermFrame, TermInput, TerminalStream};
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
    /// its node took it up again, in this epoch
    Resumed(u32),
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
        if let Some(op) = body.get("resumed") {
            return match op.get("epoch").and_then(|e| e.as_u64()).and_then(|e| u32::try_from(e).ok()) {
                Some(epoch) if epoch > self.epoch => {
                    let new = Sealer::new(&epoch_key(&self.key, epoch));
                    let old = std::mem::replace(&mut self.sealer, new);
                    self.old = Some((old, now + OLD_EPOCH_GRACE));
                    self.epoch = epoch;
                    self.next = 0;
                    Heard::Resumed(epoch)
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
            send,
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
        if !self.opened {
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
        if self.closed || (self.signed && !self.opened) {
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

    /// The node said `opened`: what was typed before goes now.
    pub fn opened(&mut self) {
        self.opened = true;
        let queued = std::mem::take(&mut self.queued);
        if !queued.is_empty() {
            self.keys(&queued);
        }
    }

    /// The node resumed the terminal: from now on, `epoch`'s key, counting from 0.
    pub fn resume(&mut self, epoch: u32) {
        self.sealer = Sealer::new(&epoch_key(&self.key, epoch));
        self.seq = 0;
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
}

/// An exit code where the reason gives one (`the shell exited (0)`), else 0.
pub fn exit_code(reason: &str) -> i32 {
    reason.rsplit_once('(').and_then(|(_, n)| n.strip_suffix(')')).and_then(|n| n.trim().parse().ok()).unwrap_or(0)
}

/// One terminal's stream from the frames the app's stream hears for it (`incoming`; anything else in it is skipped),
/// and `send` for the frames that go up. A frame that breaks it closes the terminal at the node too, and the screen
/// says why. It ends with `Closed`, or when `incoming` does.
pub fn stream(id: &str, key: &[u8; 32], epoch: u32, signed: bool, incoming: Receiver<Value>, send: Send) -> TerminalStream {
    let writer = Arc::new(Mutex::new(Writer::new(id, key, epoch, 0, signed, send)));
    let mut reader = Reader::new(id, key, epoch);
    let (tx, rx) = channel();
    let w = writer.clone();
    std::thread::Builder::new()
        .name(format!("live terminal {id}"))
        .spawn(move || {
            while let Ok(f) = incoming.recv() {
                let out = match reader.take(&f, Instant::now()) {
                    Heard::Bytes(b) => TermFrame::Bytes(b),
                    Heard::Opened { .. } => {
                        w.lock().unwrap().opened();
                        continue;
                    }
                    Heard::Resumed(epoch) => {
                        w.lock().unwrap().resume(epoch);
                        continue;
                    }
                    Heard::Closed(reason) => {
                        let _ = tx.send(TermFrame::Closed(exit_code(&reason)));
                        return;
                    }
                    Heard::Broken(why) => {
                        w.lock().unwrap().close(&why);
                        let _ = tx.send(TermFrame::Bytes(format!("\r\n\x1b[31m{why}\x1b[0m\r\n").into_bytes()));
                        let _ = tx.send(TermFrame::Closed(-1));
                        return;
                    }
                    Heard::Away | Heard::Other => continue,
                };
                if tx.send(out).is_err() {
                    return;
                }
            }
        })
        .expect("a thread for the terminal's frames");
    TerminalStream { frames: rx, input: Arc::new(Input(writer)) }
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
                Heard::Resumed(1),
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
        assert_eq!(r.take(&by("resumed"), now), Heard::Resumed(2));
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
}
