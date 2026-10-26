//! Call panes' sound (docs/dev/call.md; James, thread 17032 [17048]; VOICE-5): the agents' voices from a voice
//! extension down to the app that opened the pane, and its mic up, sealed under the pane's key, on a direct path
//! only and never through core. The pane itself (its open, its extension, its close) is extensions/panes.rs's;
//! the listener, iroh and the attach are terminals' (direct.rs, irohpaths.rs), as a video pane's are (video.rs).
//!
//! - **The key:** a fresh one the app sealed to this machine as a video pane's, kind `call`, in an open one of the
//!   person's devices signed (both checked by [`crate::terminals::Terminals::pane_key`]). Its attach key is
//!   HKDF-SHA256 of it, no salt, info `pointman-call-attach-v1`, at `ws://…/call` or iroh ALPN `pointman/call/1`.
//! - **After `call_attached`, both ways are binary:** a sealed frame is one binary WebSocket message, or on iroh a
//!   4-byte big-endian length and its bytes; an empty one is a ping, answered with one. The nonce is the
//!   direction (u32) then its seq (u64), big-endian, each direction with a count of its own from 0: `2` the
//!   voices down, `3` the mic up, `4` events down, `5` controls up. No associated data.
//! - **Down:** the extension's `pane.audio {captured_ms, opus}` sealed as `captured_ms (u64) ‖ seq (u64) ‖ the
//!   packet`, and its `pane.event {event}` as the event's JSON, each sealed once and queued on every path
//!   attached, events ahead of sound. The extension paces its sound (one 20 ms packet every 20 ms, as a sound
//!   card takes it): each path keeps [`SOUND_KEPT`] of it, the oldest going past that, never newest-wins (a gap
//!   in a voice is heard). Sound with no path attached goes nowhere and spends no seq; events wait for the next
//!   path then (the last [`HELD_EVENTS`]), so an app that attaches hears who's in the call.
//! - **Barge-in:** the extension's `pane.flush` drops every path's queued sound at once, then sends `{"kind":
//!   "flush", "through": <the last sound seq>}` (no `through` before any went). Sound, events and flushes come
//!   off the extension's reading task in the order it sent them (extensions/host.rs), so a flush never drops
//!   sound sent after it.
//! - **Up:** the app seals each mic packet and control once and sends the same bytes on every path; the node
//!   takes each seq once, in order, and drops one at or below the last it took. The mic goes to the extension as
//!   `pane.mic {seq, captured_ms, opus}`, a control (`mute`, `hand`) as `pane.input {seq, event}`.
//! - **A frame that doesn't open** under the key, direction and seq its nonce says, or that isn't the app's to
//!   send, ends its path (not the pane), as does anything that isn't a frame.
//! - **Shares** (docs/dev/call-video.md, VOICE-33): `6` a share frame up, `7` one down, each sealed as `captured_ms
//!   (u64) ‖ seq (u64) ‖ share_no (u16) ‖ width (u16) ‖ height (u16) ‖ one JPEG`, at most [`MAX_SHARE`] on the wire.
//!   Up, each seq is taken once and in order, and goes to the pane's hosted call (calls.rs), which drops (and this
//!   counts) one whose share_no isn't a share of the pane's person; one over [`MAX_SHARE`] or with share_no 0 ends
//!   the path. Its time on the node's clock is its captured_ms plus the smallest arrival minus captured seen on the
//!   pane (one device, one clock, whichever path). Down, the call seals each frame again under every other pane's
//!   key with that pane's own direction-7 seq; each path keeps the newest of each share, after events and sound.
//! - **Paths:** at most [`video::PER_PANE`] a pane, the oldest going for a ninth; one that hears nothing for
//!   [`video::SILENT`] is dropped; with none for 60 s the pane closes (`no_viewer`, panes.rs). Its `closed` says
//!   `bytes_down` (what its paths wrote) and `bytes_up` (what they read), on the wire.

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, SystemTime};

use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use chacha20poly1305::aead::{Aead, AeadInPlace, KeyInit};
use chacha20poly1305::{ChaCha20Poly1305, Key, Nonce};
use serde_json::{json, Value};
use tokio::sync::{mpsc, watch, Notify};
use tokio::time::Instant;
use tokio_tungstenite::tungstenite::Bytes;
use tracing::{debug, info, warn};

use crate::direct::{self, Conn, Heard, Newest, Ordered, Proto, Wire};
use crate::extensions::wire::{self, pane_audio_request, PaneAudioRequest, PaneEventRequest, PaneMicRequest};
use crate::terminals::nonce;
use crate::video::{self, Event, Reachable};

/// The nonce's directions: the voices (node to app, sealed as a video pane's sound), the mic (app to node),
/// events (node to app) and controls (app to node).
pub const TO_APP_SOUND: u32 = video::TO_APP_SOUND;
pub const TO_NODE_SOUND: u32 = 3;
pub const TO_APP_EVENT: u32 = 4;
pub const TO_NODE_CONTROL: u32 = 5;
/// A share frame up (the sharer's app to the node), and one down (the node to every other app in the call).
pub const TO_NODE_SHARE: u32 = 6;
pub const TO_APP_SHARE: u32 = 7;
/// A share frame on the wire at most, nonce and tag included (directions 6 and 7; the rest stay at
/// [`direct::MAX_MESSAGE`]): its JPEG at most this less [`SHARE_HEAD`] and 28.
pub const MAX_SHARE: usize = direct::MAX_CALL_FRAME;
/// A share frame's head, sealed before its JPEG: captured_ms, seq, share_no, width, height.
pub const SHARE_HEAD: usize = 22;
/// The most one Opus packet may be (libopus's own largest).
pub const MAX_OPUS: usize = 4000;
/// An event, as JSON, at most; and a control.
pub const MAX_EVENT: usize = 64 << 10;
const MAX_CONTROL: usize = 4 << 10;
/// The controls an app sends, passed on to the extension; any other kind is taken and dropped.
const CONTROLS: [&str; 2] = ["mute", "hand"];
/// Sound a path keeps waiting, by its times, and at most this many packets of it: past either the oldest go.
pub const SOUND_KEPT: Duration = Duration::from_millis(500);
const SOUND_MOST: usize = 256;
/// Events waiting on a path, at most (the oldest go: a path that far behind is dropped soon anyway).
const EVENTS_MOST: usize = 256;
/// Events kept while no path is attached, for the next one.
pub const HELD_EVENTS: usize = 64;
/// A line about what the extension sent that couldn't go, at most this often.
const WARN_EVERY: Duration = Duration::from_secs(5);

/// A share frame from the app, opened, for its hosted call (calls.rs).
#[derive(Debug, Clone, PartialEq)]
pub struct Shared {
    pub no: u16,
    /// As the sharer's device stamped it (Unix ms on its clock), passed on as it came.
    pub captured_ms: u64,
    /// The same on the node's clock.
    pub at_ms: i64,
    pub width: u16,
    pub height: u16,
    pub jpeg: Bytes,
}

/// Where a pane's share frames go (its hosted call's): true when it took one, false when the frame's share_no isn't
/// a share of the pane's person.
pub type ShareTo = Arc<dyn Fn(Shared) -> bool + Send + Sync>;

/// A share frame's plain bytes, before sealing.
pub fn share_plain(captured_ms: u64, seq: u64, no: u16, width: u16, height: u16, jpeg: &[u8]) -> Vec<u8> {
    let mut plain = Vec::with_capacity(SHARE_HEAD + jpeg.len());
    plain.extend_from_slice(&captured_ms.to_be_bytes());
    plain.extend_from_slice(&seq.to_be_bytes());
    plain.extend_from_slice(&no.to_be_bytes());
    plain.extend_from_slice(&width.to_be_bytes());
    plain.extend_from_slice(&height.to_be_bytes());
    plain.extend_from_slice(jpeg);
    plain
}

fn now_ms() -> i64 {
    SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)
}

/// One frame on the wire: `nonce ‖ ciphertext ‖ tag`, `plain` sealed under the pane's key.
pub fn seal(cipher: &ChaCha20Poly1305, direction: u32, seq: u64, plain: &[u8]) -> Vec<u8> {
    let n = nonce(direction, seq);
    let mut out = Vec::with_capacity(12 + plain.len() + 16);
    out.extend_from_slice(&n);
    out.extend_from_slice(plain);
    let tag =
        cipher.encrypt_in_place_detached(Nonce::from_slice(&n), b"", &mut out[12..]).expect("sealing never fails");
    out.extend_from_slice(&tag);
    out
}

struct CPath {
    n: u64,
    events: Arc<Ordered<Bytes>>,
    sound: Arc<Ordered<Bytes>>,
    shares: Arc<Newest<u16, Bytes>>,
    sent: Arc<AtomicU64>,
    kill: Arc<Notify>,
}

#[derive(Default)]
struct Paths {
    list: Vec<CPath>,
    /// Paths attached so far, which numbers them.
    count: u64,
    /// The next sound's seq, and the next event's.
    next_sound: u64,
    next_event: u64,
    /// The next share frame's seq (direction 7).
    next_share: u64,
    /// The last mic and control seqs taken from the app.
    last_mic: Option<u64>,
    last_control: Option<u64>,
    /// Share frames a newer one replaced on a path before it was written.
    shares_replaced: u64,
    /// Events sealed while no path was attached, for the next one.
    held: VecDeque<Bytes>,
    /// Bytes sent on paths that have gone.
    gone: u64,
    /// Sound that went before a slow path wrote it.
    sound_dropped: u64,
}

/// The app's share frames, as taken. Held while one goes to the call, so they go in order whichever path brings them.
#[derive(Default)]
struct SharesUp {
    last: Option<u64>,
    /// The smallest arrival minus captured_ms seen (ms): the device's clock to the node's.
    offset: Option<i64>,
    /// Ones the call didn't take (not a share of this pane's person's).
    refused: u64,
}

/// One call pane's sound and paths.
pub struct Call {
    pub id: String,
    cipher: ChaCha20Poly1305,
    attach: [u8; 32],
    paths: Mutex<Paths>,
    events: mpsc::UnboundedSender<Event>,
    closed: watch::Sender<bool>,
    /// What its paths read, on the wire.
    up: AtomicU64,
    /// When a line about what the extension sent was last logged, and how many weren't since.
    warned: Mutex<(Option<Instant>, u64)>,
    /// Where its share frames go: its hosted call's (none: they're refused).
    share_to: OnceLock<ShareTo>,
    shares_up: Mutex<SharesUp>,
}

impl Call {
    pub fn new(id: &str, key: &[u8; 32]) -> (Arc<Call>, mpsc::UnboundedReceiver<Event>) {
        let (events, rx) = mpsc::unbounded_channel();
        let call = Call {
            id: id.to_string(),
            cipher: ChaCha20Poly1305::new(Key::from_slice(key)),
            attach: direct::attach_key_for(Proto::Call, key),
            paths: Mutex::default(),
            events,
            closed: watch::Sender::new(false),
            up: AtomicU64::new(0),
            warned: Mutex::new((None, 0)),
            share_to: OnceLock::new(),
            shares_up: Mutex::default(),
        };
        (Arc::new(call), rx)
    }

    /// How many paths are attached.
    pub fn attached(&self) -> usize {
        self.paths.lock().unwrap().list.len()
    }

    /// The bytes its paths wrote so far, and read.
    pub fn bytes_down(&self) -> u64 {
        let p = self.paths.lock().unwrap();
        p.gone + p.list.iter().map(|v| v.sent.load(Ordering::Relaxed)).sum::<u64>()
    }

    pub fn bytes_up(&self) -> u64 {
        self.up.load(Ordering::Relaxed)
    }

    /// Sound that went before a slow path wrote it, so far.
    pub fn sound_dropped(&self) -> u64 {
        self.paths.lock().unwrap().sound_dropped
    }

    /// Share frames up its call didn't take, and ones down a newer one replaced before a path wrote them, so far.
    pub fn shares_dropped(&self) -> (u64, u64) {
        let refused = self.shares_up.lock().unwrap().refused;
        (refused, self.paths.lock().unwrap().shares_replaced)
    }

    /// Where its share frames go from now on: its hosted call's.
    pub fn share_to(&self, to: ShareTo) {
        let _ = self.share_to.set(to);
    }

    /// Someone else's share frame, for this pane's device: sealed under its key as its next direction-7 seq, and the
    /// newest of its share on every path (one waiting there goes for it). Its seq, or None with no path attached
    /// (it goes nowhere, and spends no seq).
    pub fn send_share(&self, f: &Shared) -> Option<u64> {
        let mut paths = self.paths.lock().unwrap();
        if paths.list.is_empty() {
            return None;
        }
        let seq = paths.next_share;
        paths.next_share += 1;
        let plain = share_plain(f.captured_ms, seq, f.no, f.width, f.height, &f.jpeg);
        let sealed = Bytes::from(seal(&self.cipher, TO_APP_SHARE, seq, &plain));
        let replaced = paths.list.iter().filter(|path| path.shares.put(f.no, sealed.clone())).count();
        paths.shares_replaced += replaced as u64;
        Some(seq)
    }

    /// A share ended: its frames still waiting on every path go.
    pub fn unshare(&self, no: u16) {
        for path in &self.paths.lock().unwrap().list {
            path.shares.remove(&no);
        }
    }

    pub fn is_closed(&self) -> bool {
        *self.closed.borrow()
    }

    /// Closed: its paths end.
    pub fn close(&self) {
        self.closed.send_replace(true);
    }

    /// Where the node can be reached now, for the pane to tell core.
    pub fn reach(&self, direct: Value) {
        let _ = self.events.send(Event::Reach(direct));
    }

    /// The extension's `pane.audio {captured_ms, opus}` (one packet, at most [`MAX_OPUS`]), sealed as the next
    /// sound seq and queued, in order, on every path. Its seq, or None with no path attached (it goes nowhere, and
    /// spends no seq).
    pub fn send_sound(&self, p: &PaneAudioRequest) -> Result<Option<u64>, String> {
        let Some(pane_audio_request::Sound::Opus(opus)) = &p.sound else { return Err("it has no opus".into()) };
        let captured = u64::try_from(p.captured_ms).map_err(|_| "captured_ms isn't a time in ms")?;
        if opus.is_empty() || opus.len() > MAX_OPUS {
            return Err(format!("its opus is empty or over {MAX_OPUS} bytes: one 20 ms packet is"));
        }
        let mut paths = self.paths.lock().unwrap();
        if paths.list.is_empty() {
            return Ok(None);
        }
        let seq = paths.next_sound;
        paths.next_sound += 1;
        let sealed = Bytes::from(video::seal_sound(&self.cipher, seq, captured, opus));
        let mut gone = 0;
        for path in &paths.list {
            gone += path.sound.push(captured, sealed.clone(), SOUND_KEPT.as_millis() as u64, SOUND_MOST);
        }
        paths.sound_dropped += gone as u64;
        Ok(Some(seq))
    }

    /// The extension's `pane.event {event}`: an object with a `kind` (never `flush`, the node's own), at most
    /// [`MAX_EVENT`] as JSON, sealed as the next event seq and queued on every path, or held for the next one.
    /// Its seq.
    pub fn send_event(&self, p: &PaneEventRequest) -> Result<u64, String> {
        let event = p.event.as_option().ok_or("its event isn't an object")?;
        match event.fields.get("kind").and_then(|k| match k.kind.as_ref() {
            Some(buffa_types::google::protobuf::value::Kind::StringValue(s)) => Some(s.as_str()),
            _ => None,
        }) {
            Some(k) if !k.is_empty() && k != "flush" => {}
            Some("flush") => return Err("flush is the node's own: pane.flush asks for one".into()),
            _ => return Err("its event has no kind".into()),
        }
        let plain = serde_json::to_string(event).map_err(|e| format!("its event: {e}"))?;
        if plain.len() > MAX_EVENT {
            return Err(format!("its event is over {} KiB", MAX_EVENT >> 10));
        }
        let mut paths = self.paths.lock().unwrap();
        Ok(self.queue_event(&mut paths, plain.as_bytes()))
    }

    /// One of the node's own events (calls.rs) as its JSON is, not through a Struct, whose numbers are all doubles:
    /// a `share` event's `no` goes as 7, not 7.0. An object with a `kind`, at most [`MAX_EVENT`]. Its seq.
    pub fn send_as_is(&self, e: &Value) -> Result<u64, String> {
        if e["kind"].as_str().is_none_or(|k| k.is_empty() || k == "flush") {
            return Err("its event has no kind, or is the node's flush".into());
        }
        let plain = e.to_string();
        if plain.len() > MAX_EVENT {
            return Err(format!("its event is over {} KiB", MAX_EVENT >> 10));
        }
        let mut paths = self.paths.lock().unwrap();
        Ok(self.queue_event(&mut paths, plain.as_bytes()))
    }

    /// The extension's `pane.flush`, a barge-in: every path's queued sound goes at once, then the `flush` event
    /// says the last sound seq sealed (none before any was). The flush's event seq.
    pub fn flush(&self) -> u64 {
        let mut paths = self.paths.lock().unwrap();
        for path in &paths.list {
            path.sound.clear();
        }
        let event = match paths.next_sound {
            0 => json!({"kind": "flush"}),
            n => json!({"kind": "flush", "through": n - 1}),
        };
        self.queue_event(&mut paths, event.to_string().as_bytes())
    }

    fn queue_event(&self, p: &mut Paths, plain: &[u8]) -> u64 {
        let seq = p.next_event;
        p.next_event += 1;
        let sealed = Bytes::from(seal(&self.cipher, TO_APP_EVENT, seq, plain));
        if p.list.is_empty() {
            p.held.push_back(sealed);
            if p.held.len() > HELD_EVENTS {
                p.held.pop_front();
            }
            return seq;
        }
        for path in &p.list {
            path.events.push(0, sealed.clone(), u64::MAX, EVENTS_MOST);
        }
        seq
    }

    /// For other modules' tests: a path's events and share frames as a device would read them, attached now.
    #[cfg(test)]
    pub(crate) fn path_for_test(&self) -> TestPath {
        let (events, shares) = (Arc::<Ordered<Bytes>>::default(), Arc::<Newest<u16, Bytes>>::default());
        self.attach_path(events.clone(), Arc::default(), shares.clone(), Arc::default()).expect("open");
        TestPath { cipher: self.cipher.clone(), events, shares }
    }

    /// For other modules' tests: a 2×1 share frame up from this pane's device, sealed under its key, as a path takes it.
    #[cfg(test)]
    pub(crate) fn share_up_for_test(&self, seq: u64, no: u16, captured_ms: u64, jpeg: &[u8]) -> Result<(), String> {
        self.take(&seal(&self.cipher, TO_NODE_SHARE, seq, &share_plain(captured_ms, seq, no, 2, 1, jpeg)))
    }

    /// For other modules' tests: the events held for the next path, opened (none is attached in a test).
    #[cfg(test)]
    pub(crate) fn held_for_test(&self) -> Vec<Value> {
        let p = self.paths.lock().unwrap();
        p.held
            .iter()
            .map(|b| {
                let plain = self.cipher.decrypt(Nonce::from_slice(&b[..12]), &b[12..]).expect("sealed under its key");
                serde_json::from_slice(&plain).expect("an event is JSON")
            })
            .collect()
    }

    /// Something the extension sent that couldn't go: a line, at most once every [`WARN_EVERY`] (the next says
    /// how many weren't logged).
    pub fn refuse(&self, ext: &str, method: &str, why: &str) {
        let quiet = {
            let mut w = self.warned.lock().unwrap();
            if w.0.is_some_and(|t| t.elapsed() < WARN_EVERY) {
                w.1 += 1;
                return;
            }
            w.0 = Some(Instant::now());
            std::mem::take(&mut w.1)
        };
        let more = if quiet > 0 { format!(" ({quiet} more not logged)") } else { String::new() };
        warn!("call {}: {ext}'s {method} dropped: {why}{more}", self.id);
    }

    /// A path just attached, given the events held while none was; past [`video::PER_PANE`], the oldest goes.
    /// None once the pane's closed.
    fn attach_path(
        &self,
        events: Arc<Ordered<Bytes>>,
        sound: Arc<Ordered<Bytes>>,
        shares: Arc<Newest<u16, Bytes>>,
        sent: Arc<AtomicU64>,
    ) -> Option<(u64, Arc<Notify>)> {
        let mut p = self.paths.lock().unwrap();
        if self.is_closed() {
            return None;
        }
        if p.list.len() >= video::PER_PANE {
            if let Some(oldest) = p.list.iter().map(|v| v.n).min() {
                info!("call {}: path {oldest} goes for a new one ({} at most)", self.id, video::PER_PANE);
                self.remove(&mut p, oldest);
            }
        }
        for held in std::mem::take(&mut p.held) {
            events.push(0, held, u64::MAX, EVENTS_MOST);
        }
        p.count += 1;
        let (n, kill) = (p.count, Arc::new(Notify::new()));
        p.list.push(CPath { n, events, sound, shares, sent, kill: kill.clone() });
        let _ = self.events.send(Event::Viewers(p.list.len()));
        Some((n, kill))
    }

    /// Path `n` gone, or sent away (nothing when it's gone already).
    fn drop_path(&self, n: u64) {
        let mut p = self.paths.lock().unwrap();
        self.remove(&mut p, n);
    }

    fn remove(&self, p: &mut Paths, n: u64) {
        let Some(i) = p.list.iter().position(|v| v.n == n) else { return };
        let path = p.list.remove(i);
        path.kill.notify_one();
        p.gone += path.sent.load(Ordering::Relaxed);
        let _ = self.events.send(Event::Viewers(p.list.len()));
    }

    /// A frame from the app (not a ping): the mic, a control or a share frame, opened under the key and the
    /// direction and seq its nonce says, each seq taken once and in order (the app sends the same bytes on every
    /// path). Why not, and the path goes.
    fn take(&self, wire: &[u8]) -> Result<(), String> {
        if wire.len() < 12 + 16 {
            return Err(format!("a frame of {} bytes, shorter than its nonce and tag", wire.len()));
        }
        let direction = u32::from_be_bytes(wire[..4].try_into().expect("4 bytes"));
        let seq = u64::from_be_bytes(wire[4..12].try_into().expect("8 bytes"));
        let most = match direction {
            TO_NODE_SHARE => MAX_SHARE,
            TO_NODE_SOUND | TO_NODE_CONTROL => direct::MAX_MESSAGE,
            TO_APP_SOUND | TO_APP_EVENT | TO_APP_SHARE => {
                return Err(format!("direction {direction} is the node's own"))
            }
            _ => return Err(format!("direction {direction} isn't a call's")),
        };
        if wire.len() > most {
            return Err(format!("a frame of {} bytes (direction {direction}): over {} KiB", wire.len(), most >> 10));
        }
        let plain = self
            .cipher
            .decrypt(Nonce::from_slice(&wire[..12]), &wire[12..])
            .map_err(|_| format!("a frame (direction {direction}, seq {seq}) that doesn't open under the key"))?;
        if direction == TO_NODE_SHARE {
            return self.take_share(seq, plain);
        }
        if direction == TO_NODE_SOUND {
            if plain.len() <= 16 || plain.len() > 16 + MAX_OPUS {
                return Err(format!("mic {seq}: {} bytes, not captured_ms, seq and one packet", plain.len()));
            }
            if u64::from_be_bytes(plain[8..16].try_into().expect("8 bytes")) != seq {
                return Err(format!("mic {seq}: the seq inside isn't its nonce's"));
            }
            let mut p = self.paths.lock().unwrap();
            if p.last_mic.is_some_and(|l| seq <= l) {
                return Ok(()); // another path's copy, or late
            }
            p.last_mic = Some(seq);
            let captured = u64::from_be_bytes(plain[..8].try_into().expect("8 bytes"));
            let mic = PaneMicRequest {
                pane: wire::pane_id(&self.id).into(),
                seq: seq as i64,
                captured_ms: captured as i64,
                opus: plain[16..].to_vec(),
                ..Default::default()
            };
            let _ = self.events.send(Event::Mic(mic));
            return Ok(());
        }
        if plain.len() > MAX_CONTROL {
            return Err(format!("control {seq}: over {} KiB", MAX_CONTROL >> 10));
        }
        let event: Value = serde_json::from_slice(&plain).map_err(|_| format!("control {seq}: not JSON"))?;
        if !event.is_object() {
            return Err(format!("control {seq}: not an object"));
        }
        let mut p = self.paths.lock().unwrap();
        if p.last_control.is_some_and(|l| seq <= l) {
            return Ok(());
        }
        p.last_control = Some(seq);
        drop(p);
        match event["kind"].as_str() {
            Some(k) if CONTROLS.contains(&k) => {
                let _ = self.events.send(Event::Control(seq, wire::input_of(&event)));
            }
            k => debug!("call {}: control {seq} of kind {k:?} dropped", self.id),
        }
        Ok(())
    }

    /// A share frame from the app, opened: on to its call, on the node's clock, once and in order.
    fn take_share(&self, seq: u64, plain: Vec<u8>) -> Result<(), String> {
        if plain.len() <= SHARE_HEAD {
            let n = plain.len();
            return Err(format!("share {seq}: {n} bytes, not captured_ms, seq, share_no, width, height and a JPEG"));
        }
        let u16_at = |i: usize| u16::from_be_bytes(plain[i..i + 2].try_into().expect("2 bytes"));
        if u64::from_be_bytes(plain[8..16].try_into().expect("8 bytes")) != seq {
            return Err(format!("share {seq}: the seq inside isn't its nonce's"));
        }
        let (no, width, height) = (u16_at(16), u16_at(18), u16_at(20));
        if no == 0 {
            return Err(format!("share {seq}: share_no 0"));
        }
        let captured_ms = u64::from_be_bytes(plain[..8].try_into().expect("8 bytes"));
        let captured = i64::try_from(captured_ms).unwrap_or(i64::MAX);
        // held until the call has it: a later seq on a quicker path waits for this one
        let mut up = self.shares_up.lock().unwrap();
        // every copy counts for the clock: the one on the quickest path is the closest
        let off = now_ms().saturating_sub(captured);
        let offset = up.offset.map_or(off, |o| o.min(off));
        up.offset = Some(offset);
        if up.last.is_some_and(|l| seq <= l) {
            return Ok(()); // another path's copy, or late
        }
        up.last = Some(seq);
        let jpeg = Bytes::from(plain).slice(SHARE_HEAD..);
        let f = Shared { no, captured_ms, at_ms: captured.saturating_add(offset), width, height, jpeg };
        if !self.share_to.get().is_some_and(|to| to(f)) {
            up.refused += 1;
            let n = up.refused;
            debug!("call {}: share frame {seq} for share {no}, not this person's: dropped ({n} so far)", self.id);
        }
        Ok(())
    }
}

/// For other modules' tests: what a device reads on one path.
#[cfg(test)]
pub(crate) struct TestPath {
    cipher: ChaCha20Poly1305,
    events: Arc<Ordered<Bytes>>,
    shares: Arc<Newest<u16, Bytes>>,
}

#[cfg(test)]
impl TestPath {
    /// The events written so far, opened.
    pub(crate) fn events(&self) -> Vec<Value> {
        std::iter::from_fn(|| self.events.pop())
            .map(|b| {
                let plain = self.cipher.decrypt(Nonce::from_slice(&b[..12]), &b[12..]).expect("sealed under its key");
                serde_json::from_slice(&plain).expect("an event is JSON")
            })
            .collect()
    }

    /// The share frames written so far, opened: each's seq, share_no and JPEG.
    pub(crate) fn shares(&self) -> Vec<(u64, u16, Vec<u8>)> {
        std::iter::from_fn(|| self.shares.pop())
            .map(|b| {
                assert_eq!(u32::from_be_bytes(b[..4].try_into().unwrap()), TO_APP_SHARE);
                let plain = self.cipher.decrypt(Nonce::from_slice(&b[..12]), &b[12..]).expect("sealed under its key");
                let seq = u64::from_be_bytes(plain[8..16].try_into().unwrap());
                (seq, u16::from_be_bytes([plain[16], plain[17]]), plain[SHARE_HEAD..].to_vec())
            })
            .collect()
    }
}

impl Reachable for Call {
    fn reach(&self, direct: Value) {
        Call::reach(self, direct)
    }

    fn is_closed(&self) -> bool {
        Call::is_closed(self)
    }
}

/// The call panes open on this node, for their paths to find.
#[derive(Default)]
pub struct Calls {
    open: Mutex<HashMap<String, Arc<Call>>>,
}

impl Calls {
    pub fn add(&self, call: Arc<Call>) {
        self.open.lock().unwrap().insert(call.id.clone(), call);
    }

    pub fn remove(&self, id: &str) {
        self.open.lock().unwrap().remove(id);
    }

    pub fn is_empty(&self) -> bool {
        self.open.lock().unwrap().is_empty()
    }

    pub fn all(&self) -> Vec<Arc<Call>> {
        self.open.lock().unwrap().values().cloned().collect()
    }

    /// A path for a call pane, whatever carries it: attached as direct.rs says by `deadline`, then events and
    /// sound out and the app's frames in until it drops, falls silent, sends something that isn't its frame, is
    /// sent away, or the pane closes.
    pub async fn run_path(&self, mut wire: Wire, peer: String, deadline: Instant, _conn: Conn) {
        let find = |id: &str| {
            let call = self.open.lock().unwrap().get(id).cloned().filter(|c| !c.is_closed())?;
            let key = call.attach;
            Some((call, key))
        };
        // why a call's path didn't attach, at info: a device that can't reach its call is what this log is for
        // (VOICE-22: James's first call, whose log couldn't say whether his phone had tried)
        let (call, attached) =
            match tokio::time::timeout_at(deadline, direct::attach_or_why(&mut wire, Proto::Call, find)).await {
                Ok(Ok(found)) => found,
                Ok(Err(why)) => return info!("call paths: {peer} didn't attach: {why}"),
                Err(_) => return info!("call paths: {peer} sent no attach in {} s", direct::ATTACH_WITHIN.as_secs()),
            };
        let _ = wire.tx.send(attached.into());
        let Some((n, kill)) =
            call.attach_path(wire.events.clone(), wire.sound.clone(), wire.shares.clone(), wire.sent.clone())
        else {
            debug!("call {}: {peer} turned away", call.id);
            return;
        };
        info!("call {}: path {n} attached from {peer}", call.id);
        if let Some(attached) = wire.on_attach.take() {
            attached();
        }
        let mut closed = call.closed.subscribe();
        let heard = Mutex::new(Instant::now());
        let (frames, id) = (wire.frames.clone(), call.id.as_str());
        let reader = async {
            while let Some(h) = wire.rx.recv().await {
                *heard.lock().unwrap() = Instant::now();
                let b = match h {
                    Heard::Alive => continue,
                    Heard::Binary(b) => b,
                    Heard::Text(_) => return debug!("call {id}: path {n} sent text after attaching"),
                };
                call.up.fetch_add(b.len() as u64, Ordering::Relaxed);
                if b.is_empty() {
                    // a ping, answered with an empty frame, unless one waits to go already
                    frames.put_if_empty(Bytes::new());
                    continue;
                }
                if let Err(why) = call.take(&b) {
                    return warn!("call {id}: path {n} dropped: {why}");
                }
            }
        };
        let silence = async {
            let mut every = tokio::time::interval(Duration::from_secs(1));
            loop {
                every.tick().await;
                if heard.lock().unwrap().elapsed() >= video::SILENT {
                    warn!("call {id}: path {n} silent for {} s: dropped", video::SILENT.as_secs());
                    return;
                }
            }
        };
        tokio::select! {
            _ = reader => {}
            _ = silence => {}
            _ = kill.notified() => {}
            _ = closed.wait_for(|c| *c) => {}
        }
        call.drop_path(n);
        debug!("call {id}: path {n} from {peer} closed");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(b: &[u8]) -> String {
        b.iter().map(|x| format!("{x:02x}")).collect()
    }

    fn open(key: &[u8; 32], wire: &[u8]) -> (u32, u64, Vec<u8>) {
        let cipher = ChaCha20Poly1305::new(Key::from_slice(key));
        let plain = cipher.decrypt(Nonce::from_slice(&wire[..12]), &wire[12..]).expect("it opens with the key");
        (u32::from_be_bytes(wire[..4].try_into().unwrap()), u64::from_be_bytes(wire[4..12].try_into().unwrap()), plain)
    }

    fn snd(v: &Value) -> PaneAudioRequest {
        wire::decode(v.clone()).unwrap_or_default()
    }

    fn evt(v: &Value) -> PaneEventRequest {
        wire::decode(v.clone()).unwrap_or_default()
    }

    fn sound(at: u64) -> Value {
        json!({"pane": {"value": "pane_1"}, "capturedMs": at.to_string(), "opus": B64.encode([0xfc, 0xff, 0xfe])})
    }

    fn event(kind: &str) -> Value {
        json!({"pane": {"value": "pane_1"}, "event": {"kind": kind, "handle": "cairn"}})
    }

    /// A path's queues, as a wire's.
    fn path(call: &Call) -> (u64, Arc<Ordered<Bytes>>, Arc<Ordered<Bytes>>) {
        let (e, s) = (Arc::<Ordered<Bytes>>::default(), Arc::<Ordered<Bytes>>::default());
        let (n, _) = call.attach_path(e.clone(), s.clone(), Arc::default(), Arc::default()).unwrap();
        (n, e, s)
    }

    fn drain(q: &Ordered<Bytes>) -> Vec<Bytes> {
        std::iter::from_fn(|| q.pop()).collect()
    }

    /// The known answers in docs/dev/call.md, for the apps to check theirs against: key 0…31.
    #[test]
    fn frames_on_the_wire_are_the_docs_vectors() {
        let key: [u8; 32] = std::array::from_fn(|i| i as u8);
        let cipher = ChaCha20Poly1305::new(Key::from_slice(&key));
        // the voices: direction 2, seq 7, captured_ms 1760576400123, a 3-byte packet
        let wire = video::seal_sound(&cipher, 7, 1_760_576_400_123, &[0xfc, 0xff, 0xfe]);
        assert_eq!(hex(&wire[..12]), "000000020000000000000007");
        assert_eq!(
            hex(&wire),
            "000000020000000000000007f82b23073b441d4d3289693023f6173218741c40ba5e893e219f810112a3c501791ee1",
            "the vector in docs/dev/call.md (from Python's cryptography)"
        );
        // an event: direction 4, seq 0
        let wire = seal(&cipher, TO_APP_EVENT, 0, br#"{"kind":"flush"}"#);
        assert_eq!(
            hex(&wire),
            "0000000400000000000000005a59001362dd694d2eddfbfe1248437f09beb63d1f36381507f41d86b282193c"
        );
        // the mic, as the app seals it: direction 3, seq 0, the same packet
        let (call, mut heard) = Call::new("pane_40", &key);
        let mic = "000000030000000000000000c9a8e9d404e9a85411a9ddcc767ce223ef7a6b61338d22882fc01ca0de207f52451368";
        let mic: Vec<u8> = (0..mic.len()).step_by(2).map(|i| u8::from_str_radix(&mic[i..i + 2], 16).unwrap()).collect();
        call.take(&mic).unwrap();
        let want = PaneMicRequest {
            pane: wire::pane_id("pane_40").into(),
            seq: 0,
            captured_ms: 1_760_576_400_123,
            opus: vec![0xfc, 0xff, 0xfe],
            ..Default::default()
        };
        assert_eq!(heard.try_recv().unwrap(), Event::Mic(want));
        // the attach key and the proofs (node challenge 16…31, app challenge 32…47), as the apps make them
        let attach = direct::attach_key_for(Proto::Call, &key);
        assert_eq!(hex(&attach), "96bef9e77af871a7cb77daa58d61d4c032354a1457091b97edfda9efef8f966f");
        let (node, app): (Vec<u8>, Vec<u8>) = ((16..32).collect(), (32..48).collect());
        assert_eq!(
            B64.encode(direct::proof(&attach, "app", &node, "pane_40")),
            "wjmufAO6WwD0lOCj1Hf0/p1mXSs9BjkIWZqplZtqraE="
        );
        assert_eq!(
            B64.encode(direct::proof(&attach, "node", &app, "pane_40")),
            "DaiTjarawpD4hMuVvm9ZM7JUP0+brhIsO5xnbtlo3WM="
        );
        assert_ne!(attach, direct::attach_key_for(Proto::Video, &key), "a video pane's is another");
    }

    fn unhex(h: &str) -> Vec<u8> {
        (0..h.len()).step_by(2).map(|i| u8::from_str_radix(&h[i..i + 2], 16).unwrap()).collect()
    }

    /// A pane whose share frames up go to `taken` when their share_no is in `theirs` (as its call takes them).
    fn sharer(key: &[u8; 32], theirs: &'static [u16]) -> (Arc<Call>, Arc<Mutex<Vec<Shared>>>) {
        let (call, _) = Call::new("pane_1", key);
        let taken: Arc<Mutex<Vec<Shared>>> = Arc::default();
        let t = taken.clone();
        call.share_to(Arc::new(move |f: Shared| {
            let ok = theirs.contains(&f.no);
            if ok {
                t.lock().unwrap().push(f);
            }
            ok
        }));
        (call, taken)
    }

    fn share_up(key: &[u8; 32], seq: u64, no: u16, captured_ms: u64, jpeg: &[u8]) -> Vec<u8> {
        up(key, TO_NODE_SHARE, seq, &share_plain(captured_ms, seq, no, 2, 1, jpeg))
    }

    /// The share frames' known answers in docs/dev/call-video.md (key 0…31, captured_ms 1760576400123, 2×1, the
    /// JPEG ffd8ffd9): one up is taken as it says, and the node seals one down as the page has it.
    #[test]
    fn share_frames_on_the_wire_are_the_pages_vectors() {
        let key: [u8; 32] = std::array::from_fn(|i| i as u8);
        let jpeg = [0xff, 0xd8, 0xff, 0xd9];
        let up6 = "0000000600000000000000003713e4c9e898a1a96be704fb2125d275e42527b66d121ac67fd8d6c58b9ad6f48f6ba9f69c4aeb6a0b64";
        let down7 = "0000000700000000000000031e1f670304210a10fe0481d96b209d0cc61e6b6fa74e9333c0c0270f1a720eccb78be04af3def0a056da";
        assert_eq!(hex(&share_up(&key, 0, 1, 1_760_576_400_123, &jpeg)), up6);
        let (call, taken) = sharer(&key, &[1]);
        call.take(&unhex(up6)).unwrap();
        let f = taken.lock().unwrap().pop().expect("taken");
        assert_eq!((f.no, f.captured_ms, f.width, f.height, &f.jpeg[..]), (1, 1_760_576_400_123, 2, 1, &jpeg[..]));
        // down: share 2 as the fourth frame this pane's device gets (seq 3), the newest of its share on the path
        let (_, shares) = share_path(&call);
        let mut f = Shared { no: 2, captured_ms: 1_760_576_400_123, at_ms: 0, width: 2, height: 1, jpeg: f.jpeg };
        for seq in 0..4 {
            assert_eq!(call.send_share(&f), Some(seq));
            f.at_ms += 1;
        }
        assert_eq!(hex(&shares.pop().unwrap()), down7);
        assert!(shares.pop().is_none(), "one waits a share");
        assert_eq!(call.shares_dropped(), (0, 3), "three went for a newer one");
    }

    /// A path's queues with its share frames', as a wire's.
    fn share_path(call: &Call) -> (u64, Arc<Newest<u16, Bytes>>) {
        let shares = Arc::<Newest<u16, Bytes>>::default();
        let (n, _) = call.attach_path(Arc::default(), Arc::default(), shares.clone(), Arc::default()).unwrap();
        (n, shares)
    }

    /// Up, each share frame is taken once and in order whichever path brings it, on the node's clock: its captured_ms
    /// plus the smallest arrival minus captured seen on the pane. One that isn't a share of the pane's person's is
    /// dropped and counted, and the path stays.
    #[test]
    fn share_frames_up_are_taken_once_in_order_on_the_nodes_clock() {
        let key = [4; 32];
        let (call, taken) = sharer(&key, &[1]);
        let now = now_ms() as u64;
        // the first came 5 s after its device's clock said (a slow clock), the next quicker: the device is 1 s behind
        call.take(&share_up(&key, 0, 1, now - 5_000, b"a")).unwrap();
        call.take(&share_up(&key, 1, 1, now - 1_000, b"b")).unwrap();
        call.take(&share_up(&key, 1, 1, now - 1_000, b"b")).unwrap();
        call.take(&share_up(&key, 0, 1, now - 5_000, b"a")).unwrap();
        // one held up 2 s on its way: it's placed when it was captured, not when it came
        call.take(&share_up(&key, 3, 1, now - 3_000, b"c")).unwrap();
        call.take(&share_up(&key, 2, 1, now - 3_000, b"late")).unwrap();
        call.take(&share_up(&key, 4, 9, now, b"not theirs")).unwrap();
        let got = taken.lock().unwrap().clone();
        let seen: Vec<&[u8]> = got.iter().map(|f| &f.jpeg[..]).collect();
        assert_eq!(seen, [&b"a"[..], b"b", b"c"], "each once; one at or below the last taken is dropped");
        let near = |a: i64, b: i64| (a - b).abs() < 500;
        assert!(near(got[0].at_ms, now as i64), "{} for {now}", got[0].at_ms);
        assert!(near(got[1].at_ms, now as i64), "{} for {now}", got[1].at_ms);
        assert!(near(got[2].at_ms, now as i64 - 2_000), "{} for {}", got[2].at_ms, now - 2_000);
        assert_eq!(call.shares_dropped(), (1, 0), "share 9 isn't this person's: dropped, counted");
    }

    /// What ends a share frame's path: share_no 0, over 256 KiB, no JPEG, a seq inside that isn't its nonce's, or the
    /// node's own direction 7; anything else up stays at 128 KiB.
    #[test]
    fn share_frames_that_break_the_rules_end_the_path() {
        let key = [4; 32];
        let (call, taken) = sharer(&key, &[1]);
        assert!(call.take(&share_up(&key, 0, 0, 1, b"x")).is_err(), "share_no 0");
        let most = vec![0u8; MAX_SHARE - 12 - 16 - SHARE_HEAD];
        assert_eq!(share_up(&key, 0, 1, 1, &most).len(), MAX_SHARE);
        call.take(&share_up(&key, 0, 1, 1, &most)).unwrap();
        assert_eq!(taken.lock().unwrap().len(), 1, "256 KiB on the wire is allowed");
        let over = vec![0u8; most.len() + 1];
        assert!(call.take(&share_up(&key, 1, 1, 1, &over)).is_err(), "over 256 KiB");
        assert!(call.take(&up(&key, TO_NODE_SHARE, 1, &share_plain(1, 1, 1, 2, 1, b""))).is_err(), "no JPEG");
        assert!(call.take(&up(&key, TO_NODE_SHARE, 2, &share_plain(1, 1, 1, 2, 1, b"x"))).is_err(), "seq inside");
        assert!(call.take(&up(&key, TO_APP_SHARE, 2, &share_plain(1, 2, 1, 2, 1, b"x"))).is_err(), "the node's own");
        let big_mic = up(&key, TO_NODE_CONTROL, 0, &vec![b' '; direct::MAX_MESSAGE]);
        assert!(call.take(&big_mic).unwrap_err().contains("over 128 KiB"));
    }

    /// Down, each path keeps the newest frame of each share, in turn; with no path a frame goes nowhere and spends no
    /// seq; a share's end takes its waiting frame off every path.
    #[test]
    fn share_frames_down_wait_newest_of_each_share() {
        let (call, _) = Call::new("pane_2", &[4; 32]);
        let f = |no: u16, jpeg: &'static [u8]| Shared {
            no,
            captured_ms: 1,
            at_ms: 1,
            width: 2,
            height: 1,
            jpeg: Bytes::from_static(jpeg),
        };
        assert_eq!(call.send_share(&f(1, b"nowhere")), None);
        let (_, a) = share_path(&call);
        let (_, b) = share_path(&call);
        assert_eq!(call.send_share(&f(1, b"one")), Some(0));
        assert_eq!(call.send_share(&f(2, b"two")), Some(1));
        assert_eq!(call.send_share(&f(1, b"three")), Some(2));
        let open_all = |q: &Newest<u16, Bytes>| -> Vec<(u64, Vec<u8>)> {
            std::iter::from_fn(|| q.pop())
                .map(|w| {
                    let (d, seq, plain) = open(&[4; 32], &w);
                    assert_eq!(d, TO_APP_SHARE);
                    (seq, plain[SHARE_HEAD..].to_vec())
                })
                .collect()
        };
        assert_eq!(open_all(&a), [(2, b"three".to_vec()), (1, b"two".to_vec())], "share 1's newest, in its place");
        assert_eq!(call.shares_dropped(), (0, 2), "share 1's first went on each path");
        call.send_share(&f(1, b"four"));
        call.send_share(&f(2, b"five"));
        call.unshare(1);
        assert_eq!(open_all(&b), [(4, b"five".to_vec())], "share 1 ended: its frame went");
    }

    #[test]
    fn sound_goes_in_order_on_every_path_and_only_half_a_second_waits() {
        let (call, mut events) = Call::new("pane_1", &[4; 32]);
        assert_eq!(call.send_sound(&snd(&sound(0))), Ok(None), "no path: nowhere to go, no seq spent");
        let (_, _, a) = path(&call);
        let (_, _, b) = path(&call);
        assert_eq!(events.try_recv().unwrap(), Event::Viewers(1));
        assert_eq!(events.try_recv().unwrap(), Event::Viewers(2));
        // 30 packets 20 ms apart, none written: each path keeps the last 500 ms, in order, sealed once
        for i in 0..30u64 {
            assert_eq!(call.send_sound(&snd(&sound(1000 + i * 20))), Ok(Some(i)));
        }
        let (ka, kb) = (drain(&a), drain(&b));
        assert_eq!(ka, kb, "the same bytes on each path");
        let seqs: Vec<u64> = ka.iter().map(|w| open(&[4; 32], w).1).collect();
        assert_eq!(seqs, (4..30).collect::<Vec<_>>(), "the newest 500 ms, in order");
        let (d, s, plain) = open(&[4; 32], &ka[0]);
        assert_eq!((d, s), (TO_APP_SOUND, 4));
        assert_eq!(&plain[..8], &1080u64.to_be_bytes(), "captured_ms");
        assert_eq!(&plain[8..16], &4u64.to_be_bytes(), "its seq inside");
        assert_eq!(&plain[16..], &[0xfc, 0xff, 0xfe], "the packet");
        assert_eq!(call.sound_dropped(), 8);
    }

    #[test]
    fn sound_that_isnt_one_packet_is_refused_and_spends_no_seq() {
        let (call, _) = Call::new("pane_1", &[4; 32]);
        path(&call);
        let mut bad = sound(1);
        bad["opus"] = json!("not base64!");
        assert!(call.send_sound(&snd(&bad)).is_err());
        bad["opus"] = json!("");
        assert!(call.send_sound(&snd(&bad)).is_err(), "empty");
        bad["opus"] = json!(B64.encode(vec![1u8; MAX_OPUS + 1]));
        assert!(call.send_sound(&snd(&bad)).is_err(), "too big");
        let mut bad = sound(1);
        bad["capturedMs"] = json!("now");
        assert!(call.send_sound(&snd(&bad)).is_err());
        assert!(call.send_sound(&snd(&json!({"pane": {"value": "pane_1"}, "aac": "AAAA", "capturedMs": "1"}))).is_err());
        assert_eq!(call.send_sound(&snd(&sound(2))), Ok(Some(0)));
        let most = json!({"capturedMs": "3", "opus": B64.encode(vec![1u8; MAX_OPUS])});
        assert_eq!(call.send_sound(&snd(&most)), Ok(Some(1)), "{MAX_OPUS} bytes is allowed");
    }

    #[test]
    fn events_go_ahead_of_sound_and_wait_for_the_first_path() {
        let (call, _) = Call::new("pane_1", &[4; 32]);
        // before anyone attaches: held, sealed now, for the next path
        assert_eq!(call.send_event(&evt(&event("joined"))), Ok(0));
        assert_eq!(call.send_event(&evt(&event("speaking"))), Ok(1));
        let (na, ea, sa) = path(&call);
        let held: Vec<Value> =
            drain(&ea).iter().map(|w| serde_json::from_slice(&open(&[4; 32], w).2).unwrap()).collect();
        assert_eq!(held, [event("joined")["event"].clone(), event("speaking")["event"].clone()]);
        // a second path gets what's sent from now on, not what the first had
        let (_, eb, _) = path(&call);
        assert!(eb.pop().is_none());
        call.send_sound(&snd(&sound(5))).unwrap();
        assert_eq!(call.send_event(&evt(&event("caption"))), Ok(2));
        let wire = ea.pop().unwrap();
        assert_eq!(open(&[4; 32], &wire).0, TO_APP_EVENT);
        assert_eq!(eb.pop().unwrap(), wire, "sealed once");
        assert_eq!(sa.pop().map(|w| open(&[4; 32], &w).0), Some(TO_APP_SOUND));
        // with every path gone, they wait again, the newest few
        call.drop_path(na);
        call.drop_path(na + 1);
        for _ in 0..HELD_EVENTS + 3 {
            call.send_event(&evt(&event("caption"))).unwrap();
        }
        let (_, ec, _) = path(&call);
        let seqs: Vec<u64> = drain(&ec).iter().map(|w| open(&[4; 32], w).1).collect();
        assert_eq!(seqs, (6..3 + HELD_EVENTS as u64 + 3).collect::<Vec<_>>(), "the newest {HELD_EVENTS}");
        // not an object, no kind, the node's own, too big
        assert!(call.send_event(&evt(&json!({"event": "joined"}))).is_err());
        assert!(call.send_event(&evt(&json!({"event": {"handle": "cairn"}}))).is_err());
        assert!(call.send_event(&evt(&event("flush"))).is_err());
        let big = json!({"event": {"kind": "block", "text": "x".repeat(MAX_EVENT)}});
        assert!(call.send_event(&evt(&big)).is_err());
    }

    #[test]
    fn a_flush_drops_queued_sound_and_says_the_last_seq() {
        let (call, _) = Call::new("pane_1", &[4; 32]);
        let (_, e, s) = path(&call);
        assert_eq!(call.flush(), 0);
        let first: Value = serde_json::from_slice(&open(&[4; 32], &e.pop().unwrap()).2).unwrap();
        assert_eq!(first, json!({"kind": "flush"}), "no through before any sound");
        for i in 0..5 {
            call.send_sound(&snd(&sound(100 + i * 20))).unwrap();
        }
        assert_eq!(call.flush(), 1);
        assert!(s.pop().is_none(), "the queued sound went");
        let (d, seq, plain) = open(&[4; 32], &e.pop().unwrap());
        assert_eq!((d, seq), (TO_APP_EVENT, 1));
        assert_eq!(serde_json::from_slice::<Value>(&plain).unwrap(), json!({"kind": "flush", "through": 4}));
        // what comes after it goes on with later seqs
        assert_eq!(call.send_sound(&snd(&sound(300))), Ok(Some(5)));
        assert_eq!(open(&[4; 32], &s.pop().unwrap()).1, 5);
    }

    /// The app's frames as it seals them.
    fn up(key: &[u8; 32], direction: u32, seq: u64, plain: &[u8]) -> Vec<u8> {
        seal(&ChaCha20Poly1305::new(Key::from_slice(key)), direction, seq, plain)
    }

    fn mic(key: &[u8; 32], seq: u64, at: u64) -> Vec<u8> {
        let mut plain = at.to_be_bytes().to_vec();
        plain.extend_from_slice(&seq.to_be_bytes());
        plain.extend_from_slice(&[0xfc, 7]);
        up(key, TO_NODE_SOUND, seq, &plain)
    }

    #[test]
    fn the_mic_is_taken_once_in_order_whichever_path_brings_it() {
        let (call, mut events) = Call::new("pane_1", &[4; 32]);
        let key = [4; 32];
        for seq in [0, 1, 1, 0, 3, 2, 4] {
            call.take(&mic(&key, seq, 500 + seq * 20)).unwrap();
        }
        let got: Vec<PaneMicRequest> = std::iter::from_fn(|| events.try_recv().ok())
            .map(|e| match e {
                Event::Mic(m) => m,
                other => panic!("{other:?}"),
            })
            .collect();
        let seqs: Vec<i64> = got.iter().map(|m| m.seq).collect();
        assert_eq!(seqs, [0, 1, 3, 4], "each once; one at or below the last taken is dropped");
        assert_eq!((got[0].captured_ms, &got[0].opus[..]), (500, &[0xfc, 7][..]));
    }

    #[test]
    fn controls_are_taken_once_and_only_mute_and_hand_go_on() {
        let (call, mut events) = Call::new("pane_1", &[4; 32]);
        let key = [4; 32];
        call.take(&up(&key, TO_NODE_CONTROL, 0, br#"{"kind":"mute","on":true}"#)).unwrap();
        call.take(&up(&key, TO_NODE_CONTROL, 0, br#"{"kind":"mute","on":true}"#)).unwrap();
        call.take(&up(&key, TO_NODE_CONTROL, 1, br#"{"kind":"wave"}"#)).unwrap();
        call.take(&up(&key, TO_NODE_CONTROL, 2, br#"{"kind":"hand","up":true}"#)).unwrap();
        assert_eq!(events.try_recv().unwrap(), Event::Control(0, wire::input_of(&json!({"kind": "mute", "on": true}))));
        assert_eq!(events.try_recv().unwrap(), Event::Control(2, wire::input_of(&json!({"kind": "hand", "up": true}))));
        assert!(events.try_recv().is_err());
        assert!(call.take(&up(&key, TO_NODE_CONTROL, 3, b"not json")).is_err());
        assert!(call.take(&up(&key, TO_NODE_CONTROL, 4, b"[1]")).is_err());
    }

    #[test]
    fn frames_that_dont_open_or_arent_the_apps_end_the_path() {
        let (call, _) = Call::new("pane_1", &[4; 32]);
        assert!(call.take(&mic(&[5; 32], 0, 1)).is_err(), "another key");
        let mut moved = mic(&[4; 32], 0, 1);
        moved[11] = 1;
        assert!(call.take(&moved).is_err(), "a nonce that isn't the one it was sealed under");
        assert!(call.take(&up(&[4; 32], TO_APP_SOUND, 0, b"x")).is_err(), "the node's own direction");
        assert!(call.take(&up(&[4; 32], 1, 0, b"x")).is_err());
        assert!(call.take(&[0; 20]).is_err(), "too short");
        let mut inside = 9u64.to_be_bytes().to_vec();
        inside.extend_from_slice(&1u64.to_be_bytes());
        inside.push(0xfc);
        assert!(call.take(&up(&[4; 32], TO_NODE_SOUND, 2, &inside)).is_err(), "its seq inside isn't the nonce's");
        assert!(call.take(&up(&[4; 32], TO_NODE_SOUND, 2, &inside[..16])).is_err(), "no packet");
    }

    #[test]
    fn a_ninth_path_sends_the_oldest_away_and_counts_go_on() {
        let (call, _) = Call::new("pane_1", &[4; 32]);
        let firsts: Vec<_> = (0..video::PER_PANE).map(|_| path(&call)).collect();
        assert_eq!(call.attached(), video::PER_PANE);
        let (n, _, _) = path(&call);
        assert_eq!(call.attached(), video::PER_PANE);
        assert_eq!(n, video::PER_PANE as u64 + 1);
        assert_eq!(firsts[0].0, 1);
        call.close();
        assert!(call.attach_path(Arc::default(), Arc::default(), Arc::default(), Arc::default()).is_none(), "closed");
    }
}
