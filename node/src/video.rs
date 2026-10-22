//! Video panes' frames (docs/dev/video.md; James, #extensions "Cam", thread 11576 [11579]): live frames from an
//! extension (a camera, a screen, a render's viewport) to the app that opened the pane, sealed under the pane's
//! key, on a direct path only and never through core. The pane itself (its open, its extension, its close) is
//! extensions/panes.rs's; the listener, iroh and the attach are terminals' (direct.rs, irohpaths.rs).
//!
//! - **The key:** a fresh one the app sealed to this machine as a terminal's, kind `video`, in an open one of
//!   the person's devices signed (both checked by [`crate::terminals::Terminals::video_key`]). Its attach key
//!   is HKDF-SHA256 of it, no salt, info `pointman-video-attach-v1`.
//! - **A frame on the wire:** the 12-byte nonce (big-endian u32 `1`, node to app, then the big-endian u64
//!   seq), then ChaCha20-Poly1305 of `captured_ms (u64) ‖ seq (u64) ‖ width (u16) ‖ height (u16) ‖ the JPEG`,
//!   all big-endian, with no associated data, and its 16-byte tag. One binary WebSocket message, or on iroh a
//!   4-byte big-endian length and those bytes. At most [`MAX_FRAME`] in all.
//! - **Newest wins** (vidapps, thread 11576 [11663]): the extension's frames wait in one slot (a newer one
//!   replaces one not taken yet), and each path's in one of its own. One count of seq per pane, from 0, across
//!   paths: a frame is sealed once and goes on every path attached. None goes while no path is attached, and
//!   no seq is spent on it.
//! - **Paths:** at most [`PER_PANE`] a pane; a ninth sends the oldest away. A path that hears nothing for
//!   [`SILENT`] is dropped: the app pings every 5 s, a WebSocket ping, or on iroh `{"t": "ping"}`, which is
//!   answered with an empty frame (a zero length) so a paused pane's path hears something too (vidapps,
//!   [11658]). The app's `video_ctl hint` goes to the extension as `pane.input`.
//! - **Sound** (James, [11837]), when the pane's `video` has `audio`: the extension's `pane.audio` (whole ADTS
//!   frames, AAC) sealed as a picture is but with the nonce's direction `2` and a seq of its own, of
//!   `captured_ms (u64) ‖ seq (u64) ‖ the AAC`. Not newest wins, a gap is heard: each path keeps it in order,
//!   up to [`SOUND_KEPT`] of it, the oldest going past that. It goes only to paths that want it: a path's app
//!   says `{op: "hint", audio: false}` to turn it off, and the extension hears `{kind: "hint", audio}` when
//!   whether any attached path wants it changes, so a microphone isn't open with no one listening.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use chacha20poly1305::aead::{AeadInPlace, KeyInit};
use chacha20poly1305::{ChaCha20Poly1305, Key, Nonce};
use serde_json::{json, Value};
use tokio::sync::{mpsc, watch, Notify};
use tokio::time::Instant;
use tokio_tungstenite::tungstenite::Bytes;
use tracing::{debug, info, warn};

use crate::direct::{self, Conn, Heard, Latest, Ordered, Proto, Wire};
use crate::terminals::{nonce, TO_APP};

/// The most a frame may be on the wire, nonce and tag included (the extension's bigger ones are dropped).
pub const MAX_FRAME: usize = 4 << 20;
/// What sealing adds to a frame's JPEG: the header (captured_ms, seq, width, height), the nonce and the tag.
pub const HEADER: usize = 8 + 8 + 2 + 2;
pub const OVERHEAD: usize = 12 + HEADER + 16;
/// Paths attached to one pane at once.
pub const PER_PANE: usize = 8;
/// A path that hears nothing at all for this long (no ping, no hint) is dropped.
pub const SILENT: Duration = Duration::from_secs(15);
/// A pane with no path attached for this long is closed (`no_viewer`).
pub const NO_VIEWER: Duration = Duration::from_secs(60);
/// The most a hint may ask for.
const MAX_FPS: f64 = 240.0;
/// Sound's nonce direction: node to app, sound (pictures are [`TO_APP`]).
pub const TO_APP_SOUND: u32 = 2;
/// The most AAC one `pane.audio` may carry.
pub const MAX_AAC: usize = 64 << 10;
/// What sealing adds to sound: captured_ms and seq, the nonce and the tag.
pub const SOUND_OVERHEAD: usize = 12 + 8 + 8 + 16;
/// Sound a path keeps waiting, by capture time, and at most this many frames of it: past either the oldest go.
pub const SOUND_KEPT: Duration = Duration::from_millis(500);
const SOUND_MOST: usize = 128;
/// Sound from the extension the pane holds before it's sealed, the same way.
const SOUND_IN_KEPT_MS: u64 = 2000;
const SOUND_IN_MOST: usize = 256;

/// One frame on the wire: `nonce ‖ ciphertext ‖ tag`, the header and the JPEG sealed under the pane's key.
pub fn seal(cipher: &ChaCha20Poly1305, seq: u64, captured_ms: u64, width: u16, height: u16, jpeg: &[u8]) -> Vec<u8> {
    let n = nonce(TO_APP, seq);
    let mut out = Vec::with_capacity(OVERHEAD + jpeg.len());
    out.extend_from_slice(&n);
    out.extend_from_slice(&captured_ms.to_be_bytes());
    out.extend_from_slice(&seq.to_be_bytes());
    out.extend_from_slice(&width.to_be_bytes());
    out.extend_from_slice(&height.to_be_bytes());
    out.extend_from_slice(jpeg);
    // sealed where it lies: a frame can be megabytes
    let tag =
        cipher.encrypt_in_place_detached(Nonce::from_slice(&n), b"", &mut out[12..]).expect("sealing never fails");
    out.extend_from_slice(&tag);
    out
}

/// Sound on the wire: `nonce ‖ ciphertext ‖ tag`, direction [`TO_APP_SOUND`], of captured_ms, seq and the AAC.
pub fn seal_sound(cipher: &ChaCha20Poly1305, seq: u64, captured_ms: u64, aac: &[u8]) -> Vec<u8> {
    let n = nonce(TO_APP_SOUND, seq);
    let mut out = Vec::with_capacity(SOUND_OVERHEAD + aac.len());
    out.extend_from_slice(&n);
    out.extend_from_slice(&captured_ms.to_be_bytes());
    out.extend_from_slice(&seq.to_be_bytes());
    out.extend_from_slice(aac);
    let tag =
        cipher.encrypt_in_place_detached(Nonce::from_slice(&n), b"", &mut out[12..]).expect("sealing never fails");
    out.extend_from_slice(&tag);
    out
}

/// What the pane's task hears of its paths (a call pane's too: call.rs).
#[derive(Debug, PartialEq)]
pub enum Event {
    /// How many paths are attached now.
    Viewers(usize),
    /// The app's view changed (`{kind: "hint", max_fps, max_width}`), or whether any path wants sound did
    /// (`{kind: "hint", audio}`), for the extension's `pane.input`.
    Hint(Value),
    /// Where the node can be reached now (iroh came up, or its relay changed), for `pane_ctl direct`.
    Reach(Value),
    /// A call's mic, the next packet in order: `{seq, captured_ms, opus}`, for the extension's `pane.mic`.
    Mic(Value),
    /// A call's control from its app (`{kind: "mute" | "hand", …}`), under the app's seq, for `pane.input`.
    Control(u64, Value),
}

/// A pane the node's direct paths reach (a video pane, a call pane): told where the node can be reached once
/// iroh comes up or its relay changes.
pub trait Reachable: Send + Sync {
    fn reach(&self, direct: Value);
    fn is_closed(&self) -> bool;
}

impl Reachable for Video {
    fn reach(&self, direct: Value) {
        Video::reach(self, direct)
    }

    fn is_closed(&self) -> bool {
        Video::is_closed(self)
    }
}

/// Why a frame from the extension didn't go.
#[derive(Debug, PartialEq)]
pub enum Dropped {
    /// Over [`MAX_FRAME`] sealed: its size on the wire, about.
    TooBig(usize),
    Bad(String),
}

struct VPath {
    n: u64,
    frames: Arc<Latest<Bytes>>,
    sound: Arc<Ordered<Bytes>>,
    /// Its app wants the pane's sound (until it says otherwise).
    wants_sound: bool,
    sent: Arc<AtomicU64>,
    kill: Arc<Notify>,
}

#[derive(Default)]
struct Paths {
    list: Vec<VPath>,
    /// Paths attached so far, which numbers them.
    count: u64,
    /// The next frame's seq, and the next sound's.
    next: u64,
    next_sound: u64,
    /// Bytes sent on paths that have gone.
    gone: u64,
    /// The extension was last told no path wants sound.
    quiet_told: bool,
    /// Sound that went before a slow path wrote it.
    sound_dropped: u64,
}

/// One video pane's frames and paths.
pub struct Video {
    pub id: String,
    cipher: ChaCha20Poly1305,
    attach: [u8; 32],
    paths: Mutex<Paths>,
    events: mpsc::UnboundedSender<Event>,
    closed: watch::Sender<bool>,
    /// The extension's frames: the newest not yet sent.
    pub frames: Arc<Latest<Value>>,
    /// The extension's sound, in order, not yet sealed.
    pub sound: Arc<Ordered<Value>>,
    /// Its `video` has `audio`: only then is sound taken.
    has_sound: std::sync::atomic::AtomicBool,
}

impl Video {
    pub fn new(id: &str, key: &[u8; 32]) -> (Arc<Video>, mpsc::UnboundedReceiver<Event>) {
        let (events, rx) = mpsc::unbounded_channel();
        let video = Video {
            id: id.to_string(),
            cipher: ChaCha20Poly1305::new(Key::from_slice(key)),
            attach: direct::attach_key_for(Proto::Video, key),
            paths: Mutex::default(),
            events,
            closed: watch::Sender::new(false),
            frames: Arc::default(),
            sound: Arc::default(),
            has_sound: Default::default(),
        };
        (Arc::new(video), rx)
    }

    /// How many paths are attached.
    pub fn attached(&self) -> usize {
        self.paths.lock().unwrap().list.len()
    }

    /// The bytes of frames written on its paths so far.
    pub fn bytes_down(&self) -> u64 {
        let p = self.paths.lock().unwrap();
        p.gone + p.list.iter().map(|v| v.sent.load(Ordering::Relaxed)).sum::<u64>()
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

    /// Whether it has sound, as its extension's `pane.open` answer said.
    pub fn set_sound(&self, on: bool) {
        self.has_sound.store(on, Ordering::Relaxed);
    }

    /// Sound from the extension, held in order until the pane's task seals it ([`Video::send_sound`]): the
    /// oldest goes past a couple of seconds of it.
    pub fn take_sound(&self, p: Value) {
        let at = p["captured_ms"].as_u64().unwrap_or(0);
        self.sound.push(at, p, SOUND_IN_KEPT_MS, SOUND_IN_MOST);
    }

    /// Sound that went before a slow path wrote it, so far.
    pub fn sound_dropped(&self) -> u64 {
        self.paths.lock().unwrap().sound_dropped
    }

    /// The extension's `pane.audio {captured_ms, aac}` (`aac` base64, whole ADTS frames, at most [`MAX_AAC`]),
    /// sealed as the next sound seq and queued, in order, on every path that wants sound. Its seq, or None when
    /// no path wants it (it goes nowhere, and spends no seq).
    pub fn send_sound(&self, p: &Value) -> Result<Option<u64>, Dropped> {
        if !self.has_sound.load(Ordering::Relaxed) {
            return Err(Dropped::Bad("its pane.open answer gave the video no audio".into()));
        }
        let b64 = p["aac"].as_str().ok_or_else(|| Dropped::Bad("it has no aac".into()))?;
        if b64.len() / 4 * 3 > MAX_AAC + 3 {
            return Err(Dropped::Bad(format!("its aac is over {} KiB", MAX_AAC >> 10)));
        }
        let captured =
            p["captured_ms"].as_u64().ok_or_else(|| Dropped::Bad("captured_ms isn't a time in ms".into()))?;
        if !self.paths.lock().unwrap().list.iter().any(|v| v.wants_sound) {
            return Ok(None);
        }
        let aac = B64.decode(b64).map_err(|_| Dropped::Bad("its aac isn't base64".into()))?;
        if aac.len() > MAX_AAC {
            return Err(Dropped::Bad(format!("its aac is over {} KiB", MAX_AAC >> 10)));
        }
        // ADTS: each frame starts with the 12-bit sync word
        if aac.len() < 7 || aac[0] != 0xff || aac[1] & 0xf0 != 0xf0 {
            return Err(Dropped::Bad("its aac isn't ADTS".into()));
        }
        let mut paths = self.paths.lock().unwrap();
        if !paths.list.iter().any(|v| v.wants_sound) {
            return Ok(None);
        }
        let seq = paths.next_sound;
        paths.next_sound += 1;
        let sealed = Bytes::from(seal_sound(&self.cipher, seq, captured, &aac));
        let mut gone = 0;
        for path in paths.list.iter().filter(|v| v.wants_sound) {
            gone += path.sound.push(captured, sealed.clone(), SOUND_KEPT.as_millis() as u64, SOUND_MOST);
        }
        paths.sound_dropped += gone as u64;
        Ok(Some(seq))
    }

    /// Whether any attached path wants sound, told to the extension when it changes (never with none attached:
    /// `pane.viewers` says that).
    fn sound_wanted(&self, p: &mut Paths) {
        if !self.has_sound.load(Ordering::Relaxed) || p.list.is_empty() {
            return;
        }
        let quiet = !p.list.iter().any(|v| v.wants_sound);
        if quiet != p.quiet_told {
            p.quiet_told = quiet;
            let _ = self.events.send(Event::Hint(json!({"kind": "hint", "audio": !quiet})));
        }
    }

    /// The extension's frame `{captured_ms, width, height, jpeg}` (`jpeg` base64), sealed as the next seq and put
    /// on every path attached, in place of one still waiting there. Its seq, or None when no path is attached
    /// (it goes nowhere, and spends no seq).
    pub fn send(&self, p: &Value) -> Result<Option<u64>, Dropped> {
        let b64 = p["jpeg"].as_str().ok_or_else(|| Dropped::Bad("it has no jpeg".into()))?;
        // its size from its base64, before decoding megabytes for nothing
        let about = OVERHEAD + b64.len() / 4 * 3;
        if about > MAX_FRAME + 3 {
            return Err(Dropped::TooBig(about));
        }
        let captured =
            p["captured_ms"].as_u64().ok_or_else(|| Dropped::Bad("captured_ms isn't a time in ms".into()))?;
        let dim = |k: &str| p[k].as_u64().and_then(|n| u16::try_from(n).ok()).filter(|n| *n > 0);
        let (Some(width), Some(height)) = (dim("width"), dim("height")) else {
            return Err(Dropped::Bad("its width and height aren't 1–65535".into()));
        };
        if self.attached() == 0 {
            return Ok(None);
        }
        let jpeg = B64.decode(b64).map_err(|_| Dropped::Bad("its jpeg isn't base64".into()))?;
        if jpeg.is_empty() {
            return Err(Dropped::Bad("its jpeg is empty".into()));
        }
        if OVERHEAD + jpeg.len() > MAX_FRAME {
            return Err(Dropped::TooBig(OVERHEAD + jpeg.len()));
        }
        let mut paths = self.paths.lock().unwrap();
        if paths.list.is_empty() {
            return Ok(None);
        }
        let seq = paths.next;
        paths.next += 1;
        let frame = Bytes::from(seal(&self.cipher, seq, captured, width, height, &jpeg));
        for path in &paths.list {
            path.frames.put(frame.clone());
        }
        Ok(Some(seq))
    }

    /// A path just attached (wanting sound, until its app says otherwise); past [`PER_PANE`], the oldest goes.
    /// None once the pane's closed.
    fn attach_path(
        &self,
        frames: Arc<Latest<Bytes>>,
        sound: Arc<Ordered<Bytes>>,
        sent: Arc<AtomicU64>,
    ) -> Option<(u64, Arc<Notify>)> {
        let mut p = self.paths.lock().unwrap();
        if self.is_closed() {
            return None;
        }
        if p.list.len() >= PER_PANE {
            if let Some(oldest) = p.list.iter().map(|v| v.n).min() {
                info!("video {}: path {oldest} goes for a new one ({PER_PANE} at most)", self.id);
                self.remove(&mut p, oldest);
            }
        }
        p.count += 1;
        let (n, kill) = (p.count, Arc::new(Notify::new()));
        p.list.push(VPath { n, frames, sound, wants_sound: true, sent, kill: kill.clone() });
        let _ = self.events.send(Event::Viewers(p.list.len()));
        self.sound_wanted(&mut p);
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
        self.sound_wanted(p);
    }

    /// Path `n`'s app's `video_ctl`: a hint, checked. Its view's (`max_fps` and `max_width`) goes to the
    /// extension; its sound's (`audio`) turns sound on or off for that path, and the extension hears when any
    /// path wanting it changes. Anything else is ignored.
    fn control(&self, n: u64, f: &Value) {
        if f["op"] != "hint" {
            return debug!("video {}: control {} ignored", self.id, f["op"]);
        }
        let (view, audio) = (f.get("max_fps").is_some() || f.get("max_width").is_some(), f["audio"].as_bool());
        if view {
            let fps = f["max_fps"].as_f64().filter(|x| (0.0..=MAX_FPS).contains(x));
            let width = f["max_width"].as_u64().filter(|w| *w <= u64::from(u16::MAX));
            match (fps, width) {
                (Some(_), Some(_)) => {
                    let hint = json!({"kind": "hint", "max_fps": f["max_fps"], "max_width": f["max_width"]});
                    let _ = self.events.send(Event::Hint(hint));
                }
                _ => debug!("video {}: a hint without max_fps (0–{MAX_FPS}) and max_width (0–65535)", self.id),
            }
        }
        if let Some(on) = audio {
            let mut p = self.paths.lock().unwrap();
            if let Some(path) = p.list.iter_mut().find(|v| v.n == n) {
                path.wants_sound = on;
                if !on {
                    path.sound.clear();
                }
            }
            self.sound_wanted(&mut p);
        }
        if !view && audio.is_none() {
            debug!("video {}: a hint with nothing in it", self.id);
        }
    }
}

/// The video panes open on this node, for their paths to find.
#[derive(Default)]
pub struct Videos {
    open: Mutex<HashMap<String, Arc<Video>>>,
}

impl Videos {
    pub fn add(&self, video: Arc<Video>) {
        self.open.lock().unwrap().insert(video.id.clone(), video);
    }

    pub fn remove(&self, id: &str) {
        self.open.lock().unwrap().remove(id);
    }

    pub fn is_empty(&self) -> bool {
        self.open.lock().unwrap().is_empty()
    }

    pub fn all(&self) -> Vec<Arc<Video>> {
        self.open.lock().unwrap().values().cloned().collect()
    }

    /// A path for a video pane, whatever carries it: attached as direct.rs says by `deadline`, then the pane's
    /// frames out and the app's hints in until it drops, falls silent, is sent away, or the pane closes. Once
    /// attached, the node writes nothing on it but frames.
    pub async fn run_path(&self, mut wire: Wire, peer: String, deadline: Instant, _conn: Conn) {
        let find = |id: &str| {
            let video = self.open.lock().unwrap().get(id).cloned().filter(|v| !v.is_closed())?;
            let key = video.attach;
            Some((video, key))
        };
        let Ok(Some((video, attached))) =
            tokio::time::timeout_at(deadline, direct::attach(&mut wire, Proto::Video, find)).await
        else {
            debug!("direct paths: {peer} closed without attaching a video");
            return;
        };
        let _ = wire.tx.send(attached.into());
        let Some((n, kill)) = video.attach_path(wire.frames.clone(), wire.sound.clone(), wire.sent.clone()) else {
            debug!("video {}: {peer} turned away", video.id);
            return;
        };
        info!("video {}: path {n} attached from {peer}", video.id);
        if let Some(attached) = wire.on_attach.take() {
            attached();
        }
        let mut closed = video.closed.subscribe();
        let heard = Mutex::new(Instant::now());
        let (frames, id) = (wire.frames.clone(), video.id.as_str());
        let reader = async {
            while let Some(h) = wire.rx.recv().await {
                *heard.lock().unwrap() = Instant::now();
                let t = match h {
                    Heard::Text(t) => t,
                    Heard::Alive => continue,
                    // a video pane's app sends text only
                    Heard::Binary(_) => break,
                };
                if t.trim().is_empty() {
                    continue;
                }
                match serde_json::from_str::<Value>(&t) {
                    // answered with an empty frame, unless a frame's waiting to go, which says as much
                    Ok(f) if f["t"] == "ping" => frames.put_if_empty(Bytes::new()),
                    // a path is one pane's
                    Ok(f) if f["t"] == "video_ctl" && f["id"] == id => video.control(n, &f),
                    _ => break,
                }
            }
        };
        let silence = async {
            let mut every = tokio::time::interval(Duration::from_secs(1));
            loop {
                every.tick().await;
                if heard.lock().unwrap().elapsed() >= SILENT {
                    warn!("video {id}: path {n} silent for {} s: dropped", SILENT.as_secs());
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
        video.drop_path(n);
        debug!("video {id}: path {n} from {peer} closed");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chacha20poly1305::aead::Aead;

    fn hex(b: &[u8]) -> String {
        b.iter().map(|x| format!("{x:02x}")).collect()
    }

    /// The known answer in docs/dev/video.md, for the apps to check theirs against: key 0…31, seq 7,
    /// captured_ms 1760576400123, 1280×720, and a JPEG that's only its start and end markers.
    #[test]
    fn a_frame_on_the_wire_is_nonce_then_sealed_header_and_jpeg() {
        let key: [u8; 32] = std::array::from_fn(|i| i as u8);
        let cipher = ChaCha20Poly1305::new(Key::from_slice(&key));
        let jpeg = [0xff, 0xd8, 0xff, 0xd9];
        let wire = seal(&cipher, 7, 1_760_576_400_123, 1280, 720, &jpeg);
        assert_eq!(wire.len(), OVERHEAD + jpeg.len());
        assert_eq!(hex(&wire[..12]), "000000010000000000000007", "direction 1, then seq 7");
        assert_eq!(
            hex(&wire),
            "000000010000000000000007ebfcddef10ccd315b795d6653f48fd5617973d7c440d760e9a89ce6b9ee3bbaa0e0f168d40124bfe",
            "the vector in docs/dev/video.md (from Python's cryptography)"
        );
        let plain = cipher.decrypt(Nonce::from_slice(&wire[..12]), &wire[12..]).unwrap();
        let mut want = Vec::new();
        want.extend_from_slice(&1_760_576_400_123u64.to_be_bytes());
        want.extend_from_slice(&7u64.to_be_bytes());
        want.extend_from_slice(&1280u16.to_be_bytes());
        want.extend_from_slice(&720u16.to_be_bytes());
        want.extend_from_slice(&jpeg);
        assert_eq!(plain, want);
        // the attach key and the proofs (node challenge 16…31, app challenge 32…47), as the apps make them
        let attach = direct::attach_key_for(Proto::Video, &key);
        assert_eq!(hex(&attach), "b46a5827981dd50a2d78a7106f7817700b6ed3b0404b0e33f751779ca3bb2662");
        let (node, app): (Vec<u8>, Vec<u8>) = ((16..32).collect(), (32..48).collect());
        assert_eq!(
            B64.encode(direct::proof(&attach, "app", &node, "pane_31")),
            "9fBCl7AeN4bh4ukPztTMp8v3lzPqKrSQ8CeG4SoKk90="
        );
        assert_eq!(
            B64.encode(direct::proof(&attach, "node", &app, "pane_31")),
            "YoDhlcc086VOrJmvIaqzrLJpZdoMfC1HT5Dzq/15pGA="
        );
        assert_ne!(direct::attach_key_for(Proto::Video, &key), direct::attach_key(&key), "a terminal's is another");
    }

    fn frame(jpeg: &[u8]) -> Value {
        json!({"pane": "pane_1", "captured_ms": 5, "width": 2, "height": 3, "jpeg": B64.encode(jpeg)})
    }

    #[test]
    fn frames_go_on_every_path_newest_wins_and_none_without_a_viewer() {
        let (video, mut events) = Video::new("pane_1", &[4; 32]);
        assert_eq!(video.send(&frame(b"x")), Ok(None), "no path: nowhere to go, no seq spent");
        let (a, b) = (Arc::new(Latest::default()), Arc::new(Latest::default()));
        let (na, _) = video.attach_path(a.clone(), Arc::default(), Arc::default()).unwrap();
        video.attach_path(b.clone(), Arc::default(), Arc::default()).unwrap();
        assert_eq!(events.try_recv().unwrap(), Event::Viewers(1));
        assert_eq!(events.try_recv().unwrap(), Event::Viewers(2));
        assert_eq!(video.send(&frame(b"one")), Ok(Some(0)));
        assert_eq!(video.send(&frame(b"two")), Ok(Some(1)));
        // each path has only the newest, the same bytes on each
        let (fa, fb) = (a.take().unwrap(), b.take().unwrap());
        assert_eq!(fa, fb);
        assert_eq!(&fa[4..12], &1u64.to_be_bytes(), "seq 1 in the nonce");
        assert!(a.take().is_none());
        video.drop_path(na);
        assert_eq!(events.try_recv().unwrap(), Event::Viewers(1));
        video.drop_path(na);
        assert!(events.try_recv().is_err(), "dropped once");
        assert_eq!(video.send(&frame(b"three")), Ok(Some(2)), "the count goes on");
    }

    #[test]
    fn frames_too_big_or_wrong_are_dropped() {
        let (video, _) = Video::new("pane_1", &[4; 32]);
        video.attach_path(Arc::default(), Arc::default(), Arc::default()).unwrap();
        let most = vec![0u8; MAX_FRAME - OVERHEAD];
        assert_eq!(video.send(&frame(&most)), Ok(Some(0)), "4 MiB on the wire is allowed");
        let over = vec![0u8; MAX_FRAME - OVERHEAD + 1];
        assert_eq!(video.send(&frame(&over)), Err(Dropped::TooBig(MAX_FRAME + 1)));
        let huge = vec![0u8; 3 * MAX_FRAME];
        assert!(matches!(video.send(&frame(&huge)), Err(Dropped::TooBig(_))));
        let mut bad = frame(b"x");
        bad["width"] = json!(70000);
        assert!(matches!(video.send(&bad), Err(Dropped::Bad(_))));
        bad["width"] = json!(2);
        bad["jpeg"] = json!("not base64!");
        assert!(matches!(video.send(&bad), Err(Dropped::Bad(_))));
        assert!(matches!(video.send(&frame(b"")), Err(Dropped::Bad(_))));
        assert_eq!(video.send(&frame(b"y")), Ok(Some(1)), "a dropped one spends no seq");
    }

    #[test]
    fn a_ninth_path_sends_the_oldest_away() {
        let (video, _) = Video::new("pane_1", &[4; 32]);
        let kills: Vec<Arc<Notify>> = (0..PER_PANE)
            .map(|_| video.attach_path(Arc::default(), Arc::default(), Arc::default()).unwrap().1)
            .collect();
        let first = kills[0].notified();
        video.attach_path(Arc::default(), Arc::default(), Arc::default()).unwrap();
        assert_eq!(video.attached(), PER_PANE);
        // the first one was told to go
        futures_util::FutureExt::now_or_never(first).expect("path 1 sent away");
        video.close();
        assert!(video.attach_path(Arc::default(), Arc::default(), Arc::default()).is_none(), "none once it's closed");
    }

    #[test]
    fn hints_are_checked() {
        let (video, mut events) = Video::new("pane_1", &[4; 32]);
        video.control(1, &json!({"t": "video_ctl", "id": "pane_1", "op": "hint", "max_fps": 0, "max_width": 640}));
        assert_eq!(events.try_recv().unwrap(), Event::Hint(json!({"kind": "hint", "max_fps": 0, "max_width": 640})));
        for bad in [
            json!({"op": "hint", "max_fps": -1, "max_width": 640}),
            json!({"op": "hint", "max_fps": 15}),
            json!({"op": "zoom", "max_fps": 15, "max_width": 640}),
        ] {
            video.control(1, &bad);
            assert!(events.try_recv().is_err(), "{bad}");
        }
    }

    /// The sound known answer in docs/dev/video.md: key 0…31, seq 3, captured_ms 1760576400123, and eight bytes
    /// that start as ADTS does.
    #[test]
    fn sound_on_the_wire_is_direction_2_then_sealed_time_seq_and_aac() {
        let key: [u8; 32] = std::array::from_fn(|i| i as u8);
        let cipher = ChaCha20Poly1305::new(Key::from_slice(&key));
        let aac = [0xff, 0xf1, 0x50, 0x80, 0x01, 0x1f, 0xfc, 0x21];
        let wire = seal_sound(&cipher, 3, 1_760_576_400_123, &aac);
        assert_eq!(wire.len(), SOUND_OVERHEAD + aac.len());
        assert_eq!(
            hex(&wire),
            "000000020000000000000003ce27d550ab5189aaf9d997d100abc13cc18bf19f7b40cde1bbc0cc6d7fc291c403967db6464ea617",
            "the vector in docs/dev/video.md (from Python's cryptography)"
        );
    }

    fn sound(at: u64) -> Value {
        json!({"pane": "pane_1", "captured_ms": at, "aac": B64.encode([0xff, 0xf1, 0x50, 0x80, 0x01, 0x1f, 0xfc])})
    }

    #[test]
    fn sound_goes_in_order_to_paths_that_want_it_and_only_half_a_second_waits() {
        let (video, mut events) = Video::new("pane_1", &[4; 32]);
        let (a, b) = (Arc::<Ordered<Bytes>>::default(), Arc::<Ordered<Bytes>>::default());
        let (na, _) = video.attach_path(Arc::default(), a.clone(), Arc::default()).unwrap();
        assert!(matches!(video.send_sound(&sound(0)), Err(Dropped::Bad(_))), "a pane without audio takes none");
        video.set_sound(true);
        let (nb, _) = video.attach_path(Arc::default(), b.clone(), Arc::default()).unwrap();
        while events.try_recv().is_ok() {}
        // 30 frames 20 ms apart, none written: each path keeps the last 500 ms, in order, sound's own seq
        for i in 0..30u64 {
            assert_eq!(video.send_sound(&sound(1000 + i * 20)), Ok(Some(i)));
        }
        let seqs = |q: &Ordered<Bytes>| {
            std::iter::from_fn(|| q.pop()).map(|b| u64::from_be_bytes(b[4..12].try_into().unwrap())).collect::<Vec<_>>()
        };
        let kept = seqs(&a);
        assert_eq!(kept, (4..30).collect::<Vec<_>>(), "the newest 500 ms, in order");
        assert_eq!(seqs(&b), kept);
        assert_eq!(video.sound_dropped(), 8);
        // one path turns sound off: it gets none, and the extension isn't told (the other wants it)
        video.control(na, &json!({"op": "hint", "audio": false}));
        assert!(events.try_recv().is_err());
        assert_eq!(video.send_sound(&sound(2000)), Ok(Some(30)));
        assert!(a.pop().is_none() && b.pop().is_some());
        // the other too: the extension hears no path wants it, and nothing is sealed (no seq spent)
        video.control(nb, &json!({"op": "hint", "audio": false, "max_fps": 15, "max_width": 1280}));
        assert_eq!(events.try_recv().unwrap(), Event::Hint(json!({"kind": "hint", "max_fps": 15, "max_width": 1280})));
        assert_eq!(events.try_recv().unwrap(), Event::Hint(json!({"kind": "hint", "audio": false})));
        assert_eq!(video.send_sound(&sound(2020)), Ok(None));
        // a new path wants it again by default
        video.attach_path(Arc::default(), Arc::default(), Arc::default()).unwrap();
        assert_eq!(events.try_recv().unwrap(), Event::Viewers(3));
        assert_eq!(events.try_recv().unwrap(), Event::Hint(json!({"kind": "hint", "audio": true})));
        assert_eq!(video.send_sound(&sound(2040)), Ok(Some(31)));
        // not ADTS, too big, no time
        let mut bad = sound(1);
        bad["aac"] = json!(B64.encode([1, 2, 3, 4, 5, 6, 7]));
        assert!(matches!(video.send_sound(&bad), Err(Dropped::Bad(_))));
        bad["aac"] = json!(B64.encode(vec![0xffu8; MAX_AAC + 1]));
        assert!(matches!(video.send_sound(&bad), Err(Dropped::Bad(_))));
        let mut bad = sound(1);
        bad["captured_ms"] = json!("now");
        assert!(matches!(video.send_sound(&bad), Err(Dropped::Bad(_))));
    }
}
