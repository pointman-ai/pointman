//! A video pane opened from here (docs/dev/video.md; Swift's Panes/PaneVideo.swift and Support/TerminalDirect.swift):
//! live pictures from a node, a camera's or a screen's (the cam and screen extensions' `live` panes), on a direct path
//! only. Core opens it and never sees a frame.
//!
//! - **Opening:** a fresh 32-byte key sealed to the machine's confirmed key as a terminal's is, with kind `video`
//!   (open.rs), and the open signed by this Mac's device: `op: "pane.open"`, the extension, its pane, the target as
//!   sent, `open_id` and `sealed_key_sha256`. A pane whose manifest says `video` opens this way; any other as before
//!   (pane_open.rs). The machine is the layout's, else the first that runs the extension, by name, as Swift picks.
//! - **Where:** the node's `opened` (then `direct`) says its listener's port and the machine's addresses. This Mac's
//!   listener (127.0.0.1) is tried first, and only when the pane is on this Mac; then the machine's addresses, all at
//!   once; the first that attaches is kept. iroh (away from home) isn't here yet.
//! - **Attaching** (`/video`): the node's hello and challenge, this app's `video_attach` with its own challenge and an
//!   HMAC-SHA256 proof under the attach key (HKDF of the pane's key, info `pointman-video-attach-v1`) of `"app"` ‖ the
//!   node's challenge ‖ the pane's id, and the node's `video_attached` proving the same of `"node"` ‖ ours. Nothing is
//!   read from a path before its proof checks.
//! - **Frames:** one binary message each, `nonce ‖ ciphertext ‖ tag` under the pane's key, the nonce the direction (1:
//!   pictures) and the seq. A seq at or below the last one taken is dropped before any crypto; one that doesn't open,
//!   or whose inner seq isn't its nonce's, ends that path (not the pane). Inside: when it was captured, its seq again,
//!   its size and a whole JPEG, decoded here on the path's thread to BGRA; only the newest waits to be drawn.
//! - **Hints:** the view's width and whether it's in sight go to the node as `video_ctl hint` (the pane's own rate in
//!   sight, 0 out of it), with `audio`: whether this view wants its sound (it has some, its speaker's on and it's in
//!   sight). Not wanted, the node seals none and the extension can leave its microphone off; a sound frame that comes
//!   anyway is dropped unopened.
//! - **Sound** (sound.rs): each frame in turn to the player; while it plays, pictures wait for their moment on its
//!   clock (`PicturesOnClock`), so the two stay in step.
//! - **Lost:** pings every 5 s, a path silent for 15 s goes; again after 1, 2 and 4 s, then every 5 s, while it's
//!   open. With none attached for 10 s since it opened or the last went, it says "No direct path", and keeps trying.
//!
//! The key never leaves this module but sealed, and nothing here logs what a frame holds.

use std::collections::HashMap;
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::channel;
use std::time::{Duration, Instant};

use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use chacha20poly1305::aead::{Aead, KeyInit};
use chacha20poly1305::{ChaCha20Poly1305, Key, Nonce};
use hmac::{Hmac, Mac};
use next_board::{VideoFeed, VideoHint, VideoPhase, VideoPicture, pb};
use pointman_client::Client;
use rand_core::{OsRng, RngCore};
use serde_json::{Map, Value, json};
use sha2::Sha256;
use zeroize::Zeroizing;

use crate::locks::Mutex;
use crate::sound::{self, AudioInfo, Output, PicturesOnClock, SOUND};
use crate::{Shared, open};

/// What tells a video pane's paths from a call pane's (call_path.rs; Swift's DirectKind): the listener's route, the
/// attach's message names and its key's HKDF info. The handshake is one.
pub(crate) struct Kind {
    /// `/video` or `/call` on the node's listener
    pub route: &'static str,
    /// the app's message and the node's answer
    pub attach: &'static str,
    pub attached: &'static str,
    /// the attach key's HKDF info
    pub info: &'static [u8],
}

pub(crate) const VIDEO: Kind = Kind { route: "video", attach: "video_attach", attached: "video_attached", info: b"pointman-video-attach-v1" };
/// a call pane's (docs/dev/call.md, "On the direct paths"): after its attach, sealed frames both ways
pub(crate) const CALL: Kind = Kind { route: "call", attach: "call_attach", attached: "call_attached", info: b"pointman-call-attach-v1" };
/// at most this many bytes a frame on the wire
const MOST: usize = 4 << 20;
/// the nonce's direction for pictures from the node (its sound's is sound.rs's)
const PICTURES: u32 = 1;
/// captured_ms, seq, width, height
const HEADER: usize = 8 + 8 + 2 + 2;
const PING_EVERY: Duration = Duration::from_secs(5);
/// how long a new width has to hold before it's told (a panel being dragged doesn't restart a camera each step)
const SETTLE: Duration = Duration::from_millis(400);
const SILENCE: Duration = Duration::from_secs(15);
#[cfg(not(test))]
const NO_PATH_AFTER: Duration = Duration::from_secs(10);
#[cfg(test)]
const NO_PATH_AFTER: Duration = Duration::from_secs(1);
/// how long a path has to connect, and then to attach (the listener's own wait is 5 s)
const CONNECT_WITHIN: Duration = Duration::from_secs(3);
const ATTACH_WITHIN: Duration = Duration::from_secs(5);
/// how long a read waits before the path looks at whether it's stopped, a hint is due or it's time to ping
const TICK: Duration = Duration::from_millis(100);

// ---- the wire: pure, so it's tested against video.md's known answers without a socket

/// HKDF-SHA256 of the pane's key, no salt, the kind's info (`pointman-video-attach-v1`, `pointman-call-attach-v1`).
pub(crate) fn attach_key(key: &[u8; 32], kind: &Kind) -> Zeroizing<[u8; 32]> {
    let mut out = Zeroizing::new([0u8; 32]);
    hkdf::Hkdf::<Sha256>::new(None, key).expand(kind.info, out.as_mut()).expect("32 bytes is HKDF-SHA256's to give");
    out
}

fn proof_mac(who: &str, challenge: &[u8], id: &str, attach: &[u8; 32]) -> Hmac<Sha256> {
    let mut m = <Hmac<Sha256> as Mac>::new_from_slice(attach).expect("HMAC takes any key");
    m.update(who.as_bytes());
    m.update(challenge);
    m.update(id.as_bytes());
    m
}

/// What one side proves: HMAC-SHA256 under the attach key of who (`app`, `node`) ‖ the other's challenge ‖ the id.
pub(crate) fn proof(who: &str, challenge: &[u8], id: &str, attach: &[u8; 32]) -> String {
    B64.encode(proof_mac(who, challenge, id, attach).finalize().into_bytes())
}

/// This app's attach (`video_attach`, `call_attach`), once the node's hello has given its challenge.
pub(crate) fn attach_line(kind: &Kind, id: &str, mine: &[u8; 16], theirs: &[u8], attach: &[u8; 32]) -> String {
    json!({"t": kind.attach, "id": id, "challenge": B64.encode(mine), "proof": proof("app", theirs, id, attach)}).to_string()
}

/// The node's challenge from its hello: 16 bytes, base64. None for anything else.
pub(crate) fn hello_challenge(hello: &Value) -> Option<Vec<u8>> {
    if hello["t"] != "hello" || hello["v"].as_u64() != Some(1) {
        return None;
    }
    B64.decode(hello["challenge"].as_str()?).ok().filter(|c| c.len() == 16)
}

/// Whether the node's answer proves it holds the pane's key: `video_attached` (`call_attached`) for this pane, its
/// proof of ours.
pub(crate) fn node_proves(kind: &Kind, reply: &Value, id: &str, mine: &[u8; 16], attach: &[u8; 32]) -> bool {
    if reply["t"] != kind.attached || reply["id"].as_str() != Some(id) {
        return false;
    }
    let Some(proof) = reply["proof"].as_str().and_then(|p| B64.decode(p).ok()) else { return false };
    proof_mac("node", mine, id, attach).verify_slice(&proof).is_ok()
}

/// A frame's direction and seq, read from its nonce before any crypto; None for one too short or too big to be one,
/// or from neither direction.
pub(crate) fn place(wire: &[u8]) -> Option<(u32, u64)> {
    if wire.len() < 12 + 16 || wire.len() > MOST {
        return None;
    }
    let direction = u32::from_be_bytes(wire[0..4].try_into().ok()?);
    let seq = u64::from_be_bytes(wire[4..12].try_into().ok()?);
    (direction == PICTURES || direction == SOUND).then_some((direction, seq))
}

/// A picture as it came, opened.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Frame {
    pub captured_ms: u64,
    pub seq: u64,
    pub width: u16,
    pub height: u16,
    pub jpeg: Vec<u8>,
}

/// A picture frame, opened under the pane's key; None for one that doesn't open, isn't a picture, or whose inner seq
/// isn't its nonce's.
pub(crate) fn open_frame(wire: &[u8], key: &[u8; 32]) -> Option<Frame> {
    let (direction, seq) = place(wire)?;
    if direction != PICTURES || wire.len() < 12 + HEADER + 16 {
        return None;
    }
    let plain = ChaCha20Poly1305::new(Key::from_slice(key)).decrypt(Nonce::from_slice(&wire[..12]), &wire[12..]).ok()?;
    let n = |at: usize| u64::from_be_bytes(plain[at..at + 8].try_into().unwrap());
    let inner = n(8);
    if inner != seq {
        return None;
    }
    let w = u16::from_be_bytes([plain[16], plain[17]]);
    let h = u16::from_be_bytes([plain[18], plain[19]]);
    Some(Frame { captured_ms: n(0), seq, width: w, height: h, jpeg: plain[HEADER..].to_vec() })
}

/// A frame as the node seals it: the tests' node.
#[cfg(test)]
pub(crate) fn seal_frame(key: &[u8; 32], f: &Frame) -> Vec<u8> {
    let mut nonce = [0u8; 12];
    nonce[..4].copy_from_slice(&PICTURES.to_be_bytes());
    nonce[4..].copy_from_slice(&f.seq.to_be_bytes());
    let mut plain = vec![];
    plain.extend_from_slice(&f.captured_ms.to_be_bytes());
    plain.extend_from_slice(&f.seq.to_be_bytes());
    plain.extend_from_slice(&f.width.to_be_bytes());
    plain.extend_from_slice(&f.height.to_be_bytes());
    plain.extend_from_slice(&f.jpeg);
    let sealed = ChaCha20Poly1305::new(Key::from_slice(key)).encrypt(Nonce::from_slice(&nonce), plain.as_slice()).unwrap();
    [nonce.as_slice(), &sealed].concat()
}

/// The JPEG inside, decoded to BGRA. None: not a JPEG the image crate reads.
pub(crate) fn decode(f: &Frame) -> Option<VideoPicture> {
    let mut rgba = image::load_from_memory_with_format(&f.jpeg, image::ImageFormat::Jpeg).ok()?.into_rgba8();
    for px in rgba.pixels_mut() {
        px.0.swap(0, 2);
    }
    let (width, height) = rgba.dimensions();
    Some(VideoPicture { seq: f.seq, width, height, bgra: rgba.into_raw() })
}

/// What the pane said it sends (`opened`'s `video`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Info {
    pub width: u32,
    pub fps: f64,
    pub audio: Option<AudioInfo>,
}

/// `video_ctl hint` for what the view wants: the pane's own rate in sight (15 when it said none), 0 out of it; as wide
/// as the view, at most the pane's own width; and whether it wants the sound.
pub(crate) fn hint_line(id: &str, want: VideoHint, info: Option<Info>, audio: bool) -> Value {
    let fps = if want.visible { info.map_or(15, |i| (i.fps.round() as u32).max(1)) } else { 0 };
    let width = match info {
        Some(i) if i.width > 0 => want.width.min(i.width),
        _ => want.width,
    }
    .max(1);
    json!({"t": "video_ctl", "id": id, "op": "hint", "max_fps": fps, "max_width": width, "audio": audio})
}

/// Where the node can be reached (stream.proto's DirectPath): its listener's port and the machine's addresses. iroh's
/// id and relay are kept for when this app has iroh.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Direct {
    pub port: Option<u16>,
    pub addrs: Vec<String>,
}

/// One way to try: what the view calls it ("this Mac", "home"), and its `ws://` URL.
pub(crate) type Try = (String, String);

impl Direct {
    /// From `opened`'s or `direct`'s `direct`; None when it says no port (iroh only, or nothing).
    pub(crate) fn of(v: &Value) -> Option<Direct> {
        let port = v["port"].as_u64().filter(|p| (1..=65535).contains(p))? as u16;
        let addrs = v["addrs"].as_array().into_iter().flatten().filter_map(Value::as_str).filter(|a| a.len() <= 64).take(8).map(String::from).collect();
        Some(Direct { port: Some(port), addrs })
    }

    /// `ws://host:port/video` (`/call`): only what an address is made of (no zone, no host names), as Swift's.
    pub(crate) fn url(&self, host: &str, kind: &Kind) -> Option<String> {
        let port = self.port?;
        if host.is_empty() || !host.chars().all(|c| c.is_ascii_hexdigit() || c == '.' || c == ':') {
            return None;
        }
        let route = kind.route;
        Some(if host.contains(':') { format!("ws://[{host}]:{port}/{route}") } else { format!("ws://{host}:{port}/{route}") })
    }

    /// What to try, in order: this Mac's listener when the pane is on this Mac, then the machine's addresses
    /// (together). Each with what the view calls it.
    pub(crate) fn tries(&self, this_mac: bool, kind: &Kind) -> (Option<Try>, Vec<Try>) {
        let first = (this_mac || self.addrs.is_empty()).then(|| self.url("127.0.0.1", kind)).flatten().map(|u| ("this Mac".to_string(), u));
        let lan = self.addrs.iter().filter_map(|a| self.url(a, kind)).map(|u| ("home".to_string(), u)).collect();
        (first, lan)
    }
}

// ---- one pane's feed: what the view reads, what the path writes

struct Inner {
    newest: Option<VideoPicture>,
    /// the last seq taken from a path: one at or below it is dropped unopened
    taken: Option<u64>,
    phase: VideoPhase,
    want: Option<VideoHint>,
    /// when `want` last changed, and whether it's to go at once (first, or in or out of sight)
    want_at: Option<Instant>,
    urgent: bool,
    info: Option<Info>,
    direct: Option<Direct>,
    /// the path's thread has started
    running: bool,
    /// the speaker button: on until it's turned off
    speaker: bool,
    /// the last sound seq taken: sound is played in turn, an older or repeated one dropped
    sound_taken: Option<u64>,
    /// pictures waiting for their moment in the sound, while it plays
    pictures: PicturesOnClock,
}

pub(crate) struct Feed {
    pub id: String,
    /// its machine's name, for "No direct path to …"
    pub machine: String,
    this_mac: bool,
    key: Zeroizing<[u8; 32]>,
    inner: Mutex<Inner>,
    version: AtomicU64,
    stopped: AtomicBool,
    /// what the view wants changed since the path last told the node
    retell: AtomicBool,
    /// where its sound plays, while it's wanted and has come
    out: Mutex<Option<Arc<dyn Output>>>,
    /// what makes a player (sound.rs's; a test's fake)
    player: fn() -> Option<Arc<dyn Output>>,
}

impl VideoFeed for Feed {
    fn take(&self) -> Option<VideoPicture> {
        let out = self.out.lock().unwrap().clone();
        let mut i = self.inner.lock().unwrap();
        if let Some(o) = out
            && !i.pictures.is_empty()
        {
            return i.pictures.due(o.clock());
        }
        i.newest.take()
    }
    fn phase(&self) -> VideoPhase {
        self.inner.lock().unwrap().phase.clone()
    }
    fn version(&self) -> u64 {
        self.version.load(Ordering::Relaxed)
    }
    fn hint(&self, hint: VideoHint) {
        let mut i = self.inner.lock().unwrap();
        if i.want != Some(hint) {
            i.urgent |= i.want.is_none_or(|w| w.visible != hint.visible);
            i.want = Some(hint);
            i.want_at = Some(Instant::now());
            self.retell.store(true, Ordering::Relaxed);
            drop(i);
            self.sound_follows();
        }
    }
    fn has_sound(&self) -> bool {
        self.inner.lock().unwrap().info.is_some_and(|i| i.audio.is_some())
    }
    fn speaker(&self) -> bool {
        self.inner.lock().unwrap().speaker
    }
    fn set_speaker(&self, on: bool) {
        let mut i = self.inner.lock().unwrap();
        if i.speaker != on {
            i.speaker = on;
            i.urgent = true;
            drop(i);
            self.retell.store(true, Ordering::Relaxed);
            self.sound_follows();
            self.moved();
        }
    }
    fn pacing(&self) -> bool {
        self.out.lock().unwrap().is_some() && !self.inner.lock().unwrap().pictures.is_empty()
    }
}

impl Feed {
    pub(crate) fn new(id: &str, machine: &str, this_mac: bool, key: Zeroizing<[u8; 32]>) -> Arc<Feed> {
        Feed::with_player(id, machine, this_mac, key, sound::player)
    }

    pub(crate) fn with_player(id: &str, machine: &str, this_mac: bool, key: Zeroizing<[u8; 32]>, player: fn() -> Option<Arc<dyn Output>>) -> Arc<Feed> {
        Arc::new(Feed {
            id: id.into(),
            machine: machine.into(),
            this_mac,
            key,
            inner: Mutex::new(Inner {
                newest: None,
                taken: None,
                phase: VideoPhase::Opening,
                want: None,
                want_at: None,
                urgent: false,
                info: None,
                direct: None,
                running: false,
                speaker: true,
                sound_taken: None,
                pictures: PicturesOnClock::default(),
            }),
            version: AtomicU64::new(0),
            stopped: AtomicBool::new(false),
            retell: AtomicBool::new(false),
            out: Mutex::new(None),
            player,
        })
    }

    /// whether this view wants the pane's sound: it has some, its speaker's on, it's in sight, and it's open
    fn wants_sound(&self) -> bool {
        let i = self.inner.lock().unwrap();
        i.info.is_some_and(|i| i.audio.is_some()) && i.speaker && i.want.is_none_or(|w| w.visible) && !self.stopped.load(Ordering::Relaxed)
    }

    /// Not wanted any more: its player stops, and the pictures waiting on its clock show as they come.
    fn sound_follows(&self) {
        if self.wants_sound() {
            return;
        }
        if let Some(o) = self.out.lock().unwrap().take() {
            o.stop();
        }
        let mut i = self.inner.lock().unwrap();
        if let Some(p) = i.pictures.due(None) {
            i.newest = Some(p);
        }
    }

    /// A sound frame in turn, to the player (made with the first): None for one at or below the last taken.
    fn hear(&self, wire: &[u8], seq: u64) -> Result<(), ()> {
        if !self.wants_sound() || self.inner.lock().unwrap().sound_taken.is_some_and(|t| seq <= t) {
            return Ok(());
        }
        let Some(frame) = sound::open_sound(wire, &self.key) else { return Err(()) };
        self.inner.lock().unwrap().sound_taken = Some(frame.seq);
        let out = {
            let mut o = self.out.lock().unwrap();
            if o.is_none() {
                *o = (self.player)();
            }
            o.clone()
        };
        if let Some(o) = out {
            o.take(frame);
        }
        Ok(())
    }

    /// What to tell the node now, if a change is due: at once for the first or for going in or out of sight, else
    /// once a new width has held `SETTLE`. Nothing said of the view yet: the pane's own rate and width.
    fn due(&self) -> Option<Value> {
        if !self.retell.load(Ordering::Relaxed) {
            return None;
        }
        let mut i = self.inner.lock().unwrap();
        if !i.urgent && i.want_at.is_some_and(|t| t.elapsed() < SETTLE) {
            return None;
        }
        i.urgent = false;
        self.retell.store(false, Ordering::Relaxed);
        let want = i.want.unwrap_or(VideoHint { width: i.info.map_or(1280, |i| i.width.max(1)), visible: true });
        let audio = i.info.is_some_and(|i| i.audio.is_some()) && i.speaker && want.visible && !self.stopped.load(Ordering::Relaxed);
        Some(hint_line(&self.id, want, i.info, audio))
    }

    fn moved(&self) {
        self.version.fetch_add(1, Ordering::Relaxed);
    }

    fn set_phase(&self, p: VideoPhase) {
        let mut i = self.inner.lock().unwrap();
        if i.phase != p && !matches!(i.phase, VideoPhase::Closed(_)) {
            i.phase = p;
            drop(i);
            self.moved();
        }
    }

    /// The node's `opened`: what it sends and where it can be reached. Its path starts looking.
    pub(crate) fn opened(self: &Arc<Self>, opened: &Value) {
        let mut i = self.inner.lock().unwrap();
        let v = &opened["video"];
        if v.is_object() {
            i.info = Some(Info { width: v["width"].as_u64().unwrap_or(0) as u32, fps: v["fps"].as_f64().unwrap_or(0.), audio: AudioInfo::of(&v["audio"]) });
        }
        if let Some(d) = Direct::of(&opened["direct"]) {
            i.direct = Some(d);
        }
        drop(i);
        self.start();
    }

    /// `direct` with where the node is now: tried from the next look for a path; an attached one stays.
    pub(crate) fn reachable(self: &Arc<Self>, direct: &Value) {
        if let Some(d) = Direct::of(direct) {
            self.inner.lock().unwrap().direct = Some(d);
            self.start();
        }
    }

    /// The pane closed: its path goes, and the view says why.
    pub(crate) fn stop(&self, why: &str) {
        self.stopped.store(true, Ordering::Relaxed);
        self.inner.lock().unwrap().phase = VideoPhase::Closed(why.into());
        self.sound_follows();
        self.moved();
    }

    fn start(self: &Arc<Self>) {
        let mut i = self.inner.lock().unwrap();
        if i.running || i.direct.is_none() || self.stopped.load(Ordering::Relaxed) {
            return;
        }
        i.running = true;
        drop(i);
        let me = self.clone();
        let _ = std::thread::Builder::new().name("live-video".into()).spawn(move || paths(me));
    }

    /// A seq that's newer than the last taken: worth opening.
    fn fresh(&self, seq: u64) -> bool {
        self.inner.lock().unwrap().taken.is_none_or(|t| seq > t)
    }

    /// A picture decoded: the newest now, unless a newer one was taken meanwhile; while sound plays, held for its
    /// moment on the sound's clock.
    fn put(&self, p: VideoPicture, captured_ms: u64) {
        let playing = self.out.lock().unwrap().is_some();
        let mut i = self.inner.lock().unwrap();
        if i.taken.is_some_and(|t| p.seq <= t) {
            return;
        }
        i.taken = Some(p.seq);
        if playing {
            i.pictures.add(captured_ms, p);
        } else {
            i.newest = Some(p);
        }
        drop(i);
        self.moved();
    }
}

// ---- the path

type Socket = tungstenite::WebSocket<TcpStream>;

/// Connects to `url` and attaches, in `CONNECT_WITHIN` and `ATTACH_WITHIN`. The socket once the node's proof checks.
fn attach(url: &str, feed: &Feed) -> Result<Socket, String> {
    let rest = url.strip_prefix("ws://").ok_or("not a ws URL")?;
    let host = rest.split('/').next().unwrap_or_default();
    let addr: SocketAddr = host.to_socket_addrs().map_err(|e| e.to_string())?.next().ok_or("no address")?;
    let stream = TcpStream::connect_timeout(&addr, CONNECT_WITHIN).map_err(|e| e.to_string())?;
    stream.set_read_timeout(Some(ATTACH_WITHIN)).map_err(|e| e.to_string())?;
    stream.set_nodelay(true).ok();
    let (mut ws, _) = tungstenite::client::client(url, stream).map_err(|e| e.to_string())?;
    let line = |ws: &mut Socket| -> Result<Value, String> {
        loop {
            match ws.read().map_err(|e| e.to_string())? {
                tungstenite::Message::Text(t) => return serde_json::from_str(&t).map_err(|e| e.to_string()),
                tungstenite::Message::Close(_) => return Err("closed".into()),
                _ => {}
            }
        }
    };
    let theirs = hello_challenge(&line(&mut ws)?).ok_or("no hello")?;
    let mut mine = [0u8; 16];
    OsRng.fill_bytes(&mut mine);
    let ak = attach_key(&feed.key, &VIDEO);
    ws.send(tungstenite::Message::text(attach_line(&VIDEO, &feed.id, &mine, &theirs, &ak))).map_err(|e| e.to_string())?;
    if !node_proves(&VIDEO, &line(&mut ws)?, &feed.id, &mine, &ak) {
        return Err("the node didn't prove it".into());
    }
    ws.get_ref().set_read_timeout(Some(TICK)).map_err(|e| e.to_string())?;
    Ok(ws)
}

/// The first of `tries` that attaches, with what it's called; the others are let go.
fn race(tries: Vec<(String, String)>, feed: &Arc<Feed>) -> Option<(Socket, String)> {
    if tries.is_empty() {
        return None;
    }
    let (tx, rx) = channel();
    let n = tries.len();
    for (label, url) in tries {
        let (tx, f) = (tx.clone(), feed.clone());
        let _ = std::thread::Builder::new().name("live-video-try".into()).spawn(move || {
            let _ = tx.send(attach(&url, &f).map(|s| (s, label)));
        });
    }
    drop(tx);
    let won = rx.iter().take(n).find_map(Result::ok);
    // the rest, once they finish, are closed as they come
    if won.is_some() {
        std::thread::spawn(move || {
            for (mut s, _) in rx.iter().flatten() {
                let _ = s.close(None);
            }
        });
    }
    won
}

/// The pane's paths until it closes: find one, read it until it's lost, look again.
fn paths(feed: Arc<Feed>) {
    let mut since = Instant::now();
    let mut tries = 0u32;
    while !feed.stopped.load(Ordering::Relaxed) {
        let direct = feed.inner.lock().unwrap().direct.clone().unwrap_or_default();
        let (first, lan) = direct.tries(feed.this_mac, &VIDEO);
        let won = first.and_then(|f| race(vec![f], &feed)).or_else(|| race(lan, &feed));
        match won {
            Some((socket, label)) => {
                tries = 0;
                feed.set_phase(VideoPhase::Live { path: label });
                read(socket, &feed);
                since = Instant::now();
                if !feed.stopped.load(Ordering::Relaxed) {
                    feed.set_phase(VideoPhase::Attaching);
                }
            }
            None => {
                tries += 1;
                let wait = Duration::from_secs((1u64 << (tries - 1).min(3)).min(5));
                let until = Instant::now() + wait;
                while Instant::now() < until && !feed.stopped.load(Ordering::Relaxed) {
                    if since.elapsed() >= NO_PATH_AFTER {
                        feed.set_phase(VideoPhase::NoPath { machine: feed.machine.clone() });
                    } else if feed.phase() == VideoPhase::Opening {
                        feed.set_phase(VideoPhase::Attaching);
                    }
                    std::thread::sleep(TICK);
                }
            }
        }
    }
}

/// One attached path's frames until it ends, goes silent or brings one that doesn't open.
fn read(mut ws: Socket, feed: &Feed) {
    use tungstenite::{Error, Message};
    let mut heard = Instant::now();
    let mut pinged = Instant::now();
    // the new path hears what the view wants at once
    feed.inner.lock().unwrap().urgent = true;
    feed.retell.store(true, Ordering::Relaxed);
    let mut told: Option<Value> = None;
    loop {
        if feed.stopped.load(Ordering::Relaxed) || heard.elapsed() >= SILENCE {
            break;
        }
        if let Some(line) = feed.due() {
            if told.as_ref() != Some(&line) {
                if ws.send(Message::text(line.to_string())).is_err() {
                    break;
                }
                told = Some(line);
            }
        }
        if pinged.elapsed() >= PING_EVERY {
            pinged = Instant::now();
            if ws.send(Message::Ping(Default::default())).is_err() {
                break;
            }
        }
        match ws.read() {
            Ok(Message::Binary(wire)) => {
                heard = Instant::now();
                if wire.is_empty() {
                    continue;
                }
                let Some((direction, seq)) = place(&wire) else { break };
                if direction == SOUND {
                    if feed.hear(&wire, seq).is_err() {
                        break;
                    }
                    continue;
                }
                if !feed.fresh(seq) {
                    continue;
                }
                let Some(frame) = open_frame(&wire, &feed.key) else { break };
                if let Some(p) = decode(&frame) {
                    feed.put(p, frame.captured_ms);
                }
            }
            Ok(Message::Close(_)) => break,
            Ok(_) => heard = Instant::now(),
            Err(Error::Io(e)) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {}
            Err(_) => break,
        }
    }
    let _ = ws.close(None);
    let _ = ws.flush();
}

// ---- the panes opened here

/// The video panes opened from here, by id, and `opened`s that beat CreatePane's answer.
#[derive(Default)]
pub(crate) struct Videos {
    feeds: HashMap<String, Arc<Feed>>,
    early: HashMap<String, Value>,
}

/// A pane's feed, if this app opened it.
pub(crate) fn feed(shared: &Shared, pane: &str) -> Option<Arc<Feed>> {
    shared.videos.lock().unwrap().feeds.get(pane).cloned()
}

/// A `paneCtl` for a video pane: `opened` and `direct` reach its feed (kept till the feed is made, for an `opened`
/// that came first), `closed` stops it.
pub(crate) fn ctl(shared: &Shared, id: &str, f: &Value) {
    let mut v = shared.videos.lock().unwrap();
    if let Some(o) = f.get("opened").filter(|o| o.get("video").is_some() || o.get("direct").is_some()) {
        match v.feeds.get(id).cloned() {
            Some(feed) => {
                drop(v);
                feed.opened(o);
            }
            None => {
                // another device's video panes say `opened` too: kept few, as they never get a feed here
                if v.early.len() >= 16 {
                    v.early.clear();
                }
                v.early.insert(id.into(), o.clone());
            }
        }
    } else if let Some(d) = f.get("direct").map(|d| &d["direct"]).filter(|d| d.is_object()) {
        if let Some(feed) = v.feeds.get(id).cloned() {
            drop(v);
            feed.reachable(d);
        }
    } else if let Some(c) = f.get("closed") {
        v.early.remove(id);
        if let Some(feed) = v.feeds.remove(id) {
            drop(v);
            feed.stop(&next_board::pane_closed(c["reason"].as_str()));
        }
    }
}

fn keep(shared: &Shared, feed: Arc<Feed>) {
    let mut v = shared.videos.lock().unwrap();
    let early = v.early.remove(&feed.id);
    v.feeds.insert(feed.id.clone(), feed.clone());
    drop(v);
    if let Some(o) = early {
        feed.opened(&o);
    }
}

/// An extension's pane as its manifest says it (the board's extensions list): whether it's a video one, and the
/// machines running the extension, by name. None while the list hasn't come.
pub(crate) fn manifest(shared: &Shared, ext: &str, open: Option<&str>) -> Option<(bool, Vec<String>)> {
    let st = shared.state.lock().unwrap();
    let list = st.extensions.as_ref()?;
    let Some(e) = list.iter().find(|e| e.id == ext) else { return Some((false, vec![])) };
    let e = serde_json::to_value(e).unwrap_or_default();
    let panes = e["panes"].as_array().cloned().unwrap_or_default();
    let pane = match open {
        Some(o) => panes.iter().find(|p| p["id"].as_str() == Some(o)),
        None => panes.first(),
    };
    let video = pane.is_some_and(|p| p["format"] == "FORMAT_VIDEO");
    let mut running: Vec<String> = e["nodes"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|n| n["state"] == "running")
        .filter_map(|n| n["machine"]["name"].as_str().or(n["machine"]["id"].as_str()).map(String::from))
        .collect();
    running.sort();
    running.dedup();
    Some((video, running))
}

/// The signed open's payload: the pane, where, and the key it carries (video.md, "Opening one").
pub(crate) fn open_payload(ext: &str, open: &str, target: &Value, machine: &str, ws: &str, sealed: &str, open_id: &str, ts: i64, nonce: &str) -> String {
    let fields = [
        ("op", Value::from("pane.open")),
        ("extension", ext.into()),
        ("open", open.into()),
        ("target", if target.is_object() { target.clone() } else { json!({}) }),
        ("sealed_key_sha256", open::sealed_key_sha256(sealed).into()),
        ("open_id", open_id.into()),
    ];
    next_device::payload(ws, Some(machine), &fields, ts, nonce)
}

/// A layout's pane opened as its manifest says: a video one with a key of its own (`open`; `device` says whether this
/// Mac's device can sign), any other as before (pane_open.rs). While the extensions list hasn't come, it's asked for
/// and the open waits for it, at most 15 s, on a thread of its own; what goes wrong then is a refused open's words.
pub(crate) fn open_pane(shared: &Arc<Shared>, client: &Client, spec: &Map<String, Value>, device: Result<(), String>) -> Result<(), String> {
    let word = |k: &str| spec.get(k).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).map(String::from);
    let ext = word("extension").ok_or("That pane names no extension.")?;
    let pane = word("open");
    if let Some(known) = manifest(shared, &ext, pane.as_deref()) {
        return opened_as(shared, client, spec, known, device);
    }
    shared.want(crate::Want::Extensions);
    let (s, c, spec) = (shared.clone(), client.clone(), spec.clone());
    std::thread::Builder::new()
        .name("live-video-wait".into())
        .spawn(move || {
            let end = Instant::now() + Duration::from_secs(15);
            let known = loop {
                if let Some(k) = manifest(&s, &ext, pane.as_deref()) {
                    break k;
                }
                if Instant::now() > end {
                    // no list: opened as panes were before there were video ones
                    break (false, vec![]);
                }
                std::thread::sleep(Duration::from_millis(100));
            };
            if let Err(e) = opened_as(&s, &c, &spec, known, device) {
                s.state.lock().unwrap().refused.push(format!("Couldn't open {ext}'s pane: {e}"));
                s.changed();
            }
        })
        .map(|_| ())
        .map_err(|e| e.to_string())
}

fn opened_as(shared: &Arc<Shared>, client: &Client, spec: &Map<String, Value>, (video, running): (bool, Vec<String>), device: Result<(), String>) -> Result<(), String> {
    if video {
        device?;
        open(shared, client, spec, running)
    } else {
        crate::pane_open::open(shared, client, spec)
    }
}

/// Opens `spec`'s video pane, signed by this Mac's device, on a thread of its own (the person may be asked to check
/// the machine's key first): its key sealed to the machine, then core's CreatePane. The pane is listed once core has
/// it, and its feed held here. What went wrong goes where a refused open's words go.
pub(crate) fn open(shared: &Arc<Shared>, client: &Client, spec: &Map<String, Value>, running: Vec<String>) -> Result<(), String> {
    let mut req = crate::pane_open::request(spec)?;
    let ext = req["extension"]["id"].as_str().unwrap_or_default().to_string();
    let open = req["open"].as_str().unwrap_or_default().to_string();
    let machine = match spec.get("machine").and_then(Value::as_str).map(str::trim).filter(|m| !m.is_empty()) {
        Some(m) => m.to_string(),
        None => running.first().cloned().ok_or_else(|| format!("No machine runs the {ext} extension now."))?,
    };
    let device = shared.key.lock().unwrap().clone().ok_or(next_board::APPROVE)?;
    let key_name = next_board::arranged::key(spec);
    if !shared.state.lock().unwrap().layout.asking.insert(key_name.clone()) {
        return Ok(());
    }
    let (shared, client) = (shared.clone(), client.clone());
    let spawned = std::thread::Builder::new().name("live-video-open".into()).spawn(move || {
        let trust = shared.trust();
        let done = (|| -> Result<pb::Pane, String> {
            let me: Value = futures::executor::block_on(client.call("GetMe", &json!({}))).map_err(|e| e.to_string())?;
            let ws = me["me"]["workspaces"][0]["id"].as_str().filter(|w| !w.is_empty()).ok_or("You're in no workspace here.")?.to_string();
            let machines = open::list_machines(&client, &ws)?;
            let (m, machine_key) = open::sealing_key(&machines, &machine, &trust, &mut |n, f| crate::ask(&shared, n, f))?;
            let mut key = Zeroizing::new([0u8; 32]);
            OsRng.fill_bytes(key.as_mut());
            let sealed = open::seal_terminal_key(&key, &machine_key, &m.name, "video")?;
            let open_id = open::open_id();
            let target = req.get("target").cloned().unwrap_or(json!({}));
            let payload = open_payload(&ext, &open, &target, &m.name, &ws, &sealed, &open_id, next_device::now(), &next_device::nonce());
            let signed = device.sign(&payload).map_err(|e| e.to_string())?;
            req["workspace"] = json!({"id": ws});
            req["machine"] = json!({"id": m.id});
            req["sealedKey"] = sealed.into();
            req["openId"] = open_id.into();
            req["signed"] = signed.json();
            let made: Value = futures::executor::block_on(client.call("CreatePane", &req)).map_err(|e| e.to_string())?;
            let pane: pb::Pane = serde_json::from_value(made["pane"].clone()).map_err(|e| e.to_string())?;
            let id = pane.id.clone().filter(|i| !i.is_empty()).ok_or("Core's answer had no pane.")?;
            let this_mac = shared.local.lock().unwrap().as_ref().is_some_and(|l| l.machine == m.name);
            keep(&shared, Feed::new(&id, &m.name, this_mac, key));
            Ok(pane)
        })();
        let mut st = shared.state.lock().unwrap();
        st.layout.asking.remove(&key_name);
        match done {
            Ok(p) => {
                if !st.panes.iter().any(|q| q.id == p.id) {
                    st.panes.push(p);
                }
            }
            Err(e) => st.refused.push(format!("Couldn't open {ext}'s pane: {}", crate::writes::words(&e))),
        }
        drop(st);
        shared.changed();
    });
    spawned.map(|_| ()).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use std::net::TcpListener;

    use super::*;

    fn hex(s: &str) -> Vec<u8> {
        (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect()
    }

    fn counting(from: u8) -> [u8; 16] {
        std::array::from_fn(|i| from + i as u8)
    }

    const KEY: [u8; 32] = {
        let mut k = [0u8; 32];
        let mut i = 0;
        while i < 32 {
            k[i] = i as u8;
            i += 1;
        }
        k
    };

    #[test]
    fn a_frame_and_the_attach_proofs_are_video_mds_known_answers() {
        let wire = hex("000000010000000000000007ebfcddef10ccd315b795d6653f48fd5617973d7c440d760e9a89ce6b9ee3bbaa0e0f168d40124bfe");
        assert_eq!(wire.len(), 52);
        assert_eq!(place(&wire), Some((1, 7)));
        let f = open_frame(&wire, &KEY).expect("it opens");
        assert_eq!(f, Frame { captured_ms: 1760576400123, seq: 7, width: 1280, height: 720, jpeg: vec![0xff, 0xd8, 0xff, 0xd9] });
        assert_eq!(seal_frame(&KEY, &f), wire, "the tests' node seals it as the node does");
        let ak = attach_key(&KEY, &VIDEO);
        assert_eq!(ak.as_slice(), hex("b46a5827981dd50a2d78a7106f7817700b6ed3b0404b0e33f751779ca3bb2662").as_slice());
        assert_eq!(proof("app", &counting(0x10), "pane_31", &ak), "9fBCl7AeN4bh4ukPztTMp8v3lzPqKrSQ8CeG4SoKk90=");
        let node = json!({"t": "video_attached", "id": "pane_31", "proof": "YoDhlcc086VOrJmvIaqzrLJpZdoMfC1HT5Dzq/15pGA="});
        assert!(node_proves(&VIDEO, &node, "pane_31", &counting(0x20), &ak));
        assert!(!node_proves(&VIDEO, &node, "pane_32", &counting(0x20), &ak), "another pane's");
        assert!(!node_proves(&VIDEO, &node, "pane_31", &counting(0x21), &ak), "a proof of another challenge");
    }

    #[test]
    fn a_frame_that_isnt_ours_or_isnt_a_picture_doesnt_open() {
        let wire = hex("000000010000000000000007ebfcddef10ccd315b795d6653f48fd5617973d7c440d760e9a89ce6b9ee3bbaa0e0f168d40124bfe");
        let mut other = KEY;
        other[0] = 9;
        assert_eq!(open_frame(&wire, &other), None, "another key");
        let mut moved = wire.clone();
        moved[11] = 8;
        assert_eq!(place(&moved), Some((1, 8)));
        assert_eq!(open_frame(&moved, &KEY), None, "its nonce changed on the way");
        let sound = hex("000000020000000000000003ce27d550ab5189aaf9d997d100abc13cc18bf19f7b40cde1bbc0cc6d7fc291c403967db6464ea617");
        assert_eq!(place(&sound), Some((2, 3)), "sound is told by its direction");
        assert_eq!(open_frame(&sound, &KEY), None, "and isn't a picture");
        let mut third = wire.clone();
        third[3] = 3;
        assert_eq!(place(&third), None, "neither direction");
        assert_eq!(place(&wire[..27]), None, "too short");
    }

    #[test]
    fn the_hint_is_the_panes_rate_in_sight_and_none_out_of_it() {
        let info = Some(Info { width: 1280, fps: 15., audio: None });
        let h = hint_line("pane_31", VideoHint { width: 1800, visible: true }, info, false);
        assert_eq!(h, json!({"t": "video_ctl", "id": "pane_31", "op": "hint", "max_fps": 15, "max_width": 1280, "audio": false}));
        let h = hint_line("pane_31", VideoHint { width: 640, visible: false }, info, false);
        assert_eq!((h["max_fps"].as_u64(), h["max_width"].as_u64()), (Some(0), Some(640)));
        assert_eq!(hint_line("pane_31", VideoHint { width: 900, visible: true }, None, false)["max_fps"], 15, "15 when it said none");
    }

    #[test]
    fn this_mac_is_tried_first_only_for_a_pane_on_this_mac() {
        let d = Direct::of(&json!({"port": 7744, "addrs": ["192.168.1.20", "fd7a::1", "host.local"], "iroh": "abc"})).unwrap();
        let (first, lan) = d.tries(true, &VIDEO);
        assert_eq!(first, Some(("this Mac".into(), "ws://127.0.0.1:7744/video".into())));
        assert_eq!(lan.iter().map(|(_, u)| u.as_str()).collect::<Vec<_>>(), ["ws://192.168.1.20:7744/video", "ws://[fd7a::1]:7744/video"], "no host names");
        assert_eq!(d.tries(false, &VIDEO).0, None, "another machine's: not this Mac's own node");
        assert_eq!(Direct::of(&json!({"iroh": "abc"})), None, "iroh only: nothing this app can reach yet");
    }

    /// A JPEG of `w` × `h`, all one colour (RGB).
    fn jpeg(w: u32, h: u32, rgb: [u8; 3]) -> Vec<u8> {
        let img = image::RgbImage::from_pixel(w, h, image::Rgb(rgb));
        let mut out = std::io::Cursor::new(vec![]);
        img.write_to(&mut out, image::ImageFormat::Jpeg).unwrap();
        out.into_inner()
    }

    /// The node's side of one path on a listener: its hello, our attach checked, its proof, then `frames` and what the
    /// app sent it after.
    fn node(key: [u8; 32], id: &'static str, frames: Vec<Vec<u8>>) -> (u16, std::sync::mpsc::Receiver<Value>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut ws = tungstenite::accept(stream).unwrap();
            let challenge = counting(0x40);
            ws.send(tungstenite::Message::text(json!({"t": "hello", "v": 1, "challenge": B64.encode(challenge)}).to_string())).unwrap();
            let attach: Value = serde_json::from_str(&ws.read().unwrap().into_text().unwrap()).unwrap();
            let ak = attach_key(&key, &VIDEO);
            assert_eq!(attach["t"], "video_attach");
            assert_eq!(attach["proof"].as_str().unwrap(), proof("app", &challenge, id, &ak), "the app proves it holds the key");
            let theirs = B64.decode(attach["challenge"].as_str().unwrap()).unwrap();
            ws.send(tungstenite::Message::text(json!({"t": "video_attached", "id": id, "proof": proof("node", &theirs, id, &ak)}).to_string())).unwrap();
            for f in frames {
                ws.send(tungstenite::Message::binary(f)).unwrap();
            }
            ws.get_ref().set_read_timeout(Some(Duration::from_millis(200))).unwrap();
            let end = Instant::now() + Duration::from_secs(5);
            while Instant::now() < end {
                if let Ok(tungstenite::Message::Text(t)) = ws.read() {
                    let _ = tx.send(serde_json::from_str::<Value>(&t).unwrap());
                }
            }
        });
        (port, rx)
    }

    fn until(what: &str, mut ok: impl FnMut() -> bool) {
        let end = Instant::now() + Duration::from_secs(10);
        while !ok() {
            assert!(Instant::now() < end, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn a_pane_on_this_mac_attaches_draws_the_newest_picture_and_tells_the_node_no_sound() {
        let id = "pane_31";
        let frame = |seq: u64, rgb: [u8; 3]| seal_frame(&KEY, &Frame { captured_ms: 1, seq, width: 32, height: 16, jpeg: jpeg(32, 16, rgb) });
        // seq 2, then 1 (late: dropped unopened), then a sound frame (dropped), then 3
        let sound = hex("000000020000000000000003ce27d550ab5189aaf9d997d100abc13cc18bf19f7b40cde1bbc0cc6d7fc291c403967db6464ea617");
        let (port, told) = node(KEY, id, vec![frame(2, [255, 0, 0]), frame(1, [0, 255, 0]), sound, frame(3, [0, 0, 255])]);
        let feed = Feed::new(id, "mac-m4", true, Zeroizing::new(KEY));
        feed.hint(VideoHint { width: 600, visible: true });
        feed.opened(&json!({"format": "PANE_FORMAT_VIDEO", "video": {"codec": "mjpeg", "width": 1280, "height": 720, "fps": 10}, "direct": {"port": port}}));
        until("live on this Mac", || feed.phase() == VideoPhase::Live { path: "this Mac".into() });
        until("seq 3 taken", || feed.inner.lock().unwrap().taken == Some(3));
        let p = feed.take().expect("the newest");
        assert_eq!((p.seq, p.width, p.height), (3, 32, 16));
        let px = &p.bgra[(8 * 32 + 16) * 4..][..4];
        assert!(px[0] > 200 && px[2] < 60 && px[3] == 255, "blue, in BGRA: {px:?}");
        assert_eq!(feed.take(), None, "taken once");
        let first = told.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(first, json!({"t": "video_ctl", "id": id, "op": "hint", "max_fps": 10, "max_width": 600, "audio": false}));
        let asked = Instant::now();
        feed.hint(VideoHint { width: 500, visible: true });
        let next = told.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(next["max_width"], 500);
        assert!(asked.elapsed() >= SETTLE, "a new width waits to hold a moment");
        feed.hint(VideoHint { width: 500, visible: false });
        let next = told.recv_timeout(Duration::from_millis(SETTLE.as_millis() as u64 - 100)).expect("at once");
        assert_eq!(next["max_fps"], 0, "out of sight: paused");
        feed.stop("closed");
        assert_eq!(feed.phase(), VideoPhase::Closed("closed".into()));
    }

    /// the sound test's player: what it was given, and a clock the test sets
    static HEARD: std::sync::Mutex<Option<Arc<sound::Heard>>> = std::sync::Mutex::new(None);

    fn heard() -> Option<Arc<dyn Output>> {
        HEARD.lock().unwrap().clone().map(|h| h as Arc<dyn Output>)
    }

    #[test]
    fn a_pane_with_sound_plays_it_in_turn_shows_its_pictures_on_its_clock_and_the_speaker_turns_it_off() {
        let id = "pane_32";
        let aac = vec![0xff, 0xf1, 0x50, 0x80, 0x01, 0x1f, 0xfc, 0x21];
        let s = |seq: u64, at: u64| sound::seal_sound(&KEY, &sound::SoundFrame { captured_ms: at, seq, adts: aac.clone() });
        let pic = seal_frame(&KEY, &Frame { captured_ms: 1_200, seq: 0, width: 8, height: 8, jpeg: jpeg(8, 8, [10, 200, 10]) });
        // sound 0, the picture, sound 0 again (a repeat: dropped), sound 1
        let (port, told) = node(KEY, id, vec![s(0, 1_000), pic, s(0, 1_000), s(1, 1_100)]);
        let h = Arc::new(sound::Heard { frames: Mutex::new(vec![]), clock: Mutex::new(Some(1_100)), stopped: AtomicBool::new(false) });
        *HEARD.lock().unwrap() = Some(h.clone());
        let feed = Feed::with_player(id, "mac-m4", true, Zeroizing::new(KEY), heard);
        feed.hint(VideoHint { width: 600, visible: true });
        feed.opened(&json!({"video": {"codec": "mjpeg", "width": 8, "height": 8, "fps": 10, "audio": {"codec": "aac", "rate": 44100, "channels": 2}},
            "direct": {"port": port}}));
        let first = told.recv_timeout(sound::WAIT).unwrap();
        assert_eq!(first["audio"], true, "it has sound, its speaker's on and it's in sight: {first}");
        assert!(feed.has_sound() && feed.speaker());
        until("both sound frames, in turn", || h.frames.lock().unwrap().len() == 2);
        assert_eq!(h.frames.lock().unwrap().iter().map(|f| f.seq).collect::<Vec<_>>(), [0, 1], "the repeat dropped");
        until("the picture held", || feed.pacing());
        assert_eq!(feed.take(), None, "captured at 1.2 s: not yet, the sound's at 1.1 s");
        *h.clock.lock().unwrap() = Some(1_250);
        assert_eq!(feed.take().map(|p| (p.width, p.height)), Some((8, 8)), "its moment came");
        feed.set_speaker(false);
        let off = told.recv_timeout(Duration::from_millis(SETTLE.as_millis() as u64 - 100)).expect("at once");
        assert_eq!(off["audio"], false, "the speaker off: the node stops the sound");
        assert!(h.stopped.load(Ordering::Relaxed), "and the player stops");
        feed.stop("closed");
        *HEARD.lock().unwrap() = None;
    }

    #[test]
    fn a_node_that_cant_prove_the_key_is_never_read_and_with_none_for_10s_it_says_no_path() {
        let (port, _) = {
            // a node with another key: its proof won't check
            let mut other = KEY;
            other[5] ^= 1;
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let port = listener.local_addr().unwrap().port();
            std::thread::spawn(move || {
                for stream in listener.incoming().flatten() {
                    let mut ws = tungstenite::accept(stream).unwrap();
                    ws.send(tungstenite::Message::text(json!({"t": "hello", "v": 1, "challenge": B64.encode(counting(1))}).to_string())).unwrap();
                    let attach: Value = serde_json::from_str(&ws.read().unwrap().into_text().unwrap()).unwrap();
                    let theirs = B64.decode(attach["challenge"].as_str().unwrap()).unwrap();
                    let _ = ws.send(tungstenite::Message::text(json!({"t": "video_attached", "id": "pane_9", "proof": proof("node", &theirs, "pane_9", &attach_key(&other, &VIDEO))}).to_string()));
                    let _ = ws.send(tungstenite::Message::binary(seal_frame(&other, &Frame { captured_ms: 1, seq: 1, width: 2, height: 2, jpeg: jpeg(2, 2, [9, 9, 9]) })));
                }
            });
            (port, ())
        };
        let feed = Feed::new("pane_9", "mac-m4", true, Zeroizing::new(KEY));
        assert!(attach(&format!("ws://127.0.0.1:{port}/video"), &feed).is_err(), "refused: its proof doesn't check");
        feed.opened(&json!({"direct": {"port": port}}));
        until("attaching", || feed.phase() == VideoPhase::Attaching);
        until("no path after 10 s", || feed.phase() == VideoPhase::NoPath { machine: "mac-m4".into() });
        assert_eq!(feed.take(), None, "nothing drawn from it");
        feed.stop("closed");
    }

    /// open.rs's tests' machine: its private key is 32 nines
    const MACHINE_PUBLIC: &str = "V9tLNZ8jrl4Ubk4lEgVnBHIlBjSMFQwUdT0Mkz0E1CE=";

    /// The node's side of the sealed key (pointman-vault's unseal_terminal_key): the key, if it opens for this
    /// machine and kind.
    fn node_unseals(sealed: &str, machine: &str, kind: &str) -> Option<[u8; 32]> {
        use chacha20poly1305::aead::Payload;
        use x25519_dalek::{PublicKey, StaticSecret};
        let raw = B64.decode(sealed).ok()?;
        let (eph, rest) = raw.split_at(32);
        let (nonce, body) = rest.split_at(12);
        let secret = StaticSecret::from([9u8; 32]);
        let shared = secret.diffie_hellman(&PublicKey::from(<[u8; 32]>::try_from(eph).ok()?));
        let salt = [eph, PublicKey::from(&secret).as_bytes()].concat();
        let mut okm = [0u8; 32];
        hkdf::Hkdf::<Sha256>::new(Some(&salt), shared.as_bytes()).expand(b"pointman terminal v1", &mut okm).unwrap();
        let aad = format!("{machine}\n{kind}");
        let key = ChaCha20Poly1305::new(Key::from_slice(&okm)).decrypt(Nonce::from_slice(nonce), Payload { msg: body, aad: aad.as_bytes() }).ok()?;
        key.try_into().ok()
    }

    #[test]
    fn a_screens_live_pane_opens_signed_with_a_video_key_and_its_pictures_come_on_its_path() {
        use next_board::Board;
        use next_device::stand_in::{self, StandIn, verify};
        let signer = Arc::new(StandIn::new());
        let key = next_device::DeviceKey::new(signer.clone());
        let fp = key.fingerprint().unwrap();
        let (url, seen) = stand_in::core(move |method, path, _| match (method, path.split('?').next().unwrap()) {
            ("GET", "/v1/me") => (200, json!({"me": {"id": "mem_2", "handle": "james", "workspaces": [{"id": "ws_1"}]}})),
            // this test's device, in: the board's own device check reads this list, and a device it doesn't find is a Problem
            ("GET", "/v1/me/devices") => (200, json!({"devices": [{"id": "dev_9", "fingerprint": fp, "state": "STATE_JOINED"}]})),
            ("GET", p) if p.ends_with("/extensions") => (200, json!({"extensions": [{"id": "screen", "name": "screen",
                "panes": [{"id": "live", "title": "Screen", "format": "FORMAT_VIDEO"}],
                "nodes": [{"machine": {"id": "machine_4", "name": "mac-m4"}, "state": "running"}]}]})),
            ("GET", p) if p.ends_with("/machines") => (200, json!({"machines": [{"id": "machine_4", "name": "mac-m4", "key": MACHINE_PUBLIC}]})),
            ("POST", "/v1/workspaces/ws_1/panes") => (200, json!({"pane": {"id": "pane_31", "extension": {"id": "screen"}, "open": "live",
                "machine": {"id": "machine_4", "name": "mac-m4"}, "state": "STATE_OPENING", "format": "PANE_FORMAT_VIDEO"}})),
            _ => (200, json!({})),
        });
        let mut b = crate::LiveBoard::open(&url, "tok");
        *b.shared.key.lock().unwrap() = Some(key);
        b.shared.want(crate::Want::Device);
        until("this Mac's device in", || b.device_state() == Some(next_board::DeviceState::In));
        let trust = Arc::new(next_device::trust::MachineTrust::in_memory());
        trust.trust(&next_device::trust::fingerprint_of_key(MACHINE_PUBLIC).unwrap(), "machine_4").unwrap();
        *b.shared.trust.lock().unwrap() = Some(trust);
        until("the extensions", || b.shared.state.lock().unwrap().extensions.is_some());
        let spec = json!({"kind": "extension", "extension": "screen", "open": "live", "target": {"display": 1}, "thread": "thr_28818"});
        b.open_pane(spec.as_object().unwrap()).unwrap();
        until("the pane listed", || b.panes().iter().any(|p| p.id.as_deref() == Some("pane_31")));
        let feed = b.video_feed("pane_31").expect("this app opened it: its feed is here");
        assert_eq!(feed.phase(), VideoPhase::Opening);
        // what core was asked: the machine, a key sealed to it as a video's, the open signed by this device
        let req = seen.lock().unwrap().iter().find(|(m, p, _)| m == "POST" && p.ends_with("/panes")).map(|(_, _, r)| r.clone()).unwrap();
        assert_eq!(req["machine"]["id"], "machine_4", "the first machine running screen");
        assert_eq!(req["extension"]["id"], "screen");
        let sealed = req["sealedKey"].as_str().unwrap();
        let key = node_unseals(sealed, "mac-m4", "video").expect("the node opens it as a video pane's key");
        assert_eq!(node_unseals(sealed, "mac-m4", "shell"), None, "and not as a terminal's");
        let signed = &req["signed"];
        let payload = signed["payload"].as_str().unwrap();
        let sig = B64.decode(signed["signature"].as_str().unwrap()).unwrap();
        assert!(verify(&signer.public_key_bytes(), format!("{}{payload}", next_device::DOMAIN).as_bytes(), &sig));
        let p: Value = serde_json::from_str(payload).unwrap();
        assert_eq!((p["op"].as_str(), p["extension"].as_str(), p["open"].as_str()), (Some("pane.open"), Some("screen"), Some("live")));
        assert_eq!((p["machine"].as_str(), p["ws"].as_str()), (Some("mac-m4"), Some("ws_1")));
        assert_eq!(p["target"], json!({"display": 1}));
        assert_eq!(p["open_id"], req["openId"]);
        assert_eq!(p["sealed_key_sha256"].as_str().unwrap(), open::sealed_key_sha256(sealed));
        // the node says where it is: its picture comes on that path, under the key it unsealed
        let pic = seal_frame(&key, &Frame { captured_ms: 1, seq: 0, width: 8, height: 8, jpeg: jpeg(8, 8, [200, 200, 200]) });
        let (port, _) = node(key, "pane_31", vec![pic]);
        ctl(&b.shared, "pane_31", &json!({"pane": {"id": "pane_31"}, "opened": {"format": "PANE_FORMAT_VIDEO", "title": "Screen",
            "video": {"codec": "mjpeg", "width": 8, "height": 8, "fps": 10}, "direct": {"port": port}}}));
        until("the picture", || feed.version() > 0 && feed.take().is_some_and(|p| (p.width, p.height) == (8, 8)));
        assert!(matches!(feed.phase(), VideoPhase::Live { .. }));
        ctl(&b.shared, "pane_31", &json!({"pane": {"id": "pane_31"}, "closed": {"reason": "no_viewer"}}));
        assert!(matches!(feed.phase(), VideoPhase::Closed(_)), "closed: its path goes");
        assert!(b.video_feed("pane_31").is_none());
    }

    #[test]
    fn a_layout_pane_is_video_by_its_manifest_and_opens_on_the_first_machine_running_it() {
        let payload = open_payload("screen", "live", &json!({"display": 1}), "mac-m4", "ws_1", "AAAA", "oid_0123456789abcdef", 1791800000, "00");
        let p: Value = serde_json::from_str(&payload).unwrap();
        assert_eq!(p["op"], "pane.open");
        assert_eq!((p["extension"].as_str(), p["open"].as_str(), p["machine"].as_str()), (Some("screen"), Some("live"), Some("mac-m4")));
        assert_eq!(p["target"], json!({"display": 1}));
        assert_eq!(p["sealed_key_sha256"], open::sealed_key_sha256("AAAA"));
        assert_eq!(p["open_id"], "oid_0123456789abcdef");
        let none: Value = serde_json::from_str(&open_payload("cam", "live", &Value::Null, "m", "ws_1", "AAAA", "oid_0123456789abcdef", 1, "00")).unwrap();
        assert_eq!(none["target"], json!({}), "{{}} when none, as Swift signs it");
    }
}
