//! A video pane's sound (docs/dev/video.md, "Sound"; Swift's Panes/PaneSound.swift): AAC-LC in ADTS from the node, on
//! the pictures' key and path, told apart by its nonce's direction (2), with its own seq. Not newest-wins: each frame
//! is opened in turn and played about 150 ms behind what comes in, so a late one still plays in its place; more than
//! 500 ms ahead of what's heard (a burst after a stall), what comes is dropped until it catches up. What's being heard
//! is a clock of captured time, which the pictures are shown by (`PicturesOnClock`), so the two stay in step.
//!
//! The player is AVAudioEngine's, on a thread of its own (the engine is touched only there): ADTS frames decoded to
//! PCM by AVAudioConverter, scheduled one after another on a player node. Every 20 ms it notes where playing has got,
//! and the clock other threads read goes from that note. Elsewhere than a Mac there's no player, so no sound.

use std::sync::Arc;
#[cfg(test)]
use std::time::Duration;
use std::time::Instant;

use chacha20poly1305::aead::{Aead, KeyInit};
use chacha20poly1305::{ChaCha20Poly1305, Key, Nonce};
use next_board::VideoPicture;
use serde_json::Value;

#[cfg(test)]
use crate::locks::Mutex;

/// the nonce's direction for the node's sound
pub(crate) const SOUND: u32 = 2;
/// captured_ms, seq
const HEADER: usize = 8 + 8;
/// how much is held before playing starts, and how far ahead of what's heard it may run
const JITTER: f64 = 0.15;
const MOST: f64 = 0.5;

/// What the extension said its sound is (`opened`'s `video.audio`): AAC-LC in ADTS.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct AudioInfo {
    pub rate: u32,
    pub channels: u32,
}

impl AudioInfo {
    /// `video.audio`; None for none, or for one this app can't play (not AAC, a rate or channels out of range)
    pub(crate) fn of(v: &Value) -> Option<AudioInfo> {
        if !v.is_object() || v["codec"].as_str().unwrap_or("aac") != "aac" {
            return None;
        }
        let rate = v["rate"].as_u64().filter(|r| (8000..=96000).contains(r))? as u32;
        let channels = v["channels"].as_u64().filter(|c| (1..=2).contains(c))? as u32;
        Some(AudioInfo { rate, channels })
    }
}

/// A sound frame as it came, opened: when its first sample was captured, its seq, and whole ADTS frames.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SoundFrame {
    pub captured_ms: u64,
    pub seq: u64,
    pub adts: Vec<u8>,
}

/// A sound frame opened under the pane's key; None for one that doesn't open, isn't sound, or whose inner seq isn't
/// its nonce's.
pub(crate) fn open_sound(wire: &[u8], key: &[u8; 32]) -> Option<SoundFrame> {
    let (direction, seq) = crate::video::place(wire)?;
    if direction != SOUND || wire.len() < 12 + HEADER + 16 {
        return None;
    }
    let plain = ChaCha20Poly1305::new(Key::from_slice(key)).decrypt(Nonce::from_slice(&wire[..12]), &wire[12..]).ok()?;
    if plain.len() <= HEADER {
        return None;
    }
    let n = |at: usize| u64::from_be_bytes(plain[at..at + 8].try_into().unwrap());
    (n(8) == seq).then(|| SoundFrame { captured_ms: n(0), seq, adts: plain[HEADER..].to_vec() })
}

/// A sound frame as the node seals it: the tests' node.
#[cfg(test)]
pub(crate) fn seal_sound(key: &[u8; 32], f: &SoundFrame) -> Vec<u8> {
    let mut nonce = [0u8; 12];
    nonce[..4].copy_from_slice(&SOUND.to_be_bytes());
    nonce[4..].copy_from_slice(&f.seq.to_be_bytes());
    let plain = [f.captured_ms.to_be_bytes().as_slice(), &f.seq.to_be_bytes(), &f.adts].concat();
    let sealed = ChaCha20Poly1305::new(Key::from_slice(key)).encrypt(Nonce::from_slice(&nonce), plain.as_slice()).unwrap();
    [nonce.as_slice(), &sealed].concat()
}

/// ADTS (ISO/IEC 14496-3, 1.A.2): AAC frames, each with a 7-byte header (9 with a CRC) that says its length.
pub(crate) mod adts {
    pub const RATES: [u32; 13] = [96000, 88200, 64000, 48000, 44100, 32000, 24000, 22050, 16000, 12000, 11025, 8000, 7350];

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub struct Header {
        /// the audio object type less 1 (1: AAC-LC)
        pub profile: u8,
        pub rate_index: u8,
        pub channels: u8,
        /// the whole frame's, header included
        pub length: usize,
        pub header_length: usize,
    }

    impl Header {
        pub fn rate(&self) -> u32 {
            RATES.get(self.rate_index as usize).copied().unwrap_or(0)
        }
    }

    pub fn header(d: &[u8], i: usize) -> Option<Header> {
        let b = d.get(i..i + 7)?;
        // the sync word, layer 0
        if b[0] != 0xFF || b[1] & 0xF6 != 0xF0 {
            return None;
        }
        let length = ((b[3] & 0x03) as usize) << 11 | (b[4] as usize) << 3 | (b[5] as usize) >> 5;
        let header_length = if b[1] & 0x01 == 1 { 7 } else { 9 };
        if length <= header_length {
            return None;
        }
        Some(Header { profile: b[2] >> 6, rate_index: (b[2] >> 2) & 0x0F, channels: (b[2] & 0x01) << 2 | b[3] >> 6, length, header_length })
    }

    /// Each frame's header and its raw AAC; None unless it's whole frames, one after another.
    pub fn packets(d: &[u8]) -> Option<Vec<(Header, &[u8])>> {
        let mut out = vec![];
        let mut i = 0;
        while i < d.len() {
            let h = header(d, i)?;
            if i + h.length > d.len() {
                return None;
            }
            out.push((h, &d[i + h.header_length..i + h.length]));
            i += h.length;
        }
        (!out.is_empty()).then_some(out)
    }

    /// The decoder's AudioSpecificConfig: object type (5 bits), rate index (4), channels (4), then 3 zero bits.
    pub fn config(h: &Header) -> [u8; 2] {
        let v: u16 = (h.profile as u16 + 1) << 11 | (h.rate_index as u16) << 7 | (h.channels as u16) << 3;
        v.to_be_bytes()
    }
}

/// What's scheduled to play, as a clock: from which sample on, what captured moment, for how long.
#[derive(Clone, Debug)]
pub(crate) struct SoundClock {
    pub rate: f64,
    segments: Vec<Segment>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Segment {
    pub start: i64,
    pub captured_ms: u64,
    pub frames: i64,
}

impl SoundClock {
    pub(crate) fn new(rate: f64) -> SoundClock {
        SoundClock { rate, segments: vec![] }
    }

    /// where the last one ends: the next goes there
    pub(crate) fn end(&self) -> Option<i64> {
        self.segments.last().map(|s| s.start + s.frames)
    }

    pub(crate) fn add(&mut self, s: Segment) {
        self.segments.push(s);
        if self.segments.len() > 64 {
            self.segments.remove(0);
        }
    }

    pub(crate) fn reset(&mut self) {
        self.segments.clear();
    }

    /// The captured time being heard at `sample`, None in a gap or past the end.
    pub(crate) fn captured(&self, sample: i64) -> Option<u64> {
        let s = self.segments.iter().rev().find(|s| s.start <= sample)?;
        (sample < s.start + s.frames).then(|| s.captured_ms + ((sample - s.start) as f64 / self.rate * 1000.) as u64)
    }
}

/// The pictures that came before their moment in the sound: held, in captured order (8 at most), each shown when the
/// sound's clock reaches it. With no clock (no sound, or it's filling up), the newest shows.
#[derive(Default)]
pub(crate) struct PicturesOnClock {
    held: Vec<(u64, VideoPicture)>,
}

impl PicturesOnClock {
    const MOST: usize = 8;

    pub(crate) fn add(&mut self, captured_ms: u64, p: VideoPicture) {
        self.held.push((captured_ms, p));
        self.held.sort_by_key(|(c, _)| *c);
        if self.held.len() > Self::MOST {
            let extra = self.held.len() - Self::MOST;
            self.held.drain(..extra);
        }
    }

    /// What to show now: the newest at or before the clock (those before it go), else nothing yet.
    pub(crate) fn due(&mut self, clock: Option<u64>) -> Option<VideoPicture> {
        let Some(clock) = clock else { return self.held.drain(..).next_back().map(|(_, p)| p) };
        let i = self.held.iter().rposition(|(c, _)| *c <= clock)?;
        self.held.drain(..=i).next_back().map(|(_, p)| p)
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.held.is_empty()
    }
}

/// Where a pane's sound goes: played, or a test's fake. `take` gets the frames in seq order.
pub(crate) trait Output: Send + Sync {
    fn take(&self, f: SoundFrame);
    /// the captured time (Unix ms) of what's being heard now; None while nothing plays (filling, run dry)
    fn clock(&self) -> Option<u64>;
    fn stop(&self);
}

/// What the player thread notes, and the clock reads.
#[derive(Default)]
struct Noted {
    map: Option<SoundClock>,
    /// where playing had got, and when
    heard: Option<(i64, Instant)>,
    stopped: bool,
}

impl Noted {
    /// From the last note, carried on to now: None while nothing plays, or the note's stale (the engine stopped).
    fn clock(&self) -> Option<u64> {
        let (sample, at) = self.heard?;
        let map = self.map.as_ref()?;
        let since = at.elapsed().as_secs_f64();
        if since >= 0.2 {
            return None;
        }
        map.captured(sample + (since * map.rate) as i64)
    }
}

/// The player, on a Mac; None elsewhere.
pub(crate) fn player() -> Option<Arc<dyn Output>> {
    #[cfg(target_os = "macos")]
    {
        Some(Arc::new(mac::Player::start()))
    }
    #[cfg(not(target_os = "macos"))]
    {
        None
    }
}

#[cfg(target_os = "macos")]
mod mac {
    use std::cell::Cell;
    use std::ptr::{NonNull, null_mut};
    use std::sync::Arc;
    use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
    use std::time::{Duration, Instant};

    use block2::RcBlock;
    use objc2::AllocAnyThread;
    use objc2::rc::Retained;
    use objc2_avf_audio::{
        AVAudioBuffer, AVAudioCommonFormat, AVAudioCompressedBuffer, AVAudioConverter, AVAudioConverterInputStatus, AVAudioConverterOutputStatus,
        AVAudioEngine, AVAudioFormat, AVAudioPCMBuffer, AVAudioPacketCount, AVAudioPlayerNode, AVAudioPlayerNodeBufferOptions, AVAudioTime,
    };
    use objc2_core_audio_types::{AudioStreamBasicDescription, AudioStreamPacketDescription, kAudioFormatMPEG4AAC};
    use objc2_foundation::NSData;

    use super::{JITTER, MOST, Noted, Output, Segment, SoundClock, SoundFrame, adts};
    use crate::locks::Mutex;

    enum Msg {
        Frame(SoundFrame),
        Stop,
    }

    pub struct Player {
        tx: Mutex<Sender<Msg>>,
        noted: Arc<Mutex<Noted>>,
    }

    impl Player {
        pub fn start() -> Player {
            let (tx, rx) = channel();
            let noted = Arc::new(Mutex::new(Noted::default()));
            let n = noted.clone();
            let _ = std::thread::Builder::new().name("live-sound".into()).spawn(move || run(rx, n));
            Player { tx: Mutex::new(tx), noted }
        }
    }

    impl Output for Player {
        fn take(&self, f: SoundFrame) {
            let _ = self.tx.lock().unwrap().send(Msg::Frame(f));
        }
        fn clock(&self) -> Option<u64> {
            self.noted.lock().unwrap().clock()
        }
        fn stop(&self) {
            {
                let mut n = self.noted.lock().unwrap();
                n.stopped = true;
                n.heard = None;
            }
            let _ = self.tx.lock().unwrap().send(Msg::Stop);
        }
    }

    impl Drop for Player {
        fn drop(&mut self) {
            let _ = self.tx.lock().unwrap().send(Msg::Stop);
        }
    }

    /// ADTS AAC to PCM (32-bit float, not interleaved, at the sound's own rate and channels).
    struct Decoder {
        aac: Retained<AVAudioFormat>,
        pcm: Retained<AVAudioFormat>,
        converter: Retained<AVAudioConverter>,
    }

    impl Decoder {
        fn new(first: &adts::Header) -> Option<Decoder> {
            if first.rate() == 0 || !(1..=2).contains(&first.channels) {
                return None;
            }
            let mut asbd = AudioStreamBasicDescription {
                mSampleRate: first.rate() as f64,
                mFormatID: kAudioFormatMPEG4AAC,
                mFormatFlags: first.profile as u32 + 1,
                mBytesPerPacket: 0,
                mFramesPerPacket: 1024,
                mBytesPerFrame: 0,
                mChannelsPerFrame: first.channels as u32,
                mBitsPerChannel: 0,
                mReserved: 0,
            };
            let cookie = NSData::with_bytes(&adts::config(first));
            unsafe {
                let aac = AVAudioFormat::initWithStreamDescription(AVAudioFormat::alloc(), NonNull::from(&mut asbd))?;
                aac.setMagicCookie(Some(&*cookie));
                let pcm = AVAudioFormat::initWithCommonFormat_sampleRate_channels_interleaved(
                    AVAudioFormat::alloc(),
                    AVAudioCommonFormat::PCMFormatFloat32,
                    first.rate() as f64,
                    first.channels as u32,
                    false,
                )?;
                let converter = AVAudioConverter::initFromFormat_toFormat(AVAudioConverter::alloc(), &aac, &pcm)?;
                converter.setMagicCookie(Some(&*cookie));
                Some(Decoder { aac, pcm, converter })
            }
        }

        /// The frames' samples, or None when they don't decode.
        fn decode(&self, packets: &[(adts::Header, &[u8])]) -> Option<Retained<AVAudioPCMBuffer>> {
            let size = packets.iter().map(|(_, p)| p.len()).max().unwrap_or(0);
            unsafe {
                let input = AVAudioCompressedBuffer::initWithFormat_packetCapacity_maximumPacketSize(
                    AVAudioCompressedBuffer::alloc(),
                    &self.aac,
                    packets.len() as AVAudioPacketCount,
                    size as isize,
                );
                let data = input.data().as_ptr() as *mut u8;
                let descriptions = input.packetDescriptions();
                if descriptions.is_null() {
                    return None;
                }
                let mut offset = 0usize;
                for (i, (_, p)) in packets.iter().enumerate() {
                    std::ptr::copy_nonoverlapping(p.as_ptr(), data.add(offset), p.len());
                    *descriptions.add(i) = AudioStreamPacketDescription { mStartOffset: offset as i64, mVariableFramesInPacket: 0, mDataByteSize: p.len() as u32 };
                    offset += p.len();
                }
                input.setPacketCount(packets.len() as AVAudioPacketCount);
                input.setByteLength(offset as u32);
                let out = AVAudioPCMBuffer::initWithPCMFormat_frameCapacity(AVAudioPCMBuffer::alloc(), &self.pcm, 1024 * packets.len() as u32)?;
                let fed = Cell::new(false);
                let given: *mut AVAudioBuffer = Retained::as_ptr(&input) as *mut AVAudioBuffer;
                let block = RcBlock::new(move |_n: AVAudioPacketCount, status: NonNull<AVAudioConverterInputStatus>| -> *mut AVAudioBuffer {
                    if fed.get() {
                        *status.as_ptr() = AVAudioConverterInputStatus::NoDataNow;
                        return null_mut();
                    }
                    fed.set(true);
                    *status.as_ptr() = AVAudioConverterInputStatus::HaveData;
                    given
                });
                let mut error = None;
                let status = self.converter.convertToBuffer_error_withInputFromBlock(&out, Some(&mut error), RcBlock::as_ptr(&block));
                (status != AVAudioConverterOutputStatus::Error && error.is_none() && out.frameLength() > 0).then_some(out)
            }
        }
    }

    /// The engine and what it plays: only on the player's thread.
    struct Engine {
        engine: Retained<AVAudioEngine>,
        player: Retained<AVAudioPlayerNode>,
        decoder: Option<Decoder>,
        filling: Vec<(u64, Retained<AVAudioPCMBuffer>)>,
        noted: Arc<Mutex<Noted>>,
    }

    fn run(rx: Receiver<Msg>, noted: Arc<Mutex<Noted>>) {
        let mut e = unsafe { Engine { engine: AVAudioEngine::new(), player: AVAudioPlayerNode::new(), decoder: None, filling: vec![], noted } };
        let mut noting = Instant::now();
        loop {
            match rx.recv_timeout(Duration::from_millis(20)) {
                Ok(Msg::Frame(f)) => e.take(f),
                Ok(Msg::Stop) | Err(RecvTimeoutError::Disconnected) => break,
                Err(RecvTimeoutError::Timeout) => {}
            }
            if noting.elapsed() >= Duration::from_millis(20) {
                noting = Instant::now();
                e.note();
            }
        }
        unsafe {
            e.player.stop();
            e.engine.stop();
        }
    }

    impl Engine {
        fn take(&mut self, f: SoundFrame) {
            if self.noted.lock().unwrap().stopped {
                return;
            }
            let Some(packets) = adts::packets(&f.adts) else { return };
            if self.decoder.is_none() {
                let Some(made) = Decoder::new(&packets[0].0) else { return };
                unsafe {
                    self.engine.attachNode(&self.player);
                    let mixer = self.engine.mainMixerNode();
                    self.engine.connect_to_format(&self.player, &mixer, Some(&*made.pcm));
                }
                let rate = unsafe { made.pcm.sampleRate() };
                self.noted.lock().unwrap().map = Some(SoundClock::new(rate));
                self.decoder = Some(made);
            }
            let Some(d) = &self.decoder else { return };
            let Some(buffer) = d.decode(&packets) else { return };
            let rate = unsafe { d.pcm.sampleRate() };
            self.play(buffer, f.captured_ms, rate);
        }

        /// the player's sample now, while it plays
        fn sample(&self) -> Option<i64> {
            unsafe {
                let rendered = self.player.lastRenderTime()?;
                if !rendered.isSampleTimeValid() {
                    return None;
                }
                Some(self.player.playerTimeForNodeTime(&rendered)?.sampleTime())
            }
        }

        fn play(&mut self, buffer: Retained<AVAudioPCMBuffer>, captured_ms: u64, rate: f64) {
            let now = self.sample();
            let end = self.noted.lock().unwrap().map.as_ref().and_then(SoundClock::end);
            let running = unsafe { self.engine.isRunning() };
            if let (Some(now), true, Some(end)) = (now, running, end)
                && end >= now
            {
                // far ahead: dropped, to catch up
                if (end - now) as f64 / rate < MOST {
                    self.schedule(&buffer, end, captured_ms);
                }
                return;
            }
            // not started, or run dry: fill up again first
            self.filling.push((captured_ms, buffer));
            let held: f64 = self.filling.iter().map(|(_, b)| unsafe { b.frameLength() } as f64 / rate).sum();
            if held < JITTER {
                return;
            }
            if !running {
                unsafe {
                    if self.engine.startAndReturnError().is_err() {
                        self.filling.clear();
                        return;
                    }
                    self.player.play();
                }
            }
            let mut at = self.sample().unwrap_or(0) + (rate * 0.02) as i64;
            if let Some(m) = self.noted.lock().unwrap().map.as_mut() {
                m.reset();
            }
            for (c, b) in std::mem::take(&mut self.filling) {
                self.schedule(&b, at, c);
                at += unsafe { b.frameLength() } as i64;
            }
        }

        fn schedule(&self, buffer: &AVAudioPCMBuffer, start: i64, captured_ms: u64) {
            unsafe {
                let rate = buffer.format().sampleRate();
                let when = AVAudioTime::timeWithSampleTime_atRate(start, rate);
                self.player.scheduleBuffer_atTime_options_completionHandler(buffer, Some(&*when), AVAudioPlayerNodeBufferOptions(0), null_mut());
                if let Some(m) = self.noted.lock().unwrap().map.as_mut() {
                    m.add(Segment { start, captured_ms, frames: buffer.frameLength() as i64 });
                }
            }
        }

        /// where playing has got, for the clock
        fn note(&self) {
            let now = self.sample();
            self.noted.lock().unwrap().heard = now.map(|s| (s, Instant::now()));
        }
    }
}

/// A fake output: what it was given, and a clock the test sets.
#[cfg(test)]
pub(crate) struct Heard {
    pub frames: Mutex<Vec<SoundFrame>>,
    pub clock: Mutex<Option<u64>>,
    pub stopped: std::sync::atomic::AtomicBool,
}

#[cfg(test)]
impl Output for Heard {
    fn take(&self, f: SoundFrame) {
        self.frames.lock().unwrap().push(f);
    }
    fn clock(&self) -> Option<u64> {
        *self.clock.lock().unwrap()
    }
    fn stop(&self) {
        self.stopped.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

/// how long a test waits for something
#[cfg(test)]
pub(crate) const WAIT: Duration = Duration::from_secs(5);

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(s: &str) -> Vec<u8> {
        (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect()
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
    fn a_sound_frame_is_video_mds_known_answer_and_its_adts_reads() {
        let wire = hex("000000020000000000000003ce27d550ab5189aaf9d997d100abc13cc18bf19f7b40cde1bbc0cc6d7fc291c403967db6464ea617");
        let f = open_sound(&wire, &KEY).expect("it opens");
        let aac = vec![0xff, 0xf1, 0x50, 0x80, 0x01, 0x1f, 0xfc, 0x21];
        assert_eq!(f, SoundFrame { captured_ms: 1760576400123, seq: 3, adts: aac.clone() });
        assert_eq!(seal_sound(&KEY, &f), wire, "the tests' node seals it as the node does");
        assert_eq!(crate::video::open_frame(&wire, &KEY), None, "not a picture");
        let p = adts::packets(&aac).expect("one whole frame");
        assert_eq!(p.len(), 1);
        let (h, payload) = p[0];
        assert_eq!((h.profile, h.rate(), h.channels, h.length, h.header_length), (1, 44100, 2, 8, 7), "AAC-LC, 44.1 kHz, stereo");
        assert_eq!(payload, [0x21]);
        assert_eq!(adts::config(&h), [0x12, 0x10], "AudioSpecificConfig: LC, index 4, two channels");
        assert_eq!(adts::packets(&aac[..7]), None, "a cut frame isn't whole");
        assert_eq!(adts::packets(&[aac.clone(), aac.clone()].concat()).map(|p| p.len()), Some(2));
    }

    #[test]
    fn what_the_extension_says_of_its_sound_is_taken_only_when_this_app_can_play_it() {
        use serde_json::json;
        assert_eq!(AudioInfo::of(&json!({"codec": "aac", "rate": 48000, "channels": 1})), Some(AudioInfo { rate: 48000, channels: 1 }));
        assert_eq!(AudioInfo::of(&json!({"codec": "opus", "rate": 48000, "channels": 1})), None);
        assert_eq!(AudioInfo::of(&json!({"rate": 4000, "channels": 1})), None);
        assert_eq!(AudioInfo::of(&json!({"rate": 48000, "channels": 6})), None);
        assert_eq!(AudioInfo::of(&serde_json::Value::Null), None);
    }

    #[test]
    fn the_clock_says_what_captured_moment_is_heard() {
        let mut c = SoundClock::new(48000.);
        c.add(Segment { start: 1000, captured_ms: 5_000, frames: 4800 });
        c.add(Segment { start: 5800, captured_ms: 5_100, frames: 4800 });
        assert_eq!(c.end(), Some(10_600));
        assert_eq!(c.captured(1000), Some(5_000));
        assert_eq!(c.captured(1000 + 2400), Some(5_050), "half way: 50 ms on");
        assert_eq!(c.captured(5800 + 480), Some(5_110));
        assert_eq!(c.captured(999), None, "before it");
        assert_eq!(c.captured(10_600), None, "past the end");
    }

    #[test]
    fn pictures_wait_for_their_moment_in_the_sound_and_with_none_the_newest_shows() {
        let pic = |seq: u64| VideoPicture { seq, width: 1, height: 1, bgra: vec![0; 4] };
        let mut h = PicturesOnClock::default();
        h.add(1_200, pic(2));
        h.add(1_100, pic(1));
        h.add(1_300, pic(3));
        assert_eq!(h.due(Some(1_000)), None, "none's moment yet");
        assert_eq!(h.due(Some(1_250)).map(|p| p.seq), Some(2), "the newest due; the one before it goes");
        assert_eq!(h.due(Some(1_250)), None);
        assert_eq!(h.due(None).map(|p| p.seq), Some(3), "no clock: the newest");
        assert!(h.is_empty());
        for s in 0..12 {
            h.add(s, pic(s));
        }
        assert_eq!(h.due(Some(1_000)).map(|p| p.seq), Some(11));
    }

    #[test]
    fn the_noted_clock_runs_on_from_its_note_and_goes_stale() {
        let mut n = Noted { map: Some(SoundClock::new(1000.)), heard: Some((0, Instant::now())), stopped: false };
        n.map.as_mut().unwrap().add(Segment { start: 0, captured_ms: 10_000, frames: 1000 });
        assert!(n.clock().is_some_and(|c| (10_000..10_100).contains(&c)), "{:?}", n.clock());
        n.heard = Some((0, Instant::now() - Duration::from_millis(300)));
        assert_eq!(n.clock(), None, "a note 300 ms old: the engine stopped");
    }
}
