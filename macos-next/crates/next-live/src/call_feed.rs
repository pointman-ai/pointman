//! A call pane's feed (docs/dev/call.md; Swift's Panes/PaneCall.swift CallFeed, CallFrame, CallSeq): the path it finds
//! and keeps (call_path.rs), the voices it hands the sound card and the mic it sends (call_sound.rs), and what the call
//! says, for the call view (next-board's `CallFeed`).
//!
//! - **Frames,** after `call_attached`, both ways: `nonce ‖ ciphertext ‖ tag`, ChaCha20-Poly1305 under the pane's key
//!   with no associated data, the nonce `u32 BE direction ‖ u64 BE seq`. Each direction counts its own seq from 0, so
//!   the one key never seals two frames under one nonce: 2 the agents' voices down, 3 the mic up, 4 the call's events
//!   down (JSON), 5 this app's controls up (JSON), 6 your shares up and 7 someone else's down (call-video.md). A sound
//!   frame seals `u64 captured_ms ‖ u64 seq ‖ one Opus packet`; a share frame `u64 captured_ms ‖ u64 seq ‖ u16 share_no
//!   ‖ u16 width ‖ u16 height ‖ one whole JPEG`.
//! - **Shares up (6):** newest wins: each share keeps one picture waiting, a newer one replacing it, and one share frame
//!   goes per turn of the path, after the mic and the controls, so the voice is never stuck behind pictures. Until the
//!   call's `share {on: true}` for it comes back, a share's newest goes again every 1 s.
//! - **Shares down (7):** each share's newest is decoded off the path's thread to BGRA for the stage; one whose share
//!   ends goes with it.
//! - **Taken once:** the voices, the events and the shares each by seq, whichever path brings it: one at or below the
//!   last taken is dropped before any crypto.
//! - **What ends a path** (not the pane): a frame that doesn't open under the key with the direction and seq its nonce
//!   gives, one of this app's own directions, an inner seq that isn't its nonce's, a frame over 128 KiB (256 KiB a
//!   share's), text after the attach, or nothing heard for 15 s (a ping goes every 5 s). It's looked for again after
//!   1, 2 and 4 s, then every 5 s; with none for 10 s it says "No direct path", with each place's reason.
//! - **Up:** each mic packet sealed once with the next seq and sent on the path; muted, with no path, or once the call
//!   has ended, nothing goes and no seq is spent. Mute and hand go as controls, each with the next control seq; with no
//!   path they wait for one, and each path that attaches hears where they are now (if they were ever said).
//! - **Ended:** the sound card stops at once; a path that goes after it isn't looked for again.
//!
//! The key never leaves this file but sealed, and nothing here logs what a frame holds.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use chacha20poly1305::aead::{Aead, KeyInit};
use chacha20poly1305::{ChaCha20Poly1305, Key, Nonce};
use next_board::VideoPicture;
use next_board::call_room::{CallFeed, CallPane, CallRoom, Direct, FeedNow, PathState, Sound};
use serde_json::{Map, Value, json};
use zeroize::Zeroizing;

use crate::call_path::{self, CallPath, Dial, Got, PlaceTimes, Via, WsDial};
use crate::call_sound::{self, Ends, MakeSound, SoundCard};
use crate::locks::Mutex;

/// the agents' voices, node to app
pub(crate) const VOICES: u32 = 2;
/// the mic, app to node
pub(crate) const MIC: u32 = 3;
/// the call's events (JSON), node to app
pub(crate) const EVENTS: u32 = 4;
/// this app's controls (JSON), app to node
pub(crate) const CONTROLS: u32 = 5;
/// shares (call-video.md): this app's own up, someone else's down for the stage
pub(crate) const SHARE_UP: u32 = 6;
pub(crate) const SHARE_DOWN: u32 = 7;
/// a frame bigger than this ends its path: 128 KiB, 256 KiB on the share directions
pub(crate) const MOST: usize = 128 << 10;
pub(crate) const MOST_SHARE: usize = 256 << 10;
/// libopus's largest packet, down or up
pub(crate) const MOST_OPUS: usize = 4000;
/// captured_ms, seq
const SOUND_HEADER: usize = 8 + 8;
/// captured_ms, seq, share_no, width, height
const SHARE_HEADER: usize = 8 + 8 + 2 + 2 + 2;
/// the most a share frame's JPEG can be: 256 KiB less the nonce, the header and the tag (262,094 bytes)
pub(crate) const MOST_JPEG: usize = MOST_SHARE - 12 - SHARE_HEADER - 16;
/// a share of yours goes again this often, until the call says it's on
const SHARE_RESEND: Duration = Duration::from_secs(1);
/// the mic waiting for its path, at most: 500 ms of it (call.md: "each way keeps up to 500 ms of sound per path"); past
/// it the oldest goes
const MIC_HELD: usize = 25;
/// how long a read waits before the path sends what's waiting, pings or looks at whether it's stopped: a mic packet
/// waits at most this long
const TICK: Duration = Duration::from_millis(10);
/// Swift's words for a call whose sound this app can't play or record
const NOT_PLAYABLE: &str = "This call's sound isn't one this app can play.";

// ---- the wire: pure, so it's tested against call.md's known answers without a socket

/// The nonce: the direction, then the seq, both big-endian.
pub(crate) fn nonce(direction: u32, seq: u64) -> [u8; 12] {
    let mut n = [0u8; 12];
    n[..4].copy_from_slice(&direction.to_be_bytes());
    n[4..].copy_from_slice(&seq.to_be_bytes());
    n
}

/// A frame's direction and seq, read from its nonce before any crypto; None for one too short or too big to be a frame
/// (over 128 KiB, or 256 KiB on the share directions).
pub(crate) fn place(wire: &[u8]) -> Option<(u32, u64)> {
    if wire.len() < 12 + 16 || wire.len() > MOST_SHARE {
        return None;
    }
    let direction = u32::from_be_bytes(wire[0..4].try_into().ok()?);
    if wire.len() > MOST && direction != SHARE_UP && direction != SHARE_DOWN {
        return None;
    }
    Some((direction, u64::from_be_bytes(wire[4..12].try_into().ok()?)))
}

/// `plain` sealed as it goes on the wire, under `direction`'s nonce for `seq`.
pub(crate) fn seal(key: &[u8; 32], direction: u32, seq: u64, plain: &[u8]) -> Vec<u8> {
    let n = nonce(direction, seq);
    let sealed = ChaCha20Poly1305::new(Key::from_slice(key)).encrypt(Nonce::from_slice(&n), plain).expect("a frame's size seals");
    [n.as_slice(), &sealed].concat()
}

/// What a frame of `direction` seals, and its seq, once its tag checks under its own nonce.
pub(crate) fn open(wire: &[u8], direction: u32, key: &[u8; 32]) -> Option<(u64, Vec<u8>)> {
    let (d, seq) = place(wire)?;
    if d != direction {
        return None;
    }
    let plain = ChaCha20Poly1305::new(Key::from_slice(key)).decrypt(Nonce::from_slice(&wire[..12]), &wire[12..]).ok()?;
    Some((seq, plain))
}

/// A sound frame's inside: when its first sample was captured (Unix ms), its seq, and one Opus packet.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Voice {
    pub captured_ms: u64,
    pub seq: u64,
    pub opus: Vec<u8>,
}

/// A sound frame as it goes: the mic's up (3), or the node's down (2) for tests.
pub(crate) fn seal_voice(key: &[u8; 32], direction: u32, v: &Voice) -> Vec<u8> {
    let plain = [v.captured_ms.to_be_bytes().as_slice(), &v.seq.to_be_bytes(), &v.opus].concat();
    seal(key, direction, v.seq, &plain)
}

/// A sound frame of `direction` (2 down, 3 up): None unless it opens, its inner seq is its nonce's and its packet is
/// one (1 to 4000 bytes).
pub(crate) fn open_voice(wire: &[u8], direction: u32, key: &[u8; 32]) -> Option<Voice> {
    let (seq, plain) = open(wire, direction, key)?;
    if plain.len() <= SOUND_HEADER || plain.len() > SOUND_HEADER + MOST_OPUS {
        return None;
    }
    let n = |at: usize| u64::from_be_bytes(plain[at..at + 8].try_into().unwrap());
    (n(8) == seq).then(|| Voice { captured_ms: n(0), seq, opus: plain[SOUND_HEADER..].to_vec() })
}

/// An event (4) or a control (5): a JSON object, and its seq.
pub(crate) fn open_json(wire: &[u8], direction: u32, key: &[u8; 32]) -> Option<(u64, Map<String, Value>)> {
    let (seq, plain) = open(wire, direction, key)?;
    match serde_json::from_slice::<Value>(&plain).ok()? {
        Value::Object(m) => Some((seq, m)),
        _ => None,
    }
}

/// A JSON object sealed for `direction`.
pub(crate) fn seal_json(key: &[u8; 32], direction: u32, seq: u64, v: &Value) -> Vec<u8> {
    seal(key, direction, seq, v.to_string().as_bytes())
}

/// A share frame's inside (call-video.md, "A share frame"): when it was captured (Unix ms), its seq, which share
/// (CallShare.no), its size, and one whole JPEG.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ShareFrame {
    pub captured_ms: u64,
    pub seq: u64,
    pub no: u16,
    pub width: u16,
    pub height: u16,
    pub jpeg: Vec<u8>,
}

/// A share frame as it goes: yours up (6), or the node's down (7) for tests.
pub(crate) fn seal_share(key: &[u8; 32], direction: u32, f: &ShareFrame) -> Vec<u8> {
    let plain = [
        f.captured_ms.to_be_bytes().as_slice(),
        &f.seq.to_be_bytes(),
        &f.no.to_be_bytes(),
        &f.width.to_be_bytes(),
        &f.height.to_be_bytes(),
        &f.jpeg,
    ]
    .concat();
    seal(key, direction, f.seq, &plain)
}

/// A share frame of `direction` (7 down, 6 up): None unless it opens, its inner seq is its nonce's, its share's number
/// isn't 0, it has a size, and it holds a JPEG's first bytes.
pub(crate) fn open_share(wire: &[u8], direction: u32, key: &[u8; 32]) -> Option<ShareFrame> {
    let (seq, plain) = open(wire, direction, key)?;
    if plain.len() <= SHARE_HEADER + 2 {
        return None;
    }
    let n8 = |at: usize| u64::from_be_bytes(plain[at..at + 8].try_into().unwrap());
    let n2 = |at: usize| u16::from_be_bytes([plain[at], plain[at + 1]]);
    let f = ShareFrame { captured_ms: n8(0), seq: n8(8), no: n2(16), width: n2(18), height: n2(20), jpeg: plain[SHARE_HEADER..].to_vec() };
    (f.seq == seq && f.no != 0 && f.width > 0 && f.height > 0 && f.jpeg.starts_with(&[0xff, 0xd8])).then_some(f)
}

/// A JPEG to BGRA, for the stage. None: not one the image crate reads.
fn decoded(seq: u64, jpeg: &[u8]) -> Option<VideoPicture> {
    let mut rgba = image::load_from_memory_with_format(jpeg, image::ImageFormat::Jpeg).ok()?.into_rgba8();
    for px in rgba.pixels_mut() {
        px.0.swap(0, 2);
    }
    let (width, height) = rgba.dimensions();
    Some(VideoPicture { seq, width, height, bgra: rgba.into_raw() })
}

/// One picture of a share of yours, as its source handed it over.
struct Shot {
    jpeg: Vec<u8>,
    width: u16,
    height: u16,
    captured_ms: u64,
}

/// The highest seq taken one way: a frame at or below it is dropped.
#[derive(Default)]
struct Gate(Option<u64>);

impl Gate {
    fn fresh(&self, seq: u64) -> bool {
        self.0.is_none_or(|last| seq > last)
    }

    /// true once, for a seq above the last; it's the last then
    fn take(&mut self, seq: u64) -> bool {
        let fresh = self.fresh(seq);
        if fresh {
            self.0 = Some(seq);
        }
        fresh
    }
}

// ---- the call

/// How long things take: Swift's in the app, shorter in tests.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Times {
    /// none attached for this long since it opened or the last one went: "No direct path"
    pub no_path_after: Duration,
    pub ping_every: Duration,
    /// a path that hears nothing for this long goes
    pub silence: Duration,
    /// the first try again's wait (1 s); then 2, 4, and 5 each
    pub retry: Duration,
    pub places: PlaceTimes,
}

impl Default for Times {
    fn default() -> Times {
        Times {
            no_path_after: Duration::from_secs(10),
            ping_every: Duration::from_secs(5),
            silence: Duration::from_secs(15),
            retry: Duration::from_secs(1),
            places: PlaceTimes::default(),
        }
    }
}

/// What a call is made with: the app's own, or a test's stand-ins (never the microphone there).
pub(crate) struct Kit {
    pub dial: Arc<dyn Dial>,
    pub sound: MakeSound,
    /// whether an address is this Mac's own: the node's on this Mac, and its listener on 127.0.0.1 is tried first
    pub this_macs: fn(&str) -> bool,
    pub times: Times,
}

impl Kit {
    pub(crate) fn app() -> Kit {
        Kit { dial: Arc::new(WsDial), sound: call_sound::maker(), this_macs: call_path::this_macs, times: Times::default() }
    }
}

/// What waits to go on the attached path: the mic (at most `MIC_HELD`, the oldest going) and the controls.
#[derive(Default)]
struct Link {
    waiting: Mutex<VecDeque<(bool, Vec<u8>)>>,
}

impl Link {
    fn push(&self, mic: bool, wire: Vec<u8>) {
        let mut q = self.waiting.lock().unwrap();
        q.push_back((mic, wire));
        if mic
            && q.iter().filter(|(m, _)| *m).count() > MIC_HELD
            && let Some(at) = q.iter().position(|(m, _)| *m)
        {
            q.remove(at);
        }
    }

    fn take(&self) -> Vec<Vec<u8>> {
        self.waiting.lock().unwrap().drain(..).map(|(_, w)| w).collect()
    }
}

#[derive(Default)]
struct State {
    room: CallRoom,
    muted: bool,
    hand: bool,
    sound_problem: Option<String>,
    closed: Option<String>,
    /// when the first path attached (Unix seconds): the call's clock
    since: Option<i64>,
    /// where to try, as the node last said it (usable: call_path::usable)
    direct: Option<Direct>,
    /// a `direct` came with no path attached: try there at once
    retry_now: bool,
    /// the path attached now
    link: Option<Arc<Link>>,
    relayed: bool,
    /// since when there's been no path: since it opened, or the last one went; None while attached, or once ended
    looking: Option<Instant>,
    /// why the last try found none, each place and its reason; None once one attaches
    problem: Option<String>,
    /// mute and hand were said by this person: each path that attaches hears where they are now
    mute_said: bool,
    hand_said: bool,
    /// this app's two ways up: each frame takes the next
    mic_seq: u64,
    control_seq: u64,
    sound: Option<Arc<dyn SoundCard>>,
    stopped: bool,
    /// the node's three ways down, each taken once by seq
    voices: Gate,
    events: Gate,
    shares: Gate,
    /// your shares' way up (6): its next seq; each share's picture waiting to go (newest wins), by its number; each
    /// one's newest and when it last went (for the resend until it's on); the share that went last, for taking turns
    share_seq: u64,
    share_waiting: BTreeMap<u16, Arc<Shot>>,
    share_newest: HashMap<u16, (Arc<Shot>, Option<Instant>)>,
    share_last: u16,
    /// someone else's shares: the newest picture of each, by its number, decoded
    pictures: HashMap<u16, Arc<VideoPicture>>,
    /// moves with each change the view would show
    version: u64,
}

/// One call pane, live: its paths on a thread of its own, its sound card, and what the call has said.
pub(crate) struct LiveCall {
    pane: String,
    machine: String,
    /// this person's handle as the call names them: a `floor` without it lowers their hand
    me: String,
    key: Zeroizing<[u8; 32]>,
    /// one of the node's addresses is this Mac's
    this_mac: bool,
    kit: Kit,
    state: Mutex<State>,
    stopped: AtomicBool,
    /// someone else's share frames, to be decoded off the path's thread (the newest of each)
    stage: Mutex<Option<Sender<ShareFrame>>>,
}

fn unix_now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

impl LiveCall {
    fn path_now(&self, s: &State) -> PathState {
        if s.link.is_some() {
            return PathState::Attached { relayed: s.relayed };
        }
        match s.looking {
            Some(t) if t.elapsed() >= self.kit.times.no_path_after => PathState::NoPath { problem: s.problem.clone() },
            _ => PathState::Connecting,
        }
    }

    /// stopped here, or ended for everyone: no path is looked for any more
    fn over(&self) -> bool {
        self.stopped.load(Ordering::Relaxed) || self.state.lock().unwrap().room.ended().is_some()
    }

    /// A control, sealed with the next control seq, on the path; with none attached it waits for the next (`attached`
    /// says where things are then).
    fn control(&self, s: &mut State, v: Value) {
        if s.stopped {
            return;
        }
        let Some(link) = s.link.clone() else { return };
        let seq = s.control_seq;
        s.control_seq += 1;
        link.push(false, seal_json(&self.key, CONTROLS, seq, &v));
    }

    /// One Opus packet from the mic: sealed once with the next seq, sent on the path. Muted, with no path, or once the
    /// call ended, it goes nowhere and spends no seq.
    pub(crate) fn mic(&self, opus: &[u8], captured_ms: u64) {
        let mut s = self.state.lock().unwrap();
        if s.stopped || s.muted || s.room.ended().is_some() || opus.is_empty() || opus.len() > MOST_OPUS {
            return;
        }
        let Some(link) = s.link.clone() else { return };
        let seq = s.mic_seq;
        s.mic_seq += 1;
        link.push(true, seal_voice(&self.key, MIC, &Voice { captured_ms, seq, opus: opus.to_vec() }));
    }

    /// the mic's next seq: how many packets have gone up
    #[cfg(test)]
    fn mic_sent(&self) -> u64 {
        self.state.lock().unwrap().mic_seq
    }

    /// What the sound card says of itself now: why it couldn't start, or what's missing; None once it's well.
    fn sound_said(&self, why: Option<String>) {
        let mut s = self.state.lock().unwrap();
        if !s.stopped && s.sound_problem != why {
            s.sound_problem = why;
            s.version += 1;
        }
    }

    /// The pane closed or was let go: its path, mic and voices stop. `why`: the pane's close reason.
    fn stop(&self, why: Option<&str>) {
        self.stopped.store(true, Ordering::Relaxed);
        let card = {
            let mut s = self.state.lock().unwrap();
            s.stopped = true;
            match why {
                Some(w) => s.closed = Some(w.into()),
                None if s.closed.is_none() => s.closed = Some("closed".into()),
                None => {}
            }
            s.room.hush();
            s.version += 1;
            s.sound.take()
        };
        if let Some(c) = card {
            c.stop();
        }
    }

    /// A path attached: it's the call's now, and it hears where mute and hand are. None when it's not wanted.
    fn attached(&self, relayed: bool) -> Option<Arc<Link>> {
        let mut s = self.state.lock().unwrap();
        if s.stopped || s.link.is_some() {
            return None;
        }
        let link = Arc::new(Link::default());
        s.link = Some(link.clone());
        s.relayed = relayed;
        s.looking = None;
        s.problem = None;
        if s.since.is_none() {
            s.since = Some(unix_now());
        }
        // what was said while there was no path, or on one that died on the way (cairn, 17032 [20412])
        if s.mute_said {
            let on = s.muted;
            self.control(&mut s, json!({"kind": "mute", "on": on}));
        }
        if s.hand_said {
            let up = s.hand;
            self.control(&mut s, json!({"kind": "hand", "up": up}));
        }
        s.version += 1;
        Some(link)
    }

    /// The path ended, went silent or brought what doesn't open: nobody's face stays lit, and the clock for "No direct
    /// path" starts, unless the call has ended (its node lets the path go, and core closes the pane).
    fn lost(&self, link: &Arc<Link>) {
        let mut s = self.state.lock().unwrap();
        if !s.link.as_ref().is_some_and(|l| Arc::ptr_eq(l, link)) {
            return;
        }
        s.link = None;
        s.relayed = false;
        s.room.hush();
        if s.room.ended().is_none() && !s.stopped {
            s.looking = Some(Instant::now());
        }
        s.version += 1;
    }

    /// A try at every place came to nothing: why, on the call's line and in the log (when it's new).
    fn failed(&self, why: &[String]) {
        let said = if why.is_empty() { "nowhere to try".to_string() } else { why.join(" · ") };
        let mut s = self.state.lock().unwrap();
        if s.problem.as_deref() != Some(said.as_str()) {
            eprintln!("pointman-next: call {} has no path to {}: {said}", self.pane, self.machine);
            s.problem = Some(said);
            s.version += 1;
        }
    }

    /// Waits `d` before the next try: true when a `direct` asks for one at once.
    fn wait(&self, d: Duration) -> bool {
        let end = Instant::now() + d;
        while Instant::now() < end {
            if self.over() {
                return false;
            }
            if self.state.lock().unwrap().retry_now {
                return true;
            }
            std::thread::sleep(Duration::from_millis(20).min(end.saturating_duration_since(Instant::now())));
        }
        false
    }

    /// One attached path until it ends: what waits goes up, what comes is taken, a ping every `ping_every`, and nothing
    /// heard for `silence` ends it.
    fn read(&self, path: &mut dyn CallPath, link: &Link) {
        let times = self.kit.times;
        let (mut heard, mut pinged) = (Instant::now(), Instant::now());
        loop {
            if self.stopped.load(Ordering::Relaxed) {
                return;
            }
            for wire in link.take() {
                if path.send(&wire).is_err() {
                    return;
                }
            }
            // then one share frame, so the mic is never stuck behind pictures
            if let Some(wire) = self.next_share()
                && path.send(&wire).is_err()
            {
                return;
            }
            if heard.elapsed() >= times.silence {
                return;
            }
            if pinged.elapsed() >= times.ping_every {
                pinged = Instant::now();
                if path.ping().is_err() {
                    return;
                }
            }
            match path.receive(TICK) {
                Ok(Got::Nothing) => {}
                Ok(Got::Heard) => heard = Instant::now(),
                Ok(Got::Frame(wire)) => {
                    heard = Instant::now();
                    // empty: iroh's answer to a ping
                    if !wire.is_empty() && self.take(&wire).is_err() {
                        return;
                    }
                }
                // text after the attach is nothing a call's node sends
                Ok(Got::Text(_)) | Err(_) => return,
            }
        }
    }

    /// A frame from the node: its voices to the sound card in turn, its events to the room, each once. Err ends the
    /// path: a frame that doesn't open, or a direction that isn't the node's.
    fn take(&self, wire: &[u8]) -> Result<(), ()> {
        let (direction, seq) = place(wire).ok_or(())?;
        match direction {
            VOICES => {
                if !self.state.lock().unwrap().voices.fresh(seq) {
                    return Ok(());
                }
                let v = open_voice(wire, VOICES, &self.key).ok_or(())?;
                let card = {
                    let mut s = self.state.lock().unwrap();
                    if !s.voices.take(v.seq) {
                        return Ok(());
                    }
                    s.sound.clone()
                };
                if let Some(c) = card {
                    c.voice(v.seq, v.opus);
                }
            }
            EVENTS => {
                if !self.state.lock().unwrap().events.fresh(seq) {
                    return Ok(());
                }
                let (seq, event) = open_json(wire, EVENTS, &self.key).ok_or(())?;
                self.heard(seq, &Value::Object(event));
            }
            SHARE_DOWN => {
                if !self.state.lock().unwrap().shares.fresh(seq) {
                    return Ok(());
                }
                let frame = open_share(wire, SHARE_DOWN, &self.key).ok_or(())?;
                if self.state.lock().unwrap().shares.take(frame.seq)
                    && let Some(stage) = self.stage.lock().unwrap().as_ref()
                {
                    let _ = stage.send(frame);
                }
            }
            _ => return Err(()),
        }
        Ok(())
    }

    /// An event, in the order it came: the room takes it; a `flush` reaches the sound card at once, before anything
    /// after it; a `floor` says whose hands are up, this person's too; `ended` stops the sound card now.
    fn heard(&self, seq: u64, event: &Value) {
        let (flush, card, ended) = {
            let mut s = self.state.lock().unwrap();
            if s.stopped || !s.events.take(seq) {
                return;
            }
            let before = s.room.shares().to_vec();
            let flush = s.room.take(event);
            // a share that ended (its `share {on: false}`, its person leaving, the call ending) takes its picture with it;
            // a replay's `members` clears them only for its `share {on: true}`s to follow
            if event["kind"] != "members" {
                for gone in before {
                    if !s.room.shares().iter().any(|r| r.id == gone.id || r.no == gone.no) {
                        s.pictures.remove(&gone.no);
                    }
                }
            }
            if event["kind"] == "floor"
                && !self.me.is_empty()
                && let Some(hands) = event["hands"].as_array()
            {
                s.hand = hands.iter().any(|h| h.as_str() == Some(self.me.as_str()));
            }
            let ended = if s.room.ended().is_some() { s.sound.take() } else { None };
            s.version += 1;
            (flush, s.sound.clone(), ended)
        };
        if let (Some(f), Some(c)) = (flush, card) {
            c.flush(f.through);
        }
        if let Some(c) = ended {
            c.stop();
        }
    }
}

impl LiveCall {
    /// The next share frame to go on the path, sealed with the next share seq: the waiting picture of the share after
    /// the one that went last (so two shares take turns). A share of yours the call hasn't said is on goes again 1 s
    /// after it last went, its newest picture (call-video.md, "A still screen").
    fn next_share(&self) -> Option<Vec<u8>> {
        let mut s = self.state.lock().unwrap();
        if s.stopped || s.link.is_none() || s.room.ended().is_some() {
            return None;
        }
        let on: Vec<u16> = s.room.shares().iter().map(|r| r.no).collect();
        let again: Vec<(u16, Arc<Shot>)> = s
            .share_newest
            .iter()
            .filter(|(no, (_, went))| !on.contains(*no) && went.is_some_and(|t| t.elapsed() >= SHARE_RESEND))
            .map(|(no, (shot, _))| (*no, shot.clone()))
            .collect();
        for (no, shot) in again {
            s.share_waiting.entry(no).or_insert(shot);
        }
        let last = s.share_last;
        let no = s.share_waiting.range(last.saturating_add(1)..).next().map(|(n, _)| *n).or_else(|| s.share_waiting.keys().next().copied())?;
        let shot = s.share_waiting.remove(&no)?;
        let seq = s.share_seq;
        s.share_seq += 1;
        s.share_last = no;
        if let Some((_, went)) = s.share_newest.get_mut(&no) {
            *went = Some(Instant::now());
        }
        drop(s);
        let f = ShareFrame { captured_ms: shot.captured_ms, seq, no, width: shot.width, height: shot.height, jpeg: shot.jpeg.clone() };
        Some(seal_share(&self.key, SHARE_UP, &f))
    }

    /// A share's newest picture, decoded: the stage's now, unless a newer one came first or the share's gone.
    fn pictured(&self, no: u16, picture: VideoPicture) {
        let mut s = self.state.lock().unwrap();
        if s.stopped || s.pictures.get(&no).is_some_and(|p| p.seq >= picture.seq) {
            return;
        }
        s.pictures.insert(no, Arc::new(picture));
        s.version += 1;
    }
}

/// Someone else's share frames, decoded one share's newest at a time, until the call goes.
fn stage(call: Weak<LiveCall>, rx: std::sync::mpsc::Receiver<ShareFrame>) {
    while let Ok(first) = rx.recv() {
        // what came meanwhile: the newest of each share only
        let mut newest: BTreeMap<u16, ShareFrame> = BTreeMap::new();
        newest.insert(first.no, first);
        while let Ok(more) = rx.try_recv() {
            newest.insert(more.no, more);
        }
        for (no, f) in newest {
            let Some(picture) = decoded(f.seq, &f.jpeg) else { continue };
            let Some(c) = call.upgrade() else { return };
            c.pictured(no, picture);
        }
    }
}

/// The pane's paths until it closes or the call ends: find one, read it until it's lost, look again.
fn paths(call: Arc<LiveCall>) {
    let mut tries = 0u32;
    while !call.over() {
        let direct = {
            let mut s = call.state.lock().unwrap();
            s.retry_now = false;
            s.direct.clone()
        };
        if let Some(d) = direct {
            let (won, why) = call_path::race(&d, call.this_mac, &call.kit.dial, &call.pane, &call.key, &call.kit.times.places);
            match won {
                Some((mut path, via)) => {
                    if let Some(link) = call.attached(path.relayed() || via == Via::Relayed) {
                        tries = 0;
                        call.read(&mut *path, &link);
                        call.lost(&link);
                    }
                    path.close();
                }
                None => call.failed(&why),
            }
        }
        tries += 1;
        if call.wait(call_path::backoff(tries, call.kit.times.retry)) {
            tries = 0;
        }
    }
}

/// What the call view holds: the call, which stops when the last of these goes.
pub(crate) struct Handle(Arc<LiveCall>);

impl std::ops::Deref for Handle {
    type Target = LiveCall;
    fn deref(&self) -> &LiveCall {
        &self.0
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        self.0.stop(None);
    }
}

impl CallFeed for Handle {
    fn now(&self) -> FeedNow {
        let s = self.state.lock().unwrap();
        FeedNow {
            path: self.path_now(&s),
            since: s.since,
            room: s.room.clone(),
            muted: s.muted,
            hand: s.hand,
            sound_problem: s.sound_problem.clone(),
            closed: s.closed.clone(),
        }
    }

    /// The count of changes, twice, and one more once "No direct path" is due: that comes with time, not a change.
    fn version(&self) -> u64 {
        let s = self.state.lock().unwrap();
        s.version * 2 + matches!(self.path_now(&s), PathState::NoPath { .. }) as u64
    }

    /// Mute: no mic goes up and no seq is spent; the node hears `{"kind": "mute", "on"}`.
    fn set_muted(&self, on: bool) {
        let card = {
            let mut s = self.state.lock().unwrap();
            if s.muted == on {
                return;
            }
            s.muted = on;
            s.mute_said = true;
            s.version += 1;
            self.control(&mut s, json!({"kind": "mute", "on": on}));
            s.sound.clone()
        };
        if let Some(c) = card {
            c.set_muted(on);
        }
    }

    /// Raise or lower this person's hand: the node hears `{"kind": "hand", "up"}`.
    fn set_hand(&self, up: bool) {
        let mut s = self.state.lock().unwrap();
        if s.hand == up {
            return;
        }
        s.hand = up;
        s.hand_said = true;
        s.version += 1;
        self.control(&mut s, json!({"kind": "hand", "up": up}));
    }

    fn close(&self) {
        self.stop(None);
    }

    /// `paneCtl direct`: where the node can be reached now. With no path attached it's tried at once.
    fn direct(&self, direct: Direct) {
        let Some(d) = call_path::usable(&direct) else { return };
        let mut s = self.state.lock().unwrap();
        if s.stopped {
            return;
        }
        s.direct = Some(d);
        if s.link.is_none() {
            s.retry_now = true;
        }
    }

    fn closed(&self, reason: &str) {
        self.stop(Some(reason));
    }

    fn picture(&self, no: u16) -> Option<Arc<VideoPicture>> {
        self.state.lock().unwrap().pictures.get(&no).cloned()
    }

    /// A picture of one of your shares, to go up (6): it waits for its turn on the path, and a newer one replaces it.
    /// One that can't be a share frame (share 0, no size, over 256 KiB) goes nowhere.
    fn send_share(&self, no: u16, jpeg: Vec<u8>, width: u16, height: u16, captured_ms: u64) {
        if no == 0 || width == 0 || height == 0 || jpeg.len() > MOST_JPEG || !jpeg.starts_with(&[0xff, 0xd8]) {
            return;
        }
        let mut s = self.state.lock().unwrap();
        if s.stopped || s.room.ended().is_some() {
            return;
        }
        let shot = Arc::new(Shot { jpeg, width, height, captured_ms });
        s.share_waiting.insert(no, shot.clone());
        let went = s.share_newest.get(&no).and_then(|(_, w)| *w);
        s.share_newest.insert(no, (shot, went));
    }

    /// One of your shares ended here: nothing more of it goes up.
    fn end_share(&self, no: u16) {
        let mut s = self.state.lock().unwrap();
        s.share_waiting.remove(&no);
        s.share_newest.remove(&no);
    }
}

/// A call pane's feed, from what its node answered: its sound starts (when it's one this app plays), then its paths.
pub(crate) fn feed(pane: CallPane) -> Arc<dyn CallFeed> {
    feed_with(&pane, Kit::app())
}

pub(crate) fn feed_with(pane: &CallPane, kit: Kit) -> Arc<Handle> {
    let usable = call_path::usable(&pane.direct);
    let this_mac = usable.as_ref().is_some_and(|d| d.addrs.iter().any(|a| (kit.this_macs)(a)));
    let playable = pane.down.playable() && pane.up.playable();
    let state = State {
        problem: usable.is_none().then(|| call_path::nowhere(&pane.direct).to_string()),
        direct: usable,
        looking: Some(Instant::now()),
        sound_problem: (!playable).then(|| NOT_PLAYABLE.to_string()),
        ..State::default()
    };
    let call = Arc::new(LiveCall {
        pane: pane.pane.clone(),
        machine: pane.machine.clone(),
        me: pane.me.clone(),
        key: Zeroizing::new(pane.key),
        this_mac,
        kit,
        state: Mutex::new(state),
        stopped: AtomicBool::new(false),
        stage: Mutex::new(None),
    });
    let (tx, rx) = channel::<ShareFrame>();
    let weak = Arc::downgrade(&call);
    if std::thread::Builder::new().name("live-call-stage".into()).spawn(move || stage(weak, rx)).is_ok() {
        *call.stage.lock().unwrap() = Some(tx);
    }
    if playable {
        start_sound(&call, &pane.down, &pane.up);
    }
    let c = call.clone();
    if let Err(e) = std::thread::Builder::new().name("live-call".into()).spawn(move || paths(c)) {
        call.failed(&[format!("couldn't start: {e}")]);
    }
    Arc::new(Handle(call))
}

/// The sound card, handed where the mic's packets go and where what it says goes (each holding the call weakly).
fn start_sound(call: &Arc<LiveCall>, down: &Sound, up: &Sound) {
    let (mic, said) = (Arc::downgrade(call), Arc::downgrade(call));
    let ends = Ends {
        mic: Arc::new(move |opus: Vec<u8>, at: u64| {
            if let Some(c) = mic.upgrade() {
                c.mic(&opus, at);
            }
        }),
        said: Arc::new(move |why: Option<String>| {
            if let Some(c) = said.upgrade() {
                c.sound_said(why);
            }
        }),
    };
    let card = (call.kit.sound)(down, up, ends);
    let mut s = call.state.lock().unwrap();
    if s.stopped {
        drop(s);
        card.stop();
    } else {
        s.sound = Some(card);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicUsize;

    use super::*;
    use crate::call_path::tests::{Does, FakeDial, KEY, hex, listener};

    const CAPTURED: u64 = 1_760_576_400_123;
    const PACKET: [u8; 3] = [0xfc, 0xff, 0xfe];

    fn unhex(s: &str) -> Vec<u8> {
        (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect()
    }

    /// docs/dev/call.md, "Known answers": key bytes 0…31, the packet fc ff fe, captured_ms 1760576400123
    #[test]
    fn frames_on_the_wire_are_call_mds_known_answers() {
        let sound = seal_voice(&KEY, VOICES, &Voice { captured_ms: CAPTURED, seq: 7, opus: PACKET.to_vec() });
        assert_eq!(hex(&sound), "000000020000000000000007f82b23073b441d4d3289693023f6173218741c40ba5e893e219f810112a3c501791ee1");
        let mic = seal_voice(&KEY, MIC, &Voice { captured_ms: CAPTURED, seq: 0, opus: PACKET.to_vec() });
        assert_eq!(hex(&mic), "000000030000000000000000c9a8e9d404e9a85411a9ddcc767ce223ef7a6b61338d22882fc01ca0de207f52451368");
        let flush = seal(&KEY, EVENTS, 0, br#"{"kind":"flush"}"#);
        assert_eq!(hex(&flush), "0000000400000000000000005a59001362dd694d2eddfbfe1248437f09beb63d1f36381507f41d86b282193c");
        assert_eq!(open_voice(&sound, VOICES, &KEY), Some(Voice { captured_ms: CAPTURED, seq: 7, opus: PACKET.to_vec() }));
        assert_eq!(open_voice(&mic, MIC, &KEY).map(|v| v.seq), Some(0));
        let (seq, event) = open_json(&flush, EVENTS, &KEY).unwrap();
        assert_eq!((seq, event["kind"].as_str()), (0, Some("flush")));
        assert_eq!(seal_json(&KEY, EVENTS, 0, &json!({"kind": "flush"})), flush, "a JSON object seals as its text");
    }

    /// What doesn't open: another direction, a tag that doesn't check, a seq changed in the clear, another key, an inner
    /// seq that isn't its nonce's, more than one Opus packet can be, a frame over 128 KiB (256 KiB a share's)
    #[test]
    fn frames_that_dont_open() {
        let sound = seal_voice(&KEY, VOICES, &Voice { captured_ms: 1, seq: 3, opus: PACKET.to_vec() });
        assert_eq!(open_voice(&sound, MIC, &KEY), None, "not the direction asked for");
        let mut tampered = sound.clone();
        *tampered.last_mut().unwrap() ^= 1;
        assert_eq!(open_voice(&tampered, VOICES, &KEY), None);
        let mut moved = sound.clone();
        moved[11] = 4;
        assert_eq!(place(&moved), Some((VOICES, 4)));
        assert_eq!(open_voice(&moved, VOICES, &KEY), None, "a seq changed in the clear");
        let mut other = KEY;
        other[0] ^= 1;
        assert_eq!(open_voice(&sound, VOICES, &other), None, "another key");
        let (_, inner) = open(&sound, VOICES, &KEY).unwrap();
        assert_eq!(open_voice(&seal(&KEY, VOICES, 4, &inner), VOICES, &KEY), None, "inner seq 3 under nonce 4");
        let big = seal_voice(&KEY, VOICES, &Voice { captured_ms: 1, seq: 0, opus: vec![0; MOST_OPUS + 1] });
        assert_eq!(open_voice(&big, VOICES, &KEY), None, "more than one Opus packet can be");
        assert_eq!(place(&vec![0; MOST + 1]), None, "over 128 KiB");
        let mut share = vec![0; MOST + 1];
        share[3] = SHARE_DOWN as u8;
        assert_eq!(place(&share), Some((SHARE_DOWN, 0)), "a share's may be up to 256 KiB");
        share.resize(MOST_SHARE + 1, 0);
        assert_eq!(place(&share), None);
        assert_eq!(place(&[0; 27]), None, "shorter than a nonce and a tag");
        assert_eq!(open_json(&seal(&KEY, EVENTS, 0, b"[1]"), EVENTS, &KEY), None, "an event is an object");
    }

    /// call-video.md, "Known answers": key bytes 0…31, captured_ms 1760576400123, 2 × 1, the JPEG ffd8ffd9
    #[test]
    fn share_frames_are_call_video_mds_known_answers() {
        let f = |seq: u64, no: u16| ShareFrame { captured_ms: CAPTURED, seq, no, width: 2, height: 1, jpeg: vec![0xff, 0xd8, 0xff, 0xd9] };
        let up = seal_share(&KEY, SHARE_UP, &f(0, 1));
        assert_eq!(hex(&up), "0000000600000000000000003713e4c9e898a1a96be704fb2125d275e42527b66d121ac67fd8d6c58b9ad6f48f6ba9f69c4aeb6a0b64");
        let down = seal_share(&KEY, SHARE_DOWN, &f(3, 2));
        assert_eq!(hex(&down), "0000000700000000000000031e1f670304210a10fe0481d96b209d0cc61e6b6fa74e9333c0c0270f1a720eccb78be04af3def0a056da");
        assert_eq!(open_share(&down, SHARE_DOWN, &KEY), Some(f(3, 2)));
        assert_eq!(open_share(&up, SHARE_DOWN, &KEY), None, "not the direction asked for");
        assert_eq!(open_share(&seal_share(&KEY, SHARE_DOWN, &f(4, 0)), SHARE_DOWN, &KEY), None, "share 0 is no share");
        assert_eq!(open_share(&seal_share(&KEY, SHARE_DOWN, &ShareFrame { jpeg: vec![1, 2, 3], ..f(5, 2) }), SHARE_DOWN, &KEY), None, "not a JPEG");
        assert_eq!(MOST_JPEG, 262_094);
    }

    #[test]
    fn the_mic_waits_at_most_half_a_second_and_controls_always() {
        let link = Link::default();
        link.push(false, vec![100]);
        for i in 0..30u8 {
            link.push(true, vec![i]);
        }
        let q = link.take();
        assert_eq!(q.len(), 1 + MIC_HELD);
        assert_eq!(q[0], [100], "the control stays");
        assert_eq!(q[1], [5], "the oldest mic went");
        assert!(link.take().is_empty());
    }

    // ---- a stand-in node speaking call.md over a real WebSocket on 127.0.0.1, and a stand-in sound card

    /// The sound card in tests: what it was handed, and its ends (never the microphone).
    #[derive(Default)]
    struct Card {
        voices: Mutex<Vec<(u64, Vec<u8>)>>,
        flushes: Mutex<Vec<Option<u64>>>,
        muted: AtomicBool,
        stopped: AtomicBool,
        ends: Mutex<Option<Ends>>,
    }

    impl SoundCard for Card {
        fn voice(&self, seq: u64, opus: Vec<u8>) {
            self.voices.lock().unwrap().push((seq, opus));
        }
        fn flush(&self, through: Option<u64>) {
            self.flushes.lock().unwrap().push(through);
        }
        fn set_muted(&self, on: bool) {
            self.muted.store(on, Ordering::Relaxed);
        }
        fn stop(&self) {
            self.stopped.store(true, Ordering::Relaxed);
        }
    }

    impl Card {
        fn mic(&self, opus: &[u8], at: u64) {
            let mic = self.ends.lock().unwrap().as_ref().map(|e| e.mic.clone()).unwrap();
            mic(opus.to_vec(), at);
        }
    }

    type Cards = Arc<Mutex<Vec<Arc<Card>>>>;

    fn times() -> Times {
        Times {
            no_path_after: Duration::from_millis(300),
            ping_every: Duration::from_millis(100),
            silence: Duration::from_secs(2),
            retry: Duration::from_millis(50),
            places: PlaceTimes { this_mac: Duration::from_millis(800), home: Duration::from_millis(1500), iroh: Duration::from_millis(1500) },
        }
    }

    fn kit(dial: Arc<dyn Dial>, cards: &Cards, times: Times) -> Kit {
        let made = cards.clone();
        Kit {
            dial,
            sound: Arc::new(move |_down: &Sound, _up: &Sound, ends: Ends| -> Arc<dyn SoundCard> {
                let c = Arc::new(Card::default());
                *c.ends.lock().unwrap() = Some(ends);
                made.lock().unwrap().push(c.clone());
                c
            }),
            this_macs: |_: &str| false,
            times,
        }
    }

    fn pane(direct: Direct) -> CallPane {
        CallPane {
            pane: "pane_40".into(),
            call: "call_7".into(),
            machine: "mac-m4".into(),
            me: "james".into(),
            key: KEY,
            down: Sound { codec: "opus".into(), rate: 48000, channels: 1 },
            up: Sound { codec: "opus".into(), rate: 16000, channels: 1 },
            direct,
        }
    }

    fn at(port: u16) -> Direct {
        Direct { port: Some(port), addrs: vec!["127.0.0.1".into()], iroh: None, relay: None }
    }

    enum Down {
        Frame(Vec<u8>),
        Text(String),
        /// the node lets the path go
        Drop,
    }

    /// A node on 127.0.0.1: each path that attaches gets what's `send`ed, and what comes up is kept with the path's
    /// number (from 1). Silent, it stops reading, so no ping is answered.
    struct Node {
        port: u16,
        down: Arc<Mutex<VecDeque<Down>>>,
        up: Arc<Mutex<Vec<(usize, Vec<u8>)>>>,
        texts: Arc<AtomicUsize>,
        attached: Arc<AtomicUsize>,
        silent: Arc<AtomicBool>,
    }

    impl Node {
        fn new() -> Node {
            let (down, up, texts, attached, silent) = (Arc::<Mutex<VecDeque<Down>>>::default(), Arc::<Mutex<Vec<(usize, Vec<u8>)>>>::default(), Arc::<AtomicUsize>::default(), Arc::<AtomicUsize>::default(), Arc::<AtomicBool>::default());
            let (d, u, t, a, q) = (down.clone(), up.clone(), texts.clone(), attached.clone(), silent.clone());
            let port = listener(KEY, "pane_40", move |mut ws| {
                use tungstenite::{Error, Message};
                let no = a.fetch_add(1, Ordering::SeqCst) + 1;
                if ws.get_ref().set_read_timeout(Some(Duration::from_millis(10))).is_err() {
                    return;
                }
                loop {
                    if q.load(Ordering::SeqCst) {
                        std::thread::sleep(Duration::from_millis(10));
                        continue;
                    }
                    let next = d.lock().unwrap().pop_front();
                    match next {
                        Some(Down::Frame(f)) => {
                            if ws.send(Message::binary(f)).is_err() {
                                return;
                            }
                        }
                        Some(Down::Text(s)) => {
                            if ws.send(Message::text(s)).is_err() {
                                return;
                            }
                        }
                        Some(Down::Drop) => {
                            let _ = ws.close(None);
                            let _ = ws.flush();
                            return;
                        }
                        None => {}
                    }
                    match ws.read() {
                        Ok(Message::Binary(b)) => u.lock().unwrap().push((no, b.to_vec())),
                        Ok(Message::Text(_)) => {
                            t.fetch_add(1, Ordering::SeqCst);
                        }
                        Ok(Message::Close(_)) => return,
                        Ok(_) => {}
                        Err(Error::Io(e)) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {}
                        Err(_) => return,
                    }
                }
            });
            Node { port, down, up, texts, attached, silent }
        }

        fn send(&self, d: Down) {
            self.down.lock().unwrap().push_back(d);
        }

        fn event(&self, seq: u64, v: Value) {
            self.send(Down::Frame(seal_json(&KEY, EVENTS, seq, &v)));
        }

        fn voice(&self, seq: u64) {
            self.send(Down::Frame(seal_voice(&KEY, VOICES, &Voice { captured_ms: 1_000 + seq * 20, seq, opus: vec![seq as u8; 3] })));
        }

        fn attached(&self) -> usize {
            self.attached.load(Ordering::SeqCst)
        }

        /// what path `no` brought up
        fn up(&self, no: usize) -> Vec<Vec<u8>> {
            self.up.lock().unwrap().iter().filter(|(n, _)| *n == no).map(|(_, w)| w.clone()).collect()
        }
    }

    fn until(what: &str, mut ok: impl FnMut() -> bool) {
        let end = Instant::now() + Duration::from_secs(10);
        while !ok() {
            assert!(Instant::now() < end, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn attached(f: &Handle) -> bool {
        matches!(f.now().path, PathState::Attached { relayed: false })
    }

    #[test]
    fn a_call_attaches_and_takes_its_events_and_voices_once_each_in_turn() {
        let node = Node::new();
        let cards = Cards::default();
        let feed = feed_with(&pane(at(node.port)), kit(Arc::new(WsDial), &cards, times()));
        until("attached", || attached(&feed));
        assert!(feed.now().since.is_some(), "the call's clock starts");
        let name = |h: &str| h.to_string();
        assert!(feed.now().line(feed.now().since.unwrap() + 5, "mac-m4", "james", &name).ends_with("direct"));
        node.event(0, json!({"kind": "joined", "handle": "loupe", "role": "agent"}));
        node.event(1, json!({"kind": "speaking", "handle": "loupe", "on": true}));
        node.event(1, json!({"kind": "speaking", "handle": "loupe", "on": false}));
        node.event(2, json!({"kind": "caption", "id": "c1", "handle": "loupe", "text": "Hello.", "final": true}));
        until("the caption", || feed.now().room.captions().len() == 1);
        assert_eq!(feed.now().room.speaking(), ["loupe"], "the copy of seq 1 was dropped");

        // a floor: whose hands are up, this person's too
        feed.set_hand(true);
        node.event(4, json!({"kind": "floor", "hands": ["loupe"]}));
        until("called on: their hand comes down", || !feed.now().hand);
        assert!(feed.now().room.members()[0].hand);

        // the voices: to the sound card in seq order; a copy, or one older than one taken, unopened
        for seq in [0, 1, 1, 3, 2] {
            node.voice(seq);
        }
        let card = cards.lock().unwrap()[0].clone();
        until("three voices", || card.voices.lock().unwrap().len() == 3);
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(card.voices.lock().unwrap().iter().map(|(s, o)| (*s, o[0])).collect::<Vec<_>>(), [(0, 0), (1, 1), (3, 3)]);
        node.event(5, json!({"kind": "flush", "through": 3}));
        until("the flush", || !card.flushes.lock().unwrap().is_empty());
        assert_eq!(*card.flushes.lock().unwrap(), [Some(3)], "a barge-in, to the sound card");

        feed.close();
        assert_eq!(feed.now().closed.as_deref(), Some("closed"));
        assert!(card.stopped.load(Ordering::Relaxed), "the mic and voices stop");
        until("its path goes", || node.texts.load(Ordering::SeqCst) == 0 && !attached(&feed));
    }

    /// The mic: each packet sealed once with the next seq; muted, nothing goes and no seq is spent. The controls go on
    /// direction 5, with their own seq, and one said with no path waits for one.
    #[test]
    fn the_mic_and_the_controls_go_up_each_with_its_own_seq() {
        let node = Node::new();
        let cards = Cards::default();
        let feed = feed_with(&pane(at(node.port)), kit(Arc::new(WsDial), &cards, times()));
        feed.set_hand(true);
        until("attached", || attached(&feed));
        let card = cards.lock().unwrap()[0].clone();
        card.mic(&PACKET, 100);
        card.mic(&PACKET, 120);
        feed.set_muted(true);
        card.mic(&PACKET, 140);
        assert!(card.muted.load(Ordering::Relaxed), "the sound card hears it too");
        feed.set_muted(false);
        card.mic(&PACKET, 160);
        feed.set_hand(false);
        card.mic(&[0; MOST_OPUS + 1], 180);
        card.mic(&[], 200);
        until("seven frames up", || node.up(1).len() == 7);
        std::thread::sleep(Duration::from_millis(100));
        let up = node.up(1);
        assert_eq!(up.len(), 7);
        let hand = open_json(&up[0], CONTROLS, &KEY).unwrap();
        assert_eq!((hand.0, hand.1["kind"].as_str(), hand.1["up"].as_bool()), (0, Some("hand"), Some(true)), "said with no path, sent when one came");
        let mics: Vec<Voice> = up.iter().filter(|w| place(w).map(|p| p.0) == Some(MIC)).map(|w| open_voice(w, MIC, &KEY).unwrap()).collect();
        assert_eq!(mics.iter().map(|v| v.seq).collect::<Vec<_>>(), [0, 1, 2], "muted spent no seq");
        assert_eq!(mics.iter().map(|v| v.captured_ms).collect::<Vec<_>>(), [100, 120, 160]);
        assert_eq!(mics[0].opus, PACKET);
        let controls: Vec<(u64, Map<String, Value>)> = up.iter().filter(|w| place(w).map(|p| p.0) == Some(CONTROLS)).map(|w| open_json(w, CONTROLS, &KEY).unwrap()).collect();
        assert_eq!(controls.iter().map(|c| c.0).collect::<Vec<_>>(), [0, 1, 2, 3]);
        assert_eq!(controls.iter().map(|c| c.1["kind"].as_str().unwrap()).collect::<Vec<_>>(), ["hand", "mute", "mute", "hand"]);
        assert_eq!(controls.iter().map(|c| c.1.get("on").or(c.1.get("up")).and_then(Value::as_bool).unwrap()).collect::<Vec<_>>(), [true, true, false, false]);
        assert_eq!(feed.mic_sent(), 3);
        assert_eq!(node.texts.load(Ordering::SeqCst), 0, "after the attach, no text");
    }

    /// A control sent on a path that dies on the way is lost, so each path that attaches hears where mute and hand are
    /// now, with fresh seqs; one never said isn't sent. A path that goes leaves no face lit, and `ended` stops the sound
    /// card at once: no mic after the call is over, and no path looked for after it.
    #[test]
    fn a_new_path_hears_where_mute_is_and_ended_stops_the_sound() {
        let node = Node::new();
        let cards = Cards::default();
        let feed = feed_with(&pane(at(node.port)), kit(Arc::new(WsDial), &cards, times()));
        until("attached", || attached(&feed));
        feed.set_muted(true);
        node.event(0, json!({"kind": "speaking", "handle": "loupe", "on": true}));
        until("loupe speaking", || feed.now().room.speaking() == ["loupe"]);
        until("the mute up", || node.up(1).len() == 1);
        node.send(Down::Drop);
        until("the path gone", || !attached(&feed));
        assert!(feed.now().room.speaking().is_empty(), "no path, no voice: no face stays lit");
        until("a second path", || node.attached() == 2 && attached(&feed));
        until("the mute again", || !node.up(2).is_empty());
        std::thread::sleep(Duration::from_millis(100));
        let again: Vec<(u64, Map<String, Value>)> = node.up(2).iter().map(|w| open_json(w, CONTROLS, &KEY).unwrap()).collect();
        assert_eq!(again.iter().map(|c| c.0).collect::<Vec<_>>(), [1], "a fresh seq, after the first path's (0)");
        assert_eq!((again[0].1["kind"].as_str(), again[0].1["on"].as_bool()), (Some("mute"), Some(true)), "where it is now; the hand, never said, isn't sent");

        let card = cards.lock().unwrap()[0].clone();
        feed.set_muted(false);
        until("unmuted up", || node.up(2).len() == 2);
        node.event(1, json!({"kind": "ended", "reason": "ended", "by": "james"}));
        until("the sound stops", || card.stopped.load(Ordering::Relaxed));
        assert!(feed.now().room.ended().is_some());
        card.mic(&PACKET, 1);
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(node.up(2).len(), 2, "and nothing more goes up from it");
        node.send(Down::Drop);
        until("the path gone", || !attached(&feed));
        std::thread::sleep(times().retry * 4 + times().no_path_after);
        assert_eq!(node.attached(), 2, "ended: a path that goes isn't looked for again");
        assert_eq!(feed.now().path, PathState::Connecting, "nor said to be missing");
    }

    /// What ends a path, not the pane: a frame that doesn't open, one of this app's own directions, one over 128 KiB,
    /// text. It looks again each time.
    #[test]
    fn what_ends_a_path() {
        let node = Node::new();
        let cards = Cards::default();
        let feed = feed_with(&pane(at(node.port)), kit(Arc::new(WsDial), &cards, times()));
        let mut other = KEY;
        other[0] ^= 1;
        let bad = [
            Down::Frame(seal(&other, EVENTS, 0, b"{}")),
            Down::Frame(seal_voice(&KEY, MIC, &Voice { captured_ms: 1, seq: 0, opus: PACKET.to_vec() })),
            Down::Frame(seal_json(&KEY, CONTROLS, 0, &json!({"kind": "mute", "on": true}))),
            Down::Frame(vec![0; MOST + 1]),
            Down::Frame(seal_share(&KEY, SHARE_DOWN, &ShareFrame { captured_ms: 1, seq: 0, no: 0, width: 2, height: 1, jpeg: vec![0xff, 0xd8, 0xff, 0xd9] })),
            Down::Frame(seal_share(&KEY, SHARE_UP, &ShareFrame { captured_ms: 1, seq: 0, no: 1, width: 2, height: 1, jpeg: vec![0xff, 0xd8, 0xff, 0xd9] })),
            Down::Text("{}".into()),
        ];
        let n = bad.len();
        for (i, b) in bad.into_iter().enumerate() {
            until("attached", || node.attached() == i + 1 && attached(&feed));
            node.send(b);
            until("that path gone", || !attached(&feed) || node.attached() > i + 1);
        }
        until("attached again", || node.attached() == n + 1 && attached(&feed));
        assert!(feed.now().room.ended().is_none(), "the pane stays");
    }

    /// A JPEG of `w` × `h`, all one colour
    fn jpeg(w: u32, h: u32) -> Vec<u8> {
        let img = image::RgbImage::from_pixel(w, h, image::Rgb([200, 10, 10]));
        let mut out = std::io::Cursor::new(vec![]);
        img.write_to(&mut out, image::ImageFormat::Jpeg).unwrap();
        out.into_inner()
    }

    /// Your share's pictures go up newest first, one waiting at a time, and again every 1 s until the call says it's on;
    /// someone else's come down to the stage, and go with their share.
    #[test]
    fn shares_go_up_newest_first_and_again_until_on_and_others_come_down_to_the_stage() {
        let node = Node::new();
        let cards = Cards::default();
        let feed = feed_with(&pane(Direct::default()), kit(Arc::new(WsDial), &cards, times()));
        let (older, newer) = (jpeg(4, 2), jpeg(8, 4));
        feed.send_share(1, older, 4, 2, 10);
        feed.send_share(1, newer.clone(), 8, 4, 20);
        feed.send_share(0, newer.clone(), 8, 4, 30);
        feed.send_share(2, vec![0; MOST_JPEG + 1], 8, 4, 40);
        feed.direct(at(node.port));
        until("attached", || attached(&feed));
        until("the share's picture up", || !node.up(1).is_empty());
        std::thread::sleep(Duration::from_millis(300));
        let shares = |no: usize| -> Vec<ShareFrame> { node.up(no).iter().filter_map(|w| open_share(w, SHARE_UP, &KEY)).collect() };
        let first = shares(1);
        assert_eq!(first.len(), 1, "newest wins: one waiting, the newer took the older's place");
        assert_eq!((first[0].seq, first[0].no, first[0].width, first[0].height, first[0].captured_ms), (0, 1, 8, 4, 20));
        assert_eq!(first[0].jpeg, newer);
        until("again after a second", || shares(1).len() == 2);
        assert_eq!(shares(1)[1].seq, 1, "the same picture, with the next seq");
        node.event(0, json!({"kind": "share", "id": "share_1", "no": 1, "handle": "james", "share": "screen", "title": "Display 1", "on": true}));
        until("the stage has it", || feed.now().room.shares().len() == 1);
        let sent = shares(1).len();
        std::thread::sleep(Duration::from_millis(1500));
        assert_eq!(shares(1).len(), sent, "on: it isn't sent again");

        // someone else's, down to the stage
        node.event(1, json!({"kind": "share", "id": "share_2", "no": 2, "handle": "loupe", "share": "camera", "title": "Camera", "on": true}));
        node.send(Down::Frame(seal_share(&KEY, SHARE_DOWN, &ShareFrame { captured_ms: 1, seq: 0, no: 2, width: 6, height: 2, jpeg: jpeg(6, 2) })));
        until("its picture", || feed.picture(2).is_some());
        let p = feed.picture(2).unwrap();
        assert_eq!((p.width, p.height, p.bgra.len()), (6, 2, 6 * 2 * 4));
        assert!(p.bgra[2] > 150 && p.bgra[0] < 60, "red, in BGRA: {:?}", &p.bgra[..4]);
        node.event(2, json!({"kind": "share", "id": "share_2", "no": 2, "handle": "loupe", "share": "camera", "on": false}));
        until("its picture goes with it", || feed.picture(2).is_none());
        feed.end_share(1);
        assert!(feed.state.lock().unwrap().share_newest.is_empty(), "ended here: nothing more of it goes up");
    }

    #[test]
    fn a_path_that_goes_silent_goes() {
        let node = Node::new();
        let cards = Cards::default();
        let t = Times { silence: Duration::from_millis(600), ..times() };
        let feed = feed_with(&pane(at(node.port)), kit(Arc::new(WsDial), &cards, t));
        until("attached", || attached(&feed));
        std::thread::sleep(Duration::from_millis(900));
        assert!(attached(&feed), "its pings are answered: it stays");
        node.silent.store(true, Ordering::SeqCst);
        let quiet = Instant::now();
        until("the silent path gone", || !attached(&feed));
        assert!(quiet.elapsed() >= Duration::from_millis(400), "after its silence, not before: {:?}", quiet.elapsed());
        node.silent.store(false, Ordering::SeqCst);
        until("a new path", || node.attached() == 2 && attached(&feed));
    }

    /// No path for a while: it says so, with why each place failed (VOICE-22), and keeps trying.
    #[test]
    fn with_no_path_for_a_while_it_says_why_each_place_failed() {
        let cards = Cards::default();
        let dial: Arc<dyn Dial> = Arc::new(FakeDial(vec![("10.9.9.9", Does::Fails("refused"))]));
        let feed = feed_with(&pane(Direct { port: Some(7744), addrs: vec!["10.9.9.9".into()], iroh: None, relay: None }), kit(dial, &cards, times()));
        assert_eq!(feed.now().path, PathState::Connecting);
        let before = feed.version();
        until("no path", || matches!(feed.now().path, PathState::NoPath { problem: Some(_) }));
        assert_ne!(feed.version(), before, "the view draws it again");
        let name = |h: &str| h.to_string();
        assert_eq!(feed.now().line(0, "mac-m4", "james", &name), "No direct path to mac-m4 · 10.9.9.9: couldn't connect: refused");
    }

    /// An `opened` with no `direct` says the node sent nowhere to try (callprobe, 21260 [22076]), until a `direct`
    /// brings somewhere: tried at once.
    #[test]
    fn opened_with_no_address_says_so_until_a_direct_brings_one() {
        let node = Node::new();
        let cards = Cards::default();
        let feed = feed_with(&pane(Direct::default()), kit(Arc::new(WsDial), &cards, Times { retry: Duration::from_secs(5), ..times() }));
        until("no path", || matches!(feed.now().path, PathState::NoPath { .. }));
        assert_eq!(feed.now().path, PathState::NoPath { problem: Some("the node sent no address".into()) });
        let asked = Instant::now();
        feed.direct(at(node.port));
        until("attached", || attached(&feed));
        assert!(asked.elapsed() < Duration::from_secs(3), "at once, not after the 5 s wait: {:?}", asked.elapsed());
    }

    #[test]
    fn a_sound_this_app_cant_play_is_said_and_no_sound_card_is_made() {
        let cards = Cards::default();
        let mut p = pane(Direct::default());
        p.down.rate = 44100;
        let feed = feed_with(&p, kit(Arc::new(WsDial), &cards, times()));
        assert_eq!(feed.now().sound_problem.as_deref(), Some(NOT_PLAYABLE));
        assert!(cards.lock().unwrap().is_empty());
        feed.closed("ended");
        assert_eq!(feed.now().closed.as_deref(), Some("ended"), "core's reason");
    }
}
