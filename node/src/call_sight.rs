//! What agents see of a call's shares (VOICE-33; docs/dev/call-video.md, "Agents see"). The call's node keeps each
//! live share's recent frames (call_shares.rs); this gives each agent's turn the frame showing as the person finished
//! speaking, once per change, and answers its `look`:
//!
//! - **A turn** (`agents.say`, answered at once and worked on after, in order for each agent): for the 2 most recently
//!   changed live shares, the newest frame at or before the say's `to_ms`. One the agent hasn't seen goes as its
//!   caption and the image, scaled to 1280 px and JPEG 75 (voicelab's measures, 22556 [22621]); one it has, as one
//!   line. A share that started or ended since its last turn says so in one line too.
//! - **Seen:** compared with the last frame of that share the agent was given. A screen or a pane moved if any 32 px
//!   tile of a 1280 px grey copy moved by a mean of over 4 grey levels (a failing test changes only text; voicelab
//!   [22582]); a camera, whose noise moves every frame, if its 64-bit difference hash moved by over 4 bits. At most one
//!   frame of a share to an agent every 2 s.
//! - **`look`**, on the session's own `pointman` server (socket.rs), listed only while it's in a call: the newest
//!   frame of each live share (or one), or a part of the full-size frame to read what's small, at most every 2 s.
//! - **Agents on other machines** (callrelay.rs): their frames go with the say, and their looks, on the direct stream
//!   between the two nodes, never through core. Without one, the words go with a line saying it can't reach them.
//!
//! Frames are only ever in memory here: never on a disk, never in a log.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use base64::Engine as _;
use serde_json::{json, Value};
use tokio::sync::{mpsc, oneshot};
use tokio_tungstenite::tungstenite::Bytes;
use tracing::debug;

use crate::extensions::{BoxFuture, LiveCalls};
use crate::types::pointman::v1::call_relay_frame as cr;

/// What an agent is given of a frame: at most this long an edge, as JPEG of this quality.
pub const LONG_EDGE: usize = 1280;
pub const QUALITY: u8 = 75;
/// At most one frame of a share to an agent this often; and one look.
pub const EVERY: Duration = Duration::from_secs(2);
/// The shares a turn shows, the most recently changed first.
pub const A_TURN: usize = 2;
/// The most a turn or a look gives (stream.proto's `shown`).
const MOST_SHOWN: usize = 4;
/// A caption's longest (stream.proto's Shown.caption).
const CAPTION_MOST: usize = 300;
/// A screen's tiles, and the mean grey levels one moves by before it's changed.
const TILE: usize = 32;
const TILE_MOVED: u64 = 4;
/// A camera's: the bits of its hash that may move while it's the same picture.
const HASH_MOVED: u32 = 4;
/// A frame claiming more pixels a side than this isn't decoded (the apps send at most 1920).
const MOST_SIDE: usize = 8192;
/// The tool's name on the session's own `pointman` server: answered by the node, never core's, and never kept in the
/// session's cached list (relay.rs).
pub const LOOK: &str = "look";
/// How long an agent's node waits for the call's node to answer a look (callrelay.rs).
pub const LOOK_WAIT: Duration = Duration::from_secs(10);

pub const NOTHING: &str = "nothing is shared";
pub const TOO_SOON: &str = "too soon: one look every 2 s";
pub const NO_SUCH: &str = "no such share";

// ------------------------------------------------------------------ the call's shares

/// What's shared: CallShare.Kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Camera,
    Screen,
    Pane,
}

impl Kind {
    fn word(self) -> &'static str {
        match self {
            Kind::Camera => "camera",
            Kind::Screen => "screen",
            Kind::Pane => "video",
        }
    }
}

/// A live share, as its call's store has it.
#[derive(Clone, Debug)]
pub struct Live {
    pub id: String,
    /// Whose it is: their handle, as the engine names speakers.
    pub handle: String,
    pub kind: Kind,
    pub title: String,
    /// Its newest frame's time, Unix ms on the node's clock (none before its first): the most recently changed go
    /// first.
    pub changed_ms: Option<i64>,
}

/// One of a share's frames: when it was showing, on the node's clock, and the JPEG as it came (a clone shares its
/// bytes).
#[derive(Clone)]
pub struct Frame {
    pub ms: i64,
    pub jpeg: Bytes,
}

/// A call's shares and their frames (call_shares.rs's store).
pub trait Shares: Send + Sync {
    fn live(&self) -> Vec<Live>;
    /// The newest frame captured at or before `ms`.
    fn at_or_before(&self, share: &str, ms: i64) -> Option<Frame>;
    fn newest(&self, share: &str) -> Option<Frame>;
}

/// A hosted call's store, as agents read it.
impl Shares for crate::call_shares::ShareStore {
    fn live(&self) -> Vec<Live> {
        use crate::call_shares::Kind as K;
        crate::call_shares::ShareStore::live(self)
            .into_iter()
            .map(|l| Live {
                id: l.id,
                handle: l.handle,
                kind: match l.kind {
                    K::Camera => Kind::Camera,
                    K::Screen => Kind::Screen,
                    K::Pane => Kind::Pane,
                },
                title: l.title,
                changed_ms: Some(l.newest_ms),
            })
            .collect()
    }

    fn at_or_before(&self, share: &str, ms: i64) -> Option<Frame> {
        crate::call_shares::ShareStore::at_or_before(self, share, ms).map(|f| Frame { ms: f.at_ms, jpeg: f.jpeg })
    }

    fn newest(&self, share: &str) -> Option<Frame> {
        crate::call_shares::ShareStore::newest(self, share).map(|f| Frame { ms: f.at_ms, jpeg: f.jpeg })
    }
}

/// A call's shares by its id: the calls this node hosts.
pub type Stores = Arc<dyn Fn(&str) -> Option<Arc<dyn Shares>> + Send + Sync>;

// ------------------------------------------------------------------ pictures

/// A decoded frame: RGB, 3 bytes a pixel.
pub struct Picture {
    pub w: usize,
    pub h: usize,
    pub rgb: Vec<u8>,
}

/// One grey level a pixel (BT.601's luma).
pub struct Grey {
    pub w: usize,
    pub h: usize,
    pub px: Vec<u8>,
}

/// A part of a frame, as fractions of it from its top left.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Region {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl Region {
    /// One within the frame: x and y in 0..=1, w and h over 0 and at most 1. Past the right or bottom edge, it ends
    /// there.
    pub fn new(x: f64, y: f64, w: f64, h: f64) -> Result<Region, String> {
        let unit = |v: f64| v.is_finite() && (0.0..=1.0).contains(&v);
        if !(unit(x) && unit(y) && unit(w) && unit(h) && w > 0.0 && h > 0.0) {
            return Err("region: x and y from 0 to 1, w and h over 0 and at most 1 (fractions of the frame)".into());
        }
        Ok(Region { x, y, w, h })
    }
}

impl Picture {
    pub fn decode(jpeg: &[u8]) -> Result<Picture, String> {
        use zune_jpeg::zune_core::bytestream::ZCursor;
        use zune_jpeg::zune_core::colorspace::ColorSpace;
        use zune_jpeg::zune_core::options::DecoderOptions;
        let opts = DecoderOptions::default()
            .jpeg_set_out_colorspace(ColorSpace::RGB)
            .set_max_width(MOST_SIDE)
            .set_max_height(MOST_SIDE);
        let mut d = zune_jpeg::JpegDecoder::new_with_options(ZCursor::new(jpeg), opts);
        let rgb = d.decode().map_err(|e| format!("not a JPEG it can read ({e:?})"))?;
        let info = d.info().ok_or("a JPEG with no size")?;
        let (w, h) = (usize::from(info.width), usize::from(info.height));
        if w == 0 || h == 0 || rgb.len() != w * h * 3 {
            return Err(format!("a {w}×{h} JPEG that decoded to {} bytes", rgb.len()));
        }
        Ok(Picture { w, h, rgb })
    }

    /// The part `r` of it, at least a pixel each way.
    pub fn crop(&self, r: Region) -> Picture {
        let span = |at: f64, len: f64, side: usize| {
            let a = ((at * side as f64).floor() as usize).min(side - 1);
            let b = (((at + len) * side as f64).ceil() as usize).clamp(a + 1, side);
            (a, b)
        };
        let ((x0, x1), (y0, y1)) = (span(r.x, r.w, self.w), span(r.y, r.h, self.h));
        let mut rgb = Vec::with_capacity((x1 - x0) * (y1 - y0) * 3);
        for y in y0..y1 {
            rgb.extend_from_slice(&self.rgb[(y * self.w + x0) * 3..(y * self.w + x1) * 3]);
        }
        Picture { w: x1 - x0, h: y1 - y0, rgb }
    }

    /// At most `long` px on its long edge, each pixel the mean of what it covers; never made bigger.
    pub fn shrink(self, long: usize) -> Picture {
        let side = self.w.max(self.h);
        if side <= long {
            return self;
        }
        let w = ((self.w * long + side / 2) / side).max(1);
        let h = ((self.h * long + side / 2) / side).max(1);
        let rgb = resample(&self.rgb, 3, (self.w, self.h), (w, h));
        Picture { w, h, rgb }
    }

    pub fn grey(&self) -> Grey {
        let px = self
            .rgb
            .as_chunks::<3>()
            .0
            .iter()
            .map(|[r, g, b]| ((299 * u32::from(*r) + 587 * u32::from(*g) + 114 * u32::from(*b) + 500) / 1000) as u8)
            .collect();
        Grey { w: self.w, h: self.h, px }
    }

    pub fn jpeg(&self, quality: u8) -> Result<Vec<u8>, String> {
        let (w, h) = (u16::try_from(self.w), u16::try_from(self.h));
        let (Ok(w), Ok(h)) = (w, h) else { return Err(format!("a {}×{} picture is too big", self.w, self.h)) };
        let mut out = Vec::new();
        jpeg_encoder::Encoder::new(&mut out, quality)
            .encode(&self.rgb, w, h, jpeg_encoder::ColorType::Rgb)
            .map_err(|e| format!("encoding it: {e}"))?;
        Ok(out)
    }
}

/// Each output pixel's sources along one side, and how much of it each is: `n` pixels averaged down to `m`.
fn footprints(n: usize, m: usize) -> Vec<Vec<(usize, f32)>> {
    let scale = n as f64 / m as f64;
    (0..m)
        .map(|i| {
            let (a, b) = (i as f64 * scale, (i + 1) as f64 * scale);
            (a.floor() as usize..(b.ceil() as usize).min(n))
                .filter_map(|j| {
                    let cover = (b.min(j as f64 + 1.0) - a.max(j as f64)) / scale;
                    (cover > 0.0).then_some((j, cover as f32))
                })
                .collect()
        })
        .collect()
}

/// `px` (`ch` bytes a pixel, `from` w×h) averaged down to `to`: across each row, then down each column.
fn resample(px: &[u8], ch: usize, from: (usize, usize), to: (usize, usize)) -> Vec<u8> {
    let ((w, h), (nw, nh)) = (from, to);
    let (fx, fy) = (footprints(w, nw), footprints(h, nh));
    let mut across = vec![0f32; nw * h * ch];
    for y in 0..h {
        let row = &px[y * w * ch..(y + 1) * w * ch];
        for (x, f) in fx.iter().enumerate() {
            for c in 0..ch {
                across[(y * nw + x) * ch + c] = f.iter().map(|&(j, k)| f32::from(row[j * ch + c]) * k).sum();
            }
        }
    }
    let mut out = vec![0u8; nw * nh * ch];
    for (y, f) in fy.iter().enumerate() {
        for x in 0..nw * ch {
            let v: f32 = f.iter().map(|&(j, k)| across[j * nw * ch + x] * k).sum();
            out[y * nw * ch + x] = v.round().clamp(0.0, 255.0) as u8;
        }
    }
    out
}

impl Grey {
    /// Whether any 32 px tile moved by a mean of over 4 grey levels from the same tile of `before` (another size:
    /// moved).
    pub fn tiles_moved(&self, before: &Grey) -> bool {
        if (self.w, self.h) != (before.w, before.h) {
            return true;
        }
        for ty in (0..self.h).step_by(TILE) {
            for tx in (0..self.w).step_by(TILE) {
                let (x1, y1) = ((tx + TILE).min(self.w), (ty + TILE).min(self.h));
                let moved: u64 = (ty..y1)
                    .map(|y| {
                        let (a, b) = (&self.px[y * self.w + tx..y * self.w + x1], &before.px[y * self.w + tx..y * self.w + x1]);
                        a.iter().zip(b).map(|(p, q)| u64::from(p.abs_diff(*q))).sum::<u64>()
                    })
                    .sum();
                if moved > TILE_MOVED * ((x1 - tx) * (y1 - ty)) as u64 {
                    return true;
                }
            }
        }
        false
    }

    /// Its 64-bit difference hash: a 9×8 grey copy, each bit whether a pixel is brighter than the one to its right.
    pub fn dhash(&self) -> u64 {
        let small = resample(&self.px, 1, (self.w, self.h), (9, 8));
        (0..8).flat_map(|y| (0..8).map(move |x| (y, x))).fold(0u64, |bits, (y, x)| {
            bits << 1 | u64::from(small[y * 9 + x] > small[y * 9 + x + 1])
        })
    }
}

/// What a frame looked like, to tell whether the next one moved: a screen's grey copy, a camera's hash.
pub enum Print {
    Tiles(Grey),
    Hash(u64),
}

impl Print {
    pub fn of(kind: Kind, p: &Picture) -> Print {
        match kind {
            Kind::Camera => Print::Hash(p.grey().dhash()),
            Kind::Screen | Kind::Pane => Print::Tiles(p.grey()),
        }
    }

    pub fn moved(&self, before: &Print) -> bool {
        match (self, before) {
            (Print::Tiles(a), Print::Tiles(b)) => a.tiles_moved(b),
            (Print::Hash(a), Print::Hash(b)) => (a ^ b).count_ones() > HASH_MOVED,
            _ => true,
        }
    }
}

/// A frame made ready for agents once, whichever of them gets it: at 1280 px, its print, and its JPEG when one's sent.
struct Ready {
    ms: i64,
    pic: Picture,
    print: Arc<Print>,
    jpeg: OnceLock<Result<Vec<u8>, String>>,
}

impl Ready {
    fn jpeg(&self) -> Result<Vec<u8>, String> {
        self.jpeg.get_or_init(|| self.pic.jpeg(QUALITY)).clone()
    }
}

// ------------------------------------------------------------------ what each agent's been shown

/// One share as an agent last had it.
struct Seen {
    /// The last frame looked at for it, sent or not.
    ms: i64,
    /// When it was last given a frame, and what that frame looked like.
    at: Instant,
    print: Arc<Print>,
}

#[derive(Default)]
struct Agent {
    seen: HashMap<String, Seen>,
    /// The shares it's been told are on: whose, and of what, for the line when one ends.
    told: HashMap<String, (String, Kind)>,
    looked: Option<Instant>,
}

/// What waits on an agent's queue, in order: a turn for its frames, the words and the time they were said by; or a
/// barge-in, which must stop the answer to a turn still waiting (shipwright, 22556 [22940]), and its answer.
enum Job {
    Turn { calls: Arc<dyn LiveCalls>, text: String, to_ms: Option<i64>, store: Option<Arc<dyn Shares>> },
    Interrupt { calls: Arc<dyn LiveCalls>, done: oneshot::Sender<Result<(), String>> },
}

/// A session's look relayed to its call's node (callrelay.rs's).
pub trait Away: Send + Sync {
    /// None when `live` isn't a session here for a call hosted elsewhere.
    fn look(&self, live: i64, ask: cr::Look) -> Option<BoxFuture<'_, Result<Vec<cr::Shown>, String>>>;
}

/// The live session a socket call comes from, by its `X-MB-Session`: its run, while it's a live session.
pub type Sessions = Arc<dyn Fn(&str) -> Option<i64> + Send + Sync>;

/// What agents in calls see: each agent's shown frames, its turns' queues, and where its looks go.
#[derive(Default)]
pub struct Sight {
    agents: Mutex<HashMap<i64, Arc<Mutex<Agent>>>>,
    queues: Mutex<HashMap<i64, mpsc::UnboundedSender<Job>>>,
    /// Each frame made ready, the newest of each share.
    ready: Mutex<HashMap<String, Arc<Ready>>>,
    /// Each live session in a call hosted here: its call.
    calls: Mutex<HashMap<i64, String>>,
    stores: OnceLock<Stores>,
    sessions: OnceLock<Sessions>,
    away: OnceLock<Arc<dyn Away>>,
}

impl Sight {
    pub fn new() -> Arc<Sight> {
        Arc::new(Sight::default())
    }

    /// The calls this node hosts, and their shares (extensions' start_calls).
    pub fn set_stores(&self, stores: Stores) {
        let _ = self.stores.set(stores);
    }

    pub fn set_sessions(&self, sessions: Sessions) {
        let _ = self.sessions.set(sessions);
    }

    pub fn set_away(&self, away: Arc<dyn Away>) {
        let _ = self.away.set(away);
    }

    /// A call's shares, when this node hosts it.
    pub fn store(&self, call: &str) -> Option<Arc<dyn Shares>> {
        self.stores.get().and_then(|s| s(call))
    }

    /// A live session joined a call this node hosts.
    pub fn joined(&self, live: i64, call: &str) {
        self.calls.lock().unwrap().insert(live, call.to_string());
    }

    /// A live session's gone: what it was shown goes with it, and its turns still waiting.
    pub fn left(&self, live: i64) {
        self.calls.lock().unwrap().remove(&live);
        self.queues.lock().unwrap().remove(&live);
        self.agents.lock().unwrap().remove(&live);
    }

    fn agent(&self, live: i64) -> Arc<Mutex<Agent>> {
        self.agents.lock().unwrap().entry(live).or_default().clone()
    }

    // -------------------------------------------------------------- turns

    /// An agent's turn: its words go into its session with what's shared, once that's picked, after any turn of its
    /// still waiting. Never waits itself: the engine's speech-to-text waits on its answer (voicelab, [22582]).
    pub fn say(
        self: &Arc<Self>,
        calls: Arc<dyn LiveCalls>,
        live: i64,
        text: String,
        to_ms: Option<i64>,
        store: Option<Arc<dyn Shares>>,
    ) {
        self.queue(live, Job::Turn { calls, text, to_ms, store });
    }

    /// An agent's turn stopped (a barge-in): after any turn of its still waiting for its frames, so it stops the answer
    /// to that one rather than reach the session before its words. Answered once it's done.
    pub async fn interrupt(self: &Arc<Self>, calls: Arc<dyn LiveCalls>, live: i64) -> Result<(), String> {
        let (done, answer) = oneshot::channel();
        self.queue(live, Job::Interrupt { calls, done });
        answer.await.unwrap_or_else(|_| Err(format!("live session {live} left")))
    }

    /// One of an agent's jobs, after those still waiting; its queue starts with its first.
    fn queue(self: &Arc<Self>, live: i64, job: Job) {
        let mut queues = self.queues.lock().unwrap();
        let job = match queues.get(&live) {
            Some(q) => match q.send(job) {
                Ok(()) => return,
                Err(mpsc::error::SendError(job)) => job,
            },
            None => job,
        };
        let (tx, mut rx) = mpsc::unbounded_channel();
        let _ = tx.send(job);
        queues.insert(live, tx);
        let me = Arc::downgrade(self);
        tokio::spawn(async move {
            while let Some(job) = rx.recv().await {
                let Some(sight) = me.upgrade() else { return };
                if !sight.queues.lock().unwrap().contains_key(&live) {
                    return; // it left: what's waiting goes with it
                }
                let (calls, text, to_ms, store) = match job {
                    Job::Interrupt { calls, done } => {
                        let _ = done.send(calls.interrupt(live).await);
                        continue;
                    }
                    Job::Turn { calls, text, to_ms, store } => (calls, text, to_ms, store),
                };
                let shown = match store {
                    None => vec![],
                    Some(store) => {
                        let sees = calls.sees(live);
                        let s = sight.clone();
                        let pick = move || {
                            if sees {
                                s.turn(live, &*store, to_ms, Instant::now())
                            } else {
                                s.unreachable(live, &*store)
                            }
                        };
                        tokio::task::spawn_blocking(pick).await.unwrap_or_default()
                    }
                };
                if let Err(e) = calls.say(live, text, shown).await {
                    debug!("live session {live}: its turn: {e}");
                }
            }
        });
    }

    /// What's shared, for an agent's turn whose words end at `to_ms` (or now): the 2 most recently changed live shares'
    /// frames it hasn't seen, a line for each it has, and a line for each that started or ended since its last turn.
    pub fn turn(&self, live: i64, store: &dyn Shares, to_ms: Option<i64>, now: Instant) -> Vec<cr::Shown> {
        let agent = self.agent(live);
        let mut a = agent.lock().unwrap();
        let mut on = store.live();
        let mut shown = ended(&mut a, &on);
        on.sort_by_key(|s| std::cmp::Reverse(s.changed_ms));
        self.forget_ready(&on);
        for (i, s) in on.iter().enumerate() {
            let new = a.told.insert(s.id.clone(), (s.handle.clone(), s.kind)).is_none();
            let frame = match to_ms {
                _ if i >= A_TURN => None,
                Some(ms) => store.at_or_before(&s.id, ms),
                None => store.newest(&s.id),
            };
            let Some(frame) = frame else {
                if new {
                    shown.push(line(format!("[{} started sharing their {}, {}]", s.handle, s.kind.word(), titled(s))));
                }
                continue;
            };
            match self.one(&mut a, s, frame, to_ms, now) {
                Ok(one) => shown.push(one),
                Err(e) => debug!("live session {live}: share {}'s frame: {e}", s.id),
            }
        }
        fit(shown)
    }

    /// One share's frame for an agent: sent if it moved since the one it was last given, more than 2 s ago.
    fn one(&self, a: &mut Agent, s: &Live, frame: Frame, to_ms: Option<i64>, now: Instant) -> Result<cr::Shown, String> {
        let unchanged = || line(format!("[{}: unchanged since you last saw it]", subject(s)));
        if a.seen.get(&s.id).is_some_and(|x| x.ms == frame.ms) {
            return Ok(unchanged());
        }
        let ready = self.ready(s, &frame)?;
        if let Some(x) = a.seen.get_mut(&s.id) {
            if !ready.print.moved(&x.print) {
                // the picture it has: this frame needn't be looked at again
                x.ms = frame.ms;
                return Ok(unchanged());
            }
            if now.duration_since(x.at) < EVERY {
                return Ok(line(format!("[{}: it changed since you last saw it a moment ago; look to see it now]", subject(s))));
            }
        }
        let jpeg = ready.jpeg()?;
        a.seen.insert(s.id.clone(), Seen { ms: frame.ms, at: now, print: ready.print.clone() });
        let when = match to_ms {
            Some(ms) => format!("as they spoke at {}", clock(ms)),
            None => format!("at {}", clock(frame.ms)),
        };
        Ok(cr::Shown { caption: caption(format!("[{}, {} ({}), {when}]", subject(s), titled(s), s.id)), jpeg: Some(jpeg), ..Default::default() })
    }

    /// A share's frame at 1280 px with its print: made once, whichever agent gets it first.
    fn ready(&self, s: &Live, frame: &Frame) -> Result<Arc<Ready>, String> {
        if let Some(r) = self.ready.lock().unwrap().get(&s.id).filter(|r| r.ms == frame.ms) {
            return Ok(r.clone());
        }
        let pic = Picture::decode(&frame.jpeg)?.shrink(LONG_EDGE);
        let print = Arc::new(Print::of(s.kind, &pic));
        let r = Arc::new(Ready { ms: frame.ms, pic, print, jpeg: OnceLock::new() });
        self.ready.lock().unwrap().insert(s.id.clone(), r.clone());
        Ok(r)
    }

    /// Frames made ready for shares that have ended let go.
    fn forget_ready(&self, on: &[Live]) {
        self.ready.lock().unwrap().retain(|id, _| on.iter().any(|s| &s.id == id));
    }

    /// For an agent its frames can't reach (on another machine, with no direct stream to it): a line for each live
    /// share in place of its frame, and the ends since its last turn.
    pub fn unreachable(&self, live: i64, store: &dyn Shares) -> Vec<cr::Shown> {
        let agent = self.agent(live);
        let mut a = agent.lock().unwrap();
        let mut on = store.live();
        let mut shown = ended(&mut a, &on);
        on.sort_by_key(|s| std::cmp::Reverse(s.changed_ms));
        for s in on.iter().take(A_TURN) {
            a.told.insert(s.id.clone(), (s.handle.clone(), s.kind));
            shown.push(line(cant_reach(&s.handle, s.kind.word())));
        }
        fit(shown)
    }

    // -------------------------------------------------------------- looks

    /// An agent's look: the newest frame of each live share (or `share`'s), or the part `region` of its full-size
    /// frame, at most every 2 s.
    pub fn look(
        &self,
        live: i64,
        store: Option<&dyn Shares>,
        share: Option<&str>,
        region: Option<Region>,
        now: Instant,
    ) -> Result<Vec<cr::Shown>, String> {
        let agent = self.agent(live);
        let mut a = agent.lock().unwrap();
        if a.looked.is_some_and(|t| now.duration_since(t) < EVERY) {
            return Err(TOO_SOON.into());
        }
        let Some(store) = store else { return Err(NOTHING.into()) };
        let mut on = store.live();
        if on.is_empty() {
            return Err(NOTHING.into());
        }
        if let Some(id) = share {
            on.retain(|s| s.id == id);
            if on.is_empty() {
                return Err(NO_SUCH.into());
            }
        }
        a.looked = Some(now);
        on.sort_by_key(|s| std::cmp::Reverse(s.changed_ms));
        let mut shown = vec![];
        for s in on.iter().take(MOST_SHOWN) {
            let Some(frame) = store.newest(&s.id) else {
                shown.push(line(format!("[{}, {} ({}): no picture yet]", subject(s), titled(s), s.id)));
                continue;
            };
            let full = match Picture::decode(&frame.jpeg) {
                Ok(p) => p,
                Err(e) => {
                    debug!("live session {live}: share {}'s frame for a look: {e}", s.id);
                    continue;
                }
            };
            let (pic, part) = match region {
                Some(r) => (full.crop(r).shrink(LONG_EDGE), format!(", the part at x {:.2} y {:.2}, {:.2} × {:.2} of it", r.x, r.y, r.w, r.h)),
                None => (full.shrink(LONG_EDGE), String::new()),
            };
            let jpeg = pic.jpeg(QUALITY)?;
            if region.is_none() {
                // it's seen this one now: a turn after compares with it
                a.told.insert(s.id.clone(), (s.handle.clone(), s.kind));
                a.seen.insert(s.id.clone(), Seen { ms: frame.ms, at: now, print: Arc::new(Print::of(s.kind, &pic)) });
            }
            let text = format!("[{}, {} ({}), at {}{part}]", subject(s), titled(s), s.id, clock(frame.ms));
            shown.push(cr::Shown { caption: caption(text), jpeg: Some(jpeg), ..Default::default() });
        }
        Ok(shown)
    }

    /// The live session a socket call comes from, while it's in a call: its run.
    pub fn in_call(&self, session: &str) -> Option<i64> {
        self.sessions.get().and_then(|s| s(session))
    }

    /// A session's `look` tool: answered here for a call this node hosts, else asked of its call's node on the direct
    /// stream.
    pub async fn look_for(
        self: &Arc<Self>,
        session: &str,
        share: Option<String>,
        region: Option<Region>,
    ) -> Result<Vec<cr::Shown>, String> {
        let live = self.in_call(session).ok_or("you aren't in a call")?;
        let call = self.calls.lock().unwrap().get(&live).cloned();
        if let Some(call) = call {
            let (me, store) = (self.clone(), self.store(&call));
            let look = move || me.look(live, store.as_deref(), share.as_deref(), region, Instant::now());
            return tokio::task::spawn_blocking(look).await.map_err(|e| format!("looking: {e}"))?;
        }
        let mut ask = cr::Look::default();
        if let Some(value) = share {
            ask.share = crate::types::pointman::v1::CallShareRef { id: value, ..Default::default() }.into();
        }
        if let Some(r) = region {
            ask.region = cr::Region { x: r.x, y: r.y, w: r.w, h: r.h, ..Default::default() }.into();
        }
        match self.away.get().and_then(|a| a.look(live, ask)) {
            Some(asked) => asked.await,
            None => Err("you aren't in a call yet".into()),
        }
    }
}

/// The lines for shares the agent was told of that are no longer on; it forgets them.
fn ended(a: &mut Agent, on: &[Live]) -> Vec<cr::Shown> {
    let gone: Vec<String> = a.told.keys().filter(|id| !on.iter().any(|s| &s.id == *id)).cloned().collect();
    let mut lines = vec![];
    for id in gone {
        a.seen.remove(&id);
        if let Some((handle, kind)) = a.told.remove(&id) {
            lines.push(line(format!("[{handle} stopped sharing their {}]", kind.word())));
        }
    }
    lines
}

/// At most 4 shown: past that, the lines with no picture go as one.
fn fit(shown: Vec<cr::Shown>) -> Vec<cr::Shown> {
    if shown.len() <= MOST_SHOWN {
        return shown;
    }
    let (pictures, lines): (Vec<_>, Vec<_>) = shown.into_iter().partition(|s| s.jpeg.is_some());
    let joined = lines.iter().map(|s| s.caption.as_str()).collect::<Vec<_>>().join(" ");
    let mut out: Vec<cr::Shown> = pictures.into_iter().take(MOST_SHOWN - 1).collect();
    out.insert(0, line(joined));
    out
}

fn line(text: String) -> cr::Shown {
    cr::Shown { caption: caption(text), ..Default::default() }
}

/// A caption within its 300 chars.
fn caption(text: String) -> String {
    if text.len() <= CAPTION_MOST {
        return text;
    }
    let mut end = CAPTION_MOST - 1;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}]", &text[..end])
}

/// "james's screen"
fn subject(s: &Live) -> String {
    format!("{}'s {}", s.handle, s.kind.word())
}

/// Its title, quoted, on one line.
fn titled(s: &Live) -> String {
    let t: String = s.title.chars().map(|c| if c.is_control() { ' ' } else if c == '"' { '\'' } else { c }).collect();
    format!("\"{}\"", t.trim())
}

fn cant_reach(handle: &str, what: &str) -> String {
    format!("[{handle} is sharing their {what}, but it can't reach you right now]")
}

/// A time on this machine's clock: 12:03:05.
fn clock(ms: i64) -> String {
    let t = ms.div_euclid(1000) as libc::time_t;
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    // SAFETY: localtime_r writes only into `tm`, which lives for the call
    if unsafe { libc::localtime_r(&t, &mut tm) }.is_null() {
        return String::new();
    }
    format!("{:02}:{:02}:{:02}", tm.tm_hour, tm.tm_min, tm.tm_sec)
}

// ------------------------------------------------------------------ through core

/// A turn's words as they go through core, which never carries a frame (stream.proto's Say.shown): each frame's caption
/// in place becomes the line that it can't reach the agent, the other lines as they are, before the words. Nothing
/// added when that would take the words past a say's 16 KiB.
pub fn for_core(text: String, shown: Vec<cr::Shown>) -> String {
    if shown.is_empty() {
        return text;
    }
    let lines: Vec<String> = shown
        .into_iter()
        .map(|s| match s.jpeg {
            None => s.caption,
            // "[james's screen, …" was made by `one` or `look` here: whose, and what
            Some(_) => {
                let head = s.caption.trim_start_matches('[');
                let head = head.split([',', ':', ']']).next().unwrap_or_default();
                match head.rsplit_once("'s ") {
                    Some((handle, what)) => cant_reach(handle, what),
                    None => "[something is shared in the call, but it can't reach you right now]".into(),
                }
            }
        })
        .collect();
    let words = format!("{}\n{text}", lines.join("\n"));
    if words.len() > 16 << 10 {
        text
    } else {
        words
    }
}

// ------------------------------------------------------------------ the session's tool

/// The `look` tool, as the session's `pointman` server lists it while it's in a call.
pub fn look_tool() -> Value {
    let fraction = |what: &str| json!({"type": "number", "minimum": 0, "maximum": 1, "description": what});
    json!({
        "name": LOOK,
        "description": "See what's shared in your voice call right now: the newest picture of each screen, camera or \
            video shared, or only one share. With region, a part of the full-size picture, to read text that's too \
            small. At most once every 2 s. Your turns already bring each new picture as the person finished \
            speaking: look when you need it newer, or closer.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "share": {"type": "string", "description": "One share, by the id in its caption (share_3). Unset: every share."},
                "region": {
                    "type": "object",
                    "description": "A part of the picture, as fractions of it from its top left: x 0.5, y 0, w 0.5, h 0.5 is its top-right quarter.",
                    "properties": {"x": fraction("left edge"), "y": fraction("top edge"), "w": fraction("width"), "h": fraction("height")},
                    "required": ["x", "y", "w", "h"]
                }
            }
        }
    })
}

/// A `look` tool call's arguments: the share and the region asked for.
pub fn look_args(args: &Value) -> Result<(Option<String>, Option<Region>), String> {
    let share = match args.get("share") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) if !s.trim().is_empty() => Some(s.trim().to_string()),
        Some(_) => return Err("share: a share's id, as its caption names it (share_3)".into()),
    };
    let region = match args.get("region") {
        None | Some(Value::Null) => None,
        Some(r) => {
            let f = |k: &str| r.get(k).and_then(Value::as_f64).ok_or_else(|| format!("region: {k} is missing"));
            Some(Region::new(f("x")?, f("y")?, f("w")?, f("h")?)?)
        }
    };
    Ok((share, region))
}

/// A `look` tool call's answer: each share's caption and picture, or why there's none.
pub fn look_answer(got: Result<Vec<cr::Shown>, String>) -> Value {
    match got {
        Err(why) => json!({"content": [{"type": "text", "text": why}], "isError": why != NOTHING}),
        Ok(shown) => {
            let mut content = vec![];
            for s in shown {
                content.push(json!({"type": "text", "text": s.caption}));
                if let Some(jpeg) = s.jpeg {
                    let data = base64::engine::general_purpose::STANDARD.encode(jpeg);
                    content.push(json!({"type": "image", "data": data, "mimeType": "image/jpeg"}));
                }
            }
            json!({"content": content})
        }
    }
}

/// A user message's content with what's shown before the words (docs/dev/call-video.md): each caption, with its image
/// after it, then the words.
pub fn content(text: &str, shown: &[cr::Shown]) -> Value {
    let mut content = vec![];
    for s in shown {
        content.push(json!({"type": "text", "text": s.caption}));
        if let Some(jpeg) = &s.jpeg {
            let data = base64::engine::general_purpose::STANDARD.encode(jpeg);
            content.push(json!({"type": "image", "source": {"type": "base64", "media_type": "image/jpeg", "data": data}}));
        }
    }
    content.push(json!({"type": "text", "text": text}));
    Value::Array(content)
}

#[cfg(test)]
mod tests;
