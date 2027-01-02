//! A call's sound on this Mac (docs/dev/call.md; Swift's Panes/CallSound.swift and PaneCall.swift's CallJitter): the
//! agents' voices played and the mic sent, as Opus both ways through AVAudioConverter (so no codec library comes with
//! the app; it resamples the mic to `up.rate` in the same step), 20 ms a packet.
//!
//! - **The voices:** each packet the feed hands over (in seq order) is decoded on a thread of its own into the jitter
//!   buffer ([`CallJitter`]: about 60 ms held before playing, 500 ms at most, a flush dropping what's held through a
//!   seq), which an AVAudioSourceNode pulls from as the sound card wants it.
//! - **The mic:** one AVAudioEngine with the system's voice processing (echo cancelling) on its input, so the echo
//!   canceller hears what the speaker plays. Its tap's buffers are copied and encoded on the mic's own thread, each
//!   packet timed by [`MicClock`]. Muted, nothing goes up.
//! - **Asking:** the microphone is asked for first; refused, the voices still play, nothing goes up, and the call says
//!   where to turn it on.
//! - **When it won't start** with echo cancelling (VEL-106: error -10875 on Bluetooth earbuds, hands-free 16 kHz in and
//!   44.1 kHz out), it starts once more without it and says echo cancelling is off. Any other failure says which step
//!   and its error's code.
//! - **The device changing** under it (earbuds in or out, another input or output) stops the engine; it's built again
//!   for the device there is now, echo cancelling tried first again.
//!
//! The engine, its nodes and the converters are touched only on their own threads. Tests never make the real card:
//! they hand the feed a stand-in (call_feed.rs's `Kit`), so no test touches the microphone; the Opus test needs none.

use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::mpsc::{Sender, channel};

use next_board::call_room::Sound;

use crate::locks::Mutex;

/// What the sound card hands back to the call.
pub(crate) struct Ends {
    /// one Opus packet of `up`, and when its first sample was captured (Unix ms)
    pub mic: Arc<dyn Fn(Vec<u8>, u64) + Send + Sync>,
    /// what the call says of its sound now: why it couldn't start, or what's missing (no mic, no echo cancelling);
    /// None once it's well
    pub said: Arc<dyn Fn(Option<String>) + Send + Sync>,
}

/// The sound card's side of a call: the real one, or a stand-in.
pub(crate) trait SoundCard: Send + Sync {
    /// one of the agents' Opus packets, in seq order
    fn voice(&self, seq: u64, opus: Vec<u8>);
    /// a barge-in: what's held through `through` goes (all of it without one), and anything older still coming
    fn flush(&self, through: Option<u64>);
    /// muted: nothing goes up
    fn set_muted(&self, on: bool);
    /// the call's over here: the mic and the voices stop
    fn stop(&self);
}

/// Makes a call's sound card for its `down` and `up`.
pub(crate) type MakeSound = Arc<dyn Fn(&Sound, &Sound, Ends) -> Arc<dyn SoundCard> + Send + Sync>;

/// Swift's words when the microphone is refused (CallSound.start), with this app's name
pub(crate) const MIC_REFUSED: &str = "Pointman can't use the microphone: turn it on in System Settings › Privacy & Security › Microphone.";

/// The app's sound card: AVAudioEngine's on a Mac; elsewhere none, and the call says so.
pub(crate) fn maker() -> MakeSound {
    Arc::new(|down: &Sound, up: &Sound, ends: Ends| -> Arc<dyn SoundCard> {
        #[cfg(target_os = "macos")]
        {
            mac::card(down, up, ends)
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = (down, up, &ends.mic);
            (ends.said)(Some(crate::calls::NO_SOUND.into()));
            Arc::new(Quiet)
        }
    })
}

/// No sound card: nothing plays and nothing goes up.
#[cfg(not(target_os = "macos"))]
struct Quiet;

#[cfg(not(target_os = "macos"))]
impl SoundCard for Quiet {
    fn voice(&self, _seq: u64, _opus: Vec<u8>) {}
    fn flush(&self, _through: Option<u64>) {}
    fn set_muted(&self, _on: bool) {}
    fn stop(&self) {}
}

// ---- the voices' jitter buffer, and the mic's clock: plain values, so the tests run them without a sound card

/// The agents' voices, held about 60 ms before they play (call.md, "The app plays"), so a packet that comes a little late
/// still plays in its place. Packets go in by seq as they're decoded; the player pulls samples as the sound card wants
/// them. One at or below what has played (or was flushed) is dropped. Run dry, it waits until 60 ms are held again.
/// More than `most` held (a burst after a stall), the oldest go. A flush (a barge-in) drops what it holds through that
/// seq. Samples are interleaved when there are two channels.
#[derive(Debug)]
pub(crate) struct CallJitter {
    channels: usize,
    /// held before playing starts, and again after it runs dry (samples a channel)
    target: usize,
    /// held at most; past it the oldest go
    most: usize,
    /// by seq, lowest first
    queue: VecDeque<(u64, Vec<f32>)>,
    /// the packet playing now, and how far into it
    current: Option<(u64, Vec<f32>, usize)>,
    /// the last seq played, or flushed: nothing at or below it plays
    floor: Option<u64>,
    playing: bool,
    /// samples (a channel's) held, not counting what's left of the current packet
    held: usize,
    dropped: usize,
    underruns: usize,
}

impl CallJitter {
    pub(crate) fn new(rate: u32, channels: u8) -> CallJitter {
        CallJitter::holding(rate, channels, 0.06, 0.5)
    }

    fn holding(rate: u32, channels: u8, target: f64, most: f64) -> CallJitter {
        CallJitter {
            channels: (channels as usize).max(1),
            target: (rate as f64 * target) as usize,
            most: (rate as f64 * most) as usize,
            queue: VecDeque::new(),
            current: None,
            floor: None,
            playing: false,
            held: 0,
            dropped: 0,
            underruns: 0,
        }
    }

    fn raise(&mut self, seq: u64) {
        self.floor = Some(self.floor.map_or(seq, |f| f.max(seq)));
    }

    /// A packet's samples: false when it was dropped (old, a copy, or empty).
    pub(crate) fn put(&mut self, seq: u64, samples: Vec<f32>) -> bool {
        let copy = self.current.as_ref().is_some_and(|c| c.0 == seq) || self.queue.iter().any(|(s, _)| *s == seq);
        if samples.is_empty() || self.floor.is_some_and(|f| seq <= f) || copy {
            self.dropped += 1;
            return false;
        }
        let at = self.queue.iter().position(|(s, _)| *s > seq).unwrap_or(self.queue.len());
        self.held += samples.len() / self.channels;
        self.queue.insert(at, (seq, samples));
        // far behind: catch up
        while self.held > self.most
            && let Some((s, old)) = self.queue.pop_front()
        {
            self.held -= old.len() / self.channels;
            self.raise(s);
            self.dropped += 1;
        }
        true
    }

    /// A barge-in: what's held through `through` goes (all of it without one), and anything older still coming.
    pub(crate) fn flush(&mut self, through: Option<u64>) {
        let ch = self.channels;
        match through {
            Some(t) => {
                self.raise(t);
                if self.current.as_ref().is_some_and(|c| c.0 <= t) {
                    self.current = None;
                }
                let gone: usize = self.queue.iter().filter(|(s, _)| *s <= t).map(|(_, v)| v.len() / ch).sum();
                self.queue.retain(|(s, _)| *s > t);
                self.held -= gone;
            }
            None => {
                if let Some(last) = self.queue.back().map(|q| q.0).or(self.current.as_ref().map(|c| c.0)) {
                    self.raise(last);
                }
                self.queue.clear();
                self.current = None;
                self.held = 0;
            }
        }
        if self.current.is_none() && self.queue.is_empty() {
            self.playing = false;
        }
    }

    /// `out` filled (interleaved, its length a whole number of frames): what's due, else silence while it fills up. On
    /// the sound card's thread: nothing allocated.
    pub(crate) fn pull_into(&mut self, out: &mut [f32]) {
        let want = out.len();
        let mut written = 0;
        if !self.playing {
            if self.held < self.target || self.queue.is_empty() {
                out.fill(0.);
                return;
            }
            self.playing = true;
        }
        while written < want {
            if self.current.is_none() {
                let Some((seq, samples)) = self.queue.pop_front() else {
                    // run dry: silence, and fill up again
                    self.playing = false;
                    self.underruns += 1;
                    break;
                };
                self.held -= samples.len() / self.channels;
                self.raise(seq);
                self.current = Some((seq, samples, 0));
            }
            let Some((_, samples, at)) = self.current.as_mut() else { break };
            let n = (want - written).min(samples.len() - *at);
            out[written..written + n].copy_from_slice(&samples[*at..*at + n]);
            written += n;
            *at += n;
            if *at >= samples.len() {
                self.current = None;
            }
        }
        out[written..].fill(0.);
    }

    /// For tests: `frames` samples of each channel.
    #[cfg(test)]
    fn pull(&mut self, frames: usize) -> Vec<f32> {
        let mut out = vec![0.; frames * self.channels];
        self.pull_into(&mut out);
        out
    }
}

/// The captured time of each packet the encoder gives: from a buffer's wall clock, then 20 ms a packet, taken afresh
/// when that drifts more than 200 ms from what the buffers say (the mic stalled, the device changed).
#[derive(Debug, Default)]
pub(crate) struct MicClock {
    /// a packet's number and its time (Unix ms)
    anchor: Option<(u64, u64)>,
    /// packets timed so far
    count: u64,
}

impl MicClock {
    /// `buffer`: the wall-clock time (Unix ms) of the newest buffer's first sample; one time per packet
    pub(crate) fn times(&mut self, n: usize, buffer: u64) -> Vec<u64> {
        match self.anchor {
            Some((p, ms)) => {
                let next = ms + (self.count - p) * 20;
                if next > buffer + 200 || buffer > next + 200 {
                    self.anchor = Some((self.count, buffer));
                }
            }
            None => self.anchor = Some((self.count, buffer)),
        }
        let Some((p, ms)) = self.anchor else { return vec![] };
        let mut out = Vec::with_capacity(n);
        for _ in 0..n {
            out.push(ms + (self.count - p) * 20);
            self.count += 1;
        }
        out
    }
}

/// One Opus packet to samples (interleaved), at the stream's own rate and channels.
pub(crate) trait Decode {
    fn decode(&mut self, packet: &[u8]) -> Option<Vec<f32>>;
}

enum Heard {
    Voice(u64, Vec<u8>),
    Flush(Option<u64>),
    #[cfg(test)]
    Settle(Sender<()>),
    Stop,
}

/// Where the voices go: decoded on a thread of their own (the decoder made there), then into the jitter buffer by seq.
/// A flush goes the same way, so a packet decoding now can't land after it.
pub(crate) struct Player {
    pub jitter: Arc<Mutex<CallJitter>>,
    tx: Mutex<Sender<Heard>>,
}

impl Player {
    pub(crate) fn start(down: &Sound, decoder: impl FnOnce() -> Option<Box<dyn Decode>> + Send + 'static) -> Player {
        let jitter = Arc::new(Mutex::new(CallJitter::new(down.rate, down.channels)));
        let (tx, rx) = channel::<Heard>();
        let j = jitter.clone();
        let _ = std::thread::Builder::new().name("live-call-decode".into()).spawn(move || {
            let mut dec = decoder();
            for heard in rx {
                match heard {
                    Heard::Voice(seq, opus) => {
                        if let Some(d) = dec.as_mut()
                            && let Some(samples) = d.decode(&opus)
                        {
                            j.lock().unwrap().put(seq, samples);
                        }
                    }
                    Heard::Flush(through) => j.lock().unwrap().flush(through),
                    #[cfg(test)]
                    Heard::Settle(done) => {
                        let _ = done.send(());
                    }
                    Heard::Stop => break,
                }
            }
        });
        Player { jitter, tx: Mutex::new(tx) }
    }

    pub(crate) fn voice(&self, seq: u64, opus: Vec<u8>) {
        let _ = self.tx.lock().unwrap().send(Heard::Voice(seq, opus));
    }

    pub(crate) fn flush(&self, through: Option<u64>) {
        let _ = self.tx.lock().unwrap().send(Heard::Flush(through));
    }

    /// The call's over here: nothing more is decoded or played, and the log hears how the voices went.
    pub(crate) fn stop(&self) {
        let _ = self.tx.lock().unwrap().send(Heard::Stop);
        let mut j = self.jitter.lock().unwrap();
        if j.dropped > 0 || j.underruns > 0 {
            eprintln!("pointman-next: call voices: {} packets dropped (late, copies, a burst), ran dry {} times", j.dropped, j.underruns);
        }
        j.flush(None);
    }

    /// waits for what's decoding (tests)
    #[cfg(test)]
    fn settle(&self) {
        let (done, wait) = channel();
        let _ = self.tx.lock().unwrap().send(Heard::Settle(done));
        let _ = wait.recv_timeout(std::time::Duration::from_secs(5));
    }
}

/// A mic buffer, copied off the tap: its format, its samples (interleaved, or one channel after another), and when its
/// first sample was captured (Unix ms).
#[derive(Clone, Debug)]
pub(crate) struct Mic {
    pub rate: f64,
    pub channels: u32,
    pub interleaved: bool,
    pub frames: usize,
    pub samples: Vec<f32>,
    pub captured_ms: u64,
}

impl Mic {
    /// One channel, whatever the mic has: AVAudioConverter takes no more than two, and keeps only the first of those.
    /// With echo cancelling on (`voice`) macOS gives its own channel first and others after it (a MacBook's mic comes as
    /// 5); without, a voice may be on any, so they're averaged (VOICE-69).
    pub(crate) fn mono(mut self, voice: bool) -> Mic {
        let (n, frames) = (self.channels as usize, self.frames);
        if n > 1 {
            let (next, step) = if self.interleaved { (1, n) } else { (frames, 1) };
            let of = if voice { 1 } else { n };
            self.samples = (0..frames).map(|i| (0..of).map(|c| self.samples[i * step + c * next]).sum::<f32>() / of as f32).collect();
            self.channels = 1;
            self.interleaved = false;
        }
        self
    }
}

#[cfg(target_os = "macos")]
pub(crate) mod mac {
    use std::cell::Cell;
    use std::ptr::{NonNull, null_mut};
    use std::rc::Rc;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
    use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

    use block2::RcBlock;
    use next_board::call_room::Sound;
    use objc2::AllocAnyThread;
    use objc2::rc::Retained;
    use objc2::runtime::Bool;
    use objc2_av_foundation::{AVAuthorizationStatus, AVCaptureDevice, AVMediaTypeAudio};
    use objc2_avf_audio::{
        AVAudioBuffer, AVAudioCommonFormat, AVAudioCompressedBuffer, AVAudioConverter, AVAudioConverterInputStatus, AVAudioConverterOutputStatus,
        AVAudioEngine, AVAudioFormat, AVAudioFrameCount, AVAudioPCMBuffer, AVAudioPacketCount, AVAudioSourceNode, AVAudioTime,
    };
    use objc2_core_audio_types::{AudioBufferList, AudioStreamBasicDescription, AudioStreamPacketDescription, AudioTimeStamp, kAudioFormatOpus};
    use objc2_foundation::{NSError, NSProcessInfo};

    use super::{CallJitter, Decode, Ends, MIC_REFUSED, Mic, MicClock, Player, SoundCard};
    use crate::call_feed::MOST_OPUS;
    use crate::locks::Mutex;

    /// Opus as Core Audio describes it: `rate`, `channels`, 20 ms a packet.
    fn opus_format(rate: u32, channels: u8) -> Option<Retained<AVAudioFormat>> {
        let mut asbd = AudioStreamBasicDescription {
            mSampleRate: rate as f64,
            mFormatID: kAudioFormatOpus,
            mFormatFlags: 0,
            mBytesPerPacket: 0,
            mFramesPerPacket: rate / 50,
            mBytesPerFrame: 0,
            mChannelsPerFrame: channels as u32,
            mBitsPerChannel: 0,
            mReserved: 0,
        };
        unsafe { AVAudioFormat::initWithStreamDescription(AVAudioFormat::alloc(), NonNull::from(&mut asbd)) }
    }

    fn float_format(rate: f64, channels: u32, interleaved: bool) -> Option<Retained<AVAudioFormat>> {
        unsafe { AVAudioFormat::initWithCommonFormat_sampleRate_channels_interleaved(AVAudioFormat::alloc(), AVAudioCommonFormat::PCMFormatFloat32, rate, channels, interleaved) }
    }

    /// One Opus packet at a time to samples (32-bit float, interleaved), at the stream's own rate and channels. Used on
    /// one thread (the call's decode thread).
    pub(crate) struct OpusDecoder {
        channels: usize,
        converter: Retained<AVAudioConverter>,
        input: Retained<AVAudioCompressedBuffer>,
        output: Retained<AVAudioPCMBuffer>,
    }

    impl OpusDecoder {
        pub(crate) fn new(rate: u32, channels: u8) -> Option<OpusDecoder> {
            let opus = opus_format(rate, channels)?;
            let pcm = float_format(rate as f64, channels as u32, true)?;
            unsafe {
                let converter = AVAudioConverter::initFromFormat_toFormat(AVAudioConverter::alloc(), &opus, &pcm)?;
                // up to 120 ms a packet
                let output = AVAudioPCMBuffer::initWithPCMFormat_frameCapacity(AVAudioPCMBuffer::alloc(), &pcm, rate / 50 * 6)?;
                let input = AVAudioCompressedBuffer::initWithFormat_packetCapacity_maximumPacketSize(AVAudioCompressedBuffer::alloc(), &opus, 1, MOST_OPUS as isize);
                Some(OpusDecoder { channels: channels as usize, converter, input, output })
            }
        }
    }

    impl Decode for OpusDecoder {
        /// The packet's samples, or None when it doesn't decode.
        fn decode(&mut self, packet: &[u8]) -> Option<Vec<f32>> {
            if packet.is_empty() || packet.len() > MOST_OPUS {
                return None;
            }
            unsafe {
                let descriptions = self.input.packetDescriptions();
                if descriptions.is_null() {
                    return None;
                }
                std::ptr::copy_nonoverlapping(packet.as_ptr(), self.input.data().as_ptr() as *mut u8, packet.len());
                *descriptions = AudioStreamPacketDescription { mStartOffset: 0, mVariableFramesInPacket: 0, mDataByteSize: packet.len() as u32 };
                self.input.setPacketCount(1);
                self.input.setByteLength(packet.len() as u32);
                self.output.setFrameLength(0);
                let fed = Cell::new(false);
                let given: *mut AVAudioBuffer = Retained::as_ptr(&self.input) as *mut AVAudioBuffer;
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
                let status = self.converter.convertToBuffer_error_withInputFromBlock(&self.output, Some(&mut error), RcBlock::as_ptr(&block));
                let frames = self.output.frameLength() as usize;
                let data = self.output.floatChannelData();
                if status == AVAudioConverterOutputStatus::Error || error.is_some() || frames == 0 || data.is_null() {
                    return None;
                }
                Some(std::slice::from_raw_parts((*data).as_ptr(), frames * self.channels).to_vec())
            }
        }
    }

    /// The mic's samples to Opus packets of `up`: resampled, mixed down and encoded in one step, 20 ms a packet. Used on
    /// one thread (the mic's). What's left waits for more.
    pub(crate) struct OpusEncoder {
        input: Retained<AVAudioFormat>,
        opus: Retained<AVAudioFormat>,
        converter: Retained<AVAudioConverter>,
        channels: usize,
        interleaved: bool,
    }

    impl OpusEncoder {
        pub(crate) fn new(rate: f64, channels: u32, interleaved: bool, up: &Sound) -> Option<OpusEncoder> {
            let input = float_format(rate, channels, interleaved)?;
            let opus = opus_format(up.rate, up.channels)?;
            let converter = unsafe { AVAudioConverter::initFromFormat_toFormat(AVAudioConverter::alloc(), &input, &opus)? };
            Some(OpusEncoder { input, opus, converter, channels: channels as usize, interleaved })
        }

        /// What the samples so far make: whole packets, each one Opus packet of 20 ms.
        pub(crate) fn encode(&mut self, m: &Mic) -> Vec<Vec<u8>> {
            let mut packets = vec![];
            if m.frames == 0 || m.samples.len() < m.frames * self.channels {
                return packets;
            }
            unsafe {
                let Some(buffer) = AVAudioPCMBuffer::initWithPCMFormat_frameCapacity(AVAudioPCMBuffer::alloc(), &self.input, m.frames as AVAudioFrameCount) else {
                    return packets;
                };
                let data = buffer.floatChannelData();
                if data.is_null() {
                    return packets;
                }
                if self.interleaved {
                    std::ptr::copy_nonoverlapping(m.samples.as_ptr(), (*data).as_ptr(), m.frames * self.channels);
                } else {
                    for c in 0..self.channels {
                        std::ptr::copy_nonoverlapping(m.samples[c * m.frames..].as_ptr(), (*data.add(c)).as_ptr(), m.frames);
                    }
                }
                buffer.setFrameLength(m.frames as AVAudioFrameCount);
                let fed = Rc::new(Cell::new(false));
                let given: *mut AVAudioBuffer = Retained::as_ptr(&buffer) as *mut AVAudioBuffer;
                loop {
                    let out = AVAudioCompressedBuffer::initWithFormat_packetCapacity_maximumPacketSize(AVAudioCompressedBuffer::alloc(), &self.opus, 1, MOST_OPUS as isize);
                    let f = fed.clone();
                    let block = RcBlock::new(move |_n: AVAudioPacketCount, status: NonNull<AVAudioConverterInputStatus>| -> *mut AVAudioBuffer {
                        if f.get() {
                            *status.as_ptr() = AVAudioConverterInputStatus::NoDataNow;
                            return null_mut();
                        }
                        f.set(true);
                        *status.as_ptr() = AVAudioConverterInputStatus::HaveData;
                        given
                    });
                    let mut error = None;
                    let status = self.converter.convertToBuffer_error_withInputFromBlock(&out, Some(&mut error), RcBlock::as_ptr(&block));
                    let n = out.packetCount() as usize;
                    let descriptions = out.packetDescriptions();
                    let bytes = out.data().as_ptr() as *const u8;
                    if !descriptions.is_null() {
                        for i in 0..n {
                            let d = &*descriptions.add(i);
                            if d.mDataByteSize > 0 {
                                packets.push(std::slice::from_raw_parts(bytes.add(d.mStartOffset as usize), d.mDataByteSize as usize).to_vec());
                            }
                        }
                    }
                    if status != AVAudioConverterOutputStatus::HaveData || error.is_some() || n == 0 {
                        break;
                    }
                }
            }
            packets
        }
    }

    // ---- the sound card

    /// A step that failed, and its error's code: an AVFAudio error has no sentence of its own (VOICE-38).
    struct Failed {
        step: &'static str,
        code: isize,
    }

    impl Failed {
        fn of(step: &'static str, e: &NSError) -> Failed {
            eprintln!("pointman-next: call sound: {step} failed: {e:?}");
            Failed { step, code: e.code() }
        }

        fn words(&self) -> String {
            format!("The call's sound couldn't start: {} failed (error {}).", self.step, self.code)
        }
    }

    type VoicesBlock = RcBlock<dyn Fn(NonNull<Bool>, NonNull<AudioTimeStamp>, AVAudioFrameCount, NonNull<AudioBufferList>) -> i32>;
    type TapBlock = RcBlock<dyn Fn(NonNull<AVAudioPCMBuffer>, NonNull<AVAudioTime>)>;

    /// What every engine is built from.
    struct Ctx {
        down: Sound,
        jitter: Arc<Mutex<CallJitter>>,
        /// where the tap's buffers go: the mic's thread
        mic: Sender<Mic>,
    }

    /// One engine, started: its source node and blocks are kept while it runs.
    struct Engine {
        engine: Retained<AVAudioEngine>,
        _source: Retained<AVAudioSourceNode>,
        _voices: VoicesBlock,
        tap: Option<TapBlock>,
    }

    impl Engine {
        fn running(&self) -> bool {
            unsafe { self.engine.isRunning() }
        }

        fn stop(self) {
            unsafe {
                if self.tap.is_some() {
                    self.engine.inputNode().removeTapOnBus(0);
                }
                self.engine.stop();
            }
        }
    }

    /// The source node's render block: the sound card calls it on its own thread, and it pulls from the jitter buffer
    /// (mono, or interleaved: one buffer either way).
    fn voices_block(jitter: Arc<Mutex<CallJitter>>, channels: usize) -> VoicesBlock {
        RcBlock::new(move |_silence: NonNull<Bool>, _at: NonNull<AudioTimeStamp>, frames: AVAudioFrameCount, list: NonNull<AudioBufferList>| -> i32 {
            unsafe {
                let list = list.as_ptr();
                if (*list).mNumberBuffers == 0 {
                    return 0;
                }
                let buffer = &(*list).mBuffers[0];
                let out = buffer.mData as *mut f32;
                if out.is_null() {
                    return 0;
                }
                let n = (frames as usize * channels).min(buffer.mDataByteSize as usize / 4);
                jitter.lock().unwrap().pull_into(std::slice::from_raw_parts_mut(out, n));
            }
            0
        })
    }

    /// A tap buffer copied, with when its first sample was captured: the buffer's host time against now, on the wall
    /// clock.
    fn copied(buffer: &AVAudioPCMBuffer, when: &AVAudioTime) -> Option<Mic> {
        unsafe {
            let format = buffer.format();
            let (rate, channels, interleaved) = (format.sampleRate(), format.channelCount(), format.isInterleaved());
            let frames = buffer.frameLength() as usize;
            let data = buffer.floatChannelData();
            if data.is_null() || frames == 0 || channels == 0 || rate <= 0. {
                return None;
            }
            let ch = channels as usize;
            let mut samples = Vec::with_capacity(frames * ch);
            if interleaved {
                samples.extend_from_slice(std::slice::from_raw_parts((*data).as_ptr(), frames * ch));
            } else {
                for c in 0..ch {
                    samples.extend_from_slice(std::slice::from_raw_parts((*data.add(c)).as_ptr(), frames));
                }
            }
            let lag = if when.isHostTimeValid() { (NSProcessInfo::processInfo().systemUptime() - AVAudioTime::secondsForHostTime(when.hostTime())).max(0.) } else { 0. };
            let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0., |d| d.as_secs_f64());
            Some(Mic { rate, channels, interleaved, frames, samples, captured_ms: ((now - lag) * 1000.).max(0.) as u64 })
        }
    }

    fn tap_block(mic: Sender<Mic>, voice: bool) -> TapBlock {
        RcBlock::new(move |buffer: NonNull<AVAudioPCMBuffer>, when: NonNull<AVAudioTime>| {
            if let Some(m) = unsafe { copied(buffer.as_ref(), when.as_ref()) } {
                let _ = mic.send(m.mono(voice));
            }
        })
    }

    /// One engine built and started: echo cancelling on its input (`voice`), the voices from the jitter buffer, the mic
    /// tapped as the input gives it (`mic`). Which step failed, and how, when it won't.
    fn attempt(ctx: &Ctx, voice: bool, mic: bool) -> Result<Engine, Failed> {
        unsafe {
            let engine = AVAudioEngine::new();
            if voice {
                // echo cancelling, on both ends
                engine.inputNode().setVoiceProcessingEnabled_error(true).map_err(|e| Failed::of("echo cancelling", &e))?;
            }
            let ch = ctx.down.channels as u32;
            let Some(format) = float_format(ctx.down.rate as f64, ch, ch > 1) else { return Err(Failed { step: "the speaker", code: 0 }) };
            let voices = voices_block(ctx.jitter.clone(), ch as usize);
            let source = AVAudioSourceNode::initWithFormat_renderBlock(AVAudioSourceNode::alloc(), &format, RcBlock::as_ptr(&voices));
            engine.attachNode(&source);
            let mixer = engine.mainMixerNode();
            engine.connect_to_format(&source, &mixer, Some(&*format));
            let tap = if mic {
                let input = engine.inputNode();
                let f = input.outputFormatForBus(0);
                if f.sampleRate() <= 0. {
                    return Err(Failed { step: "the microphone", code: 0 });
                }
                let tap = tap_block(ctx.mic.clone(), voice);
                input.installTapOnBus_bufferSize_format_block(0, (f.sampleRate() / 50.) as AVAudioFrameCount, Some(&*f), RcBlock::as_ptr(&tap));
                Some(tap)
            } else {
                None
            };
            engine.prepare();
            if let Err(e) = engine.startAndReturnError() {
                if tap.is_some() {
                    engine.inputNode().removeTapOnBus(0);
                }
                engine.stop();
                return Err(Failed::of("the sound engine", &e));
            }
            Ok(Engine { engine, _source: source, _voices: voices, tap })
        }
    }

    /// The engine started with echo cancelling when there's a mic, else once more without it (VEL-106), and what the
    /// call says of it then. None, said why, when neither starts. `again`: built again after a device change.
    fn start(ctx: &Ctx, mic: bool, again: bool, said: &dyn Fn(Option<String>)) -> Option<Engine> {
        let refused = (!mic).then(|| MIC_REFUSED.to_string());
        let failed = |f: &Failed| {
            if again {
                format!("The call's sound stopped when the audio device changed: {} failed (error {}).", f.step, f.code)
            } else {
                f.words()
            }
        };
        match attempt(ctx, mic, mic) {
            Ok(e) => {
                said(refused);
                Some(e)
            }
            Err(f) if mic => match attempt(ctx, false, true) {
                Ok(e) => {
                    said(Some(format!("Echo cancelling is off: this microphone and speaker wouldn't start with it (error {}).", f.code)));
                    Some(e)
                }
                Err(g) => {
                    said(Some(failed(&g)));
                    None
                }
            },
            Err(f) => {
                said(Some(failed(&f)));
                None
            }
        }
    }

    /// Whether this app may use the microphone: asked now if it hasn't been (the person answers on screen).
    fn mic_allowed() -> bool {
        unsafe {
            let Some(audio) = AVMediaTypeAudio else { return false };
            match AVCaptureDevice::authorizationStatusForMediaType(audio) {
                AVAuthorizationStatus::Authorized => true,
                AVAuthorizationStatus::NotDetermined => {
                    let (tx, rx) = channel();
                    let block = RcBlock::new(move |granted: Bool| {
                        let _ = tx.send(granted.as_bool());
                    });
                    AVCaptureDevice::requestAccessForMediaType_completionHandler(audio, &block);
                    rx.recv_timeout(Duration::from_secs(300)).unwrap_or(false)
                }
                _ => false,
            }
        }
    }

    /// The engine's thread: asks for the mic, starts, and builds it again when the device changes under it (the engine
    /// stops itself then: AVAudioEngine.h), until the card stops.
    fn run(ctx: Ctx, said: Arc<dyn Fn(Option<String>) + Send + Sync>, stop: Receiver<()>) {
        let mic = mic_allowed();
        if !matches!(stop.try_recv(), Err(std::sync::mpsc::TryRecvError::Empty)) {
            return;
        }
        let mut engine = start(&ctx, mic, false, &*said);
        // a build after a device change that didn't start: tried again every 2 s
        let mut retry_at: Option<Instant> = None;
        while let Err(RecvTimeoutError::Timeout) = stop.recv_timeout(Duration::from_millis(250)) {
            let stopped_itself = engine.as_ref().is_some_and(|e| !e.running());
            if stopped_itself || retry_at.is_some_and(|t| Instant::now() >= t) {
                if let Some(e) = engine.take() {
                    e.stop();
                }
                engine = start(&ctx, mic, true, &*said);
                retry_at = engine.is_none().then(|| Instant::now() + Duration::from_secs(2));
            }
        }
        if let Some(e) = engine {
            e.stop();
        }
    }

    /// The mic's thread: each buffer encoded (an encoder made again when the input's format changes), each packet timed,
    /// and sent unless muted.
    fn mics(rx: Receiver<Mic>, up: Sound, muted: Arc<AtomicBool>, ends: Ends) {
        let mut work: Option<((u64, u32, bool), OpusEncoder)> = None;
        let mut clock = MicClock::default();
        let mut frames = 0;
        for m in rx {
            let format = (m.rate.to_bits(), m.channels, m.interleaved);
            if work.as_ref().is_none_or(|(f, _)| *f != format) {
                work = OpusEncoder::new(m.rate, m.channels, m.interleaved, &up).map(|e| (format, e));
                if work.is_none() {
                    (ends.said)(Some(format!("The call can't use this microphone's sound ({} Hz). Try another microphone.", m.rate)));
                }
            }
            let Some((_, encoder)) = work.as_mut() else { continue };
            let packets = encoder.encode(&m);
            let times = clock.times(packets.len(), m.captured_ms);
            // how big the tap's buffers come, and so how many packets go up at once (AVAudioNode.h allows 100 to 400 ms)
            if m.frames != frames {
                frames = m.frames;
                let ms = (m.frames as f64 / m.rate * 1000.).round();
                eprintln!("pointman-next: call mic {}-frame buffers ({ms} ms) at {} Hz: {} packets went up together", m.frames, m.rate, packets.len());
            }
            if muted.load(Ordering::Relaxed) {
                continue;
            }
            for (packet, at) in packets.into_iter().zip(times) {
                (ends.mic)(packet, at);
            }
        }
    }

    /// AVAudioEngine's sound card.
    struct Card {
        player: Player,
        muted: Arc<AtomicBool>,
        /// the engine's thread runs while this is here
        engine: Mutex<Option<Sender<()>>>,
    }

    impl SoundCard for Card {
        fn voice(&self, seq: u64, opus: Vec<u8>) {
            self.player.voice(seq, opus);
        }
        fn flush(&self, through: Option<u64>) {
            self.player.flush(through);
        }
        fn set_muted(&self, on: bool) {
            self.muted.store(on, Ordering::Relaxed);
        }
        fn stop(&self) {
            self.player.stop();
            self.engine.lock().unwrap().take();
        }
    }

    pub(super) fn card(down: &Sound, up: &Sound, ends: Ends) -> Arc<dyn SoundCard> {
        let (rate, channels) = (down.rate, down.channels);
        let player = Player::start(down, move || OpusDecoder::new(rate, channels).map(|d| Box::new(d) as Box<dyn Decode>));
        let muted = Arc::new(AtomicBool::new(false));
        let (mic_tx, mic_rx) = channel::<Mic>();
        let (up2, m, mic_ends) = (up.clone(), muted.clone(), Ends { mic: ends.mic.clone(), said: ends.said.clone() });
        let _ = std::thread::Builder::new().name("live-call-mic".into()).spawn(move || mics(mic_rx, up2, m, mic_ends));
        let (stop_tx, stop_rx) = channel::<()>();
        let ctx = Ctx { down: down.clone(), jitter: player.jitter.clone(), mic: mic_tx };
        let said = ends.said.clone();
        if let Err(e) = std::thread::Builder::new().name("live-call-sound".into()).spawn(move || run(ctx, said, stop_rx)) {
            (ends.said)(Some(format!("The call's sound couldn't start: {e}")));
        }
        Arc::new(Card { player, muted, engine: Mutex::new(Some(stop_tx)) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn samples(seq: usize) -> Vec<f32> {
        (0..20).map(|i| (seq * 100 + i) as f32).collect()
    }

    fn silence(n: usize) -> Vec<f32> {
        vec![0.; n]
    }

    fn cat(parts: &[&[f32]]) -> Vec<f32> {
        parts.concat()
    }

    /// 20 samples a packet at 1000 Hz: 60 held before it plays
    #[test]
    fn the_jitter_buffer_holds_sixty_milliseconds() {
        let mut j = CallJitter::new(1000, 1);
        assert_eq!(j.target, 60);
        assert!(j.put(0, samples(0)));
        assert!(j.put(1, samples(1)));
        assert_eq!(j.pull(20), silence(20), "40 ms held: silence yet");
        assert!(!j.playing);
        assert!(j.put(3, samples(3)), "out of order");
        assert!(j.put(2, samples(2)));
        assert!(!j.put(2, samples(9)), "a copy");
        assert_eq!(j.pull(30), cat(&[&samples(0), &samples(1)[..10]]), "80 ms held: it plays, in order");
        assert!(j.playing);
        assert!(!j.put(0, samples(0)), "at or below what played");
        assert_eq!(j.pull(50), cat(&[&samples(1)[10..], &samples(2), &samples(3)]));
        assert_eq!(j.pull(10), silence(10), "run dry: silence");
        assert!(!j.playing);
        assert_eq!(j.underruns, 1);
        j.put(4, samples(4));
        assert_eq!(j.pull(20), silence(20), "filling up again");
        j.put(5, samples(5));
        j.put(6, samples(6));
        assert_eq!(j.pull(20), samples(4));
        assert_eq!(j.pull(60), cat(&[&samples(5), &samples(6), &silence(20)]));
        assert_eq!(j.underruns, 2);
    }

    /// A barge-in: what's held through `through` goes, the one playing too, and anything older still coming
    #[test]
    fn a_flush_drops_whats_held_through_its_seq() {
        let mut j = CallJitter::new(1000, 1);
        for seq in 0..6 {
            j.put(seq as u64, samples(seq));
        }
        assert_eq!(j.pull(10), samples(0)[..10].to_vec());
        j.flush(Some(3));
        assert_eq!(j.floor, Some(3));
        assert!(!j.put(2, samples(2)), "older, still arriving: dropped");
        assert_eq!(j.held, 40, "4 and 5 were sent after it");
        assert_eq!(j.pull(40), cat(&[&samples(4), &samples(5)]), "the rest of 0 went with it");
        for seq in 6..9 {
            j.put(seq as u64, samples(seq));
        }
        j.flush(None);
        assert_eq!(j.held, 0, "no `through`: everything held");
        assert!(!j.playing);
        assert_eq!(j.pull(20), silence(20));
        assert!(!j.put(8, samples(8)), "nothing it held comes back");
        assert!(j.put(9, samples(9)));
    }

    /// More than half a second held (a burst after a stall): the oldest go, so it catches up
    #[test]
    fn a_burst_past_half_a_second_drops_the_oldest() {
        let mut j = CallJitter::new(1000, 2);
        for seq in 0..30u64 {
            j.put(seq, vec![seq as f32; 40]);
        }
        assert_eq!(j.held, 500);
        assert_eq!(j.dropped, 5);
        assert_eq!(j.floor, Some(4));
        assert_eq!(j.pull(20).first(), Some(&5.), "the oldest left plays first");
    }

    /// Each packet's captured time: the buffer's clock, then 20 ms a packet, taken afresh when that's 200 ms out
    #[test]
    fn the_mics_clock() {
        let mut clock = MicClock::default();
        assert_eq!(clock.times(2, 1000), [1000, 1020]);
        assert_eq!(clock.times(1, 1045), [1040], "a little behind the buffers is the encoder's delay");
        assert_eq!(clock.times(0, 1060), Vec::<u64>::new());
        assert_eq!(clock.times(2, 5000), [5000, 5020], "a stall: taken afresh");
        assert_eq!(clock.count, 5);
    }

    /// A packet's first byte, 20 times: a decoder for the player's test
    struct Bytes;

    impl Decode for Bytes {
        fn decode(&mut self, packet: &[u8]) -> Option<Vec<f32>> {
            (!packet.is_empty()).then(|| vec![packet[0] as f32; 20])
        }
    }

    #[test]
    fn the_player_decodes_in_turn_and_a_flush_lands_after_what_came_before_it() {
        let player = Player::start(&Sound { codec: "opus".into(), rate: 1000, channels: 1 }, || Some(Box::new(Bytes) as Box<dyn Decode>));
        for seq in 0..6u64 {
            player.voice(seq, vec![seq as u8]);
        }
        player.flush(Some(3));
        player.voice(2, vec![2]);
        player.voice(6, vec![6]);
        player.voice(7, vec![]);
        player.settle();
        let mut j = player.jitter.lock().unwrap();
        assert_eq!((j.held, j.floor), (60, Some(3)), "4, 5 and 6 held; 2 came after the flush and older");
        assert_eq!(j.pull(20), vec![4.; 20]);
        drop(j);
        player.stop();
        assert_eq!(player.jitter.lock().unwrap().held, 0, "stopped: nothing held");
    }

    #[cfg(target_os = "macos")]
    mod opus {
        use super::super::mac::{OpusDecoder, OpusEncoder};
        use super::*;
        use crate::call_feed::MOST_OPUS;

        /// 20 ms of a 440 Hz tone at 48 kHz, mono, from sample `from`, as a mic gives it
        fn tone(from: usize, frames: usize) -> Mic {
            let samples = (from..from + frames).map(|i| (i as f32 * std::f32::consts::TAU * 440. / 48000.).sin() * 0.5).collect();
            Mic { rate: 48000., channels: 1, interleaved: false, frames, samples, captured_ms: 0 }
        }

        fn opus(rate: u32) -> Sound {
            Sound { codec: "opus".into(), rate, channels: 1 }
        }

        fn loudest(decoded: &[Vec<f32>]) -> f32 {
            decoded.iter().rev().take(10).flatten().fold(0f32, |m, s| m.max(s.abs()))
        }

        /// A tone encoded at each rate a call can want, 20 ms a packet, and decoded back (AVAudioConverter needs no
        /// microphone)
        #[test]
        fn opus_both_ways_at_every_rate() {
            for rate in [8000, 12000, 16000, 24000, 48000] {
                let mut encoder = OpusEncoder::new(48000., 1, false, &opus(rate)).unwrap_or_else(|| panic!("{rate}: an encoder"));
                let mut packets = vec![];
                for chunk in 0..50 {
                    packets.extend(encoder.encode(&tone(chunk * 960, 960)));
                }
                assert!((45..=50).contains(&packets.len()), "{rate}: about 50 packets a second, not {}", packets.len());
                assert!(packets.iter().all(|p| !p.is_empty() && p.len() <= MOST_OPUS), "{rate}");
                let mut decoder = OpusDecoder::new(rate, 1).unwrap_or_else(|| panic!("{rate}: a decoder"));
                let decoded: Vec<Vec<f32>> = packets.iter().filter_map(|p| decoder.decode(p)).collect();
                assert_eq!(decoded.len(), packets.len(), "{rate}: each one decodes");
                assert!(decoded.iter().skip(1).all(|d| d.len() == rate as usize / 50), "{rate}: 20 ms each, {:?}", decoded.iter().take(3).map(Vec::len).collect::<Vec<_>>());
                assert!(loudest(&decoded) > 0.05, "{rate}: the tone comes back");
            }
            // the echo's case (cairn, 17032 [21174]): mic packets made at 16 kHz, decoded at the voices' 24 kHz
            let mut at16 = OpusEncoder::new(48000., 1, false, &opus(16000)).unwrap();
            let packets: Vec<Vec<u8>> = (0..50).flat_map(|chunk| at16.encode(&tone(chunk * 960, 960))).collect();
            let mut at24 = OpusDecoder::new(24000, 1).unwrap();
            let heard: Vec<Vec<f32>> = packets.iter().filter_map(|p| at24.decode(p)).collect();
            assert_eq!(heard.len(), packets.len(), "16 kHz packets decode at 24 kHz");
            assert!(heard.iter().skip(1).all(|d| d.len() == 480), "20 ms each at 24 kHz");
            assert!(loudest(&heard) > 0.05, "the tone comes back");

            // call.md's packet: a fresh decoder holds back the start of its first (Opus's pre-skip), then 20 ms each
            let mut decoder = OpusDecoder::new(48000, 1).unwrap();
            let first = decoder.decode(&[0xfc, 0xff, 0xfe]).map(|s| s.len());
            assert!(first.is_some_and(|n| n > 0 && n <= 960), "the doc's packet decodes: {first:?}");
            assert_eq!(decoder.decode(&[0xfc, 0xff, 0xfe]).map(|s| s.len()), Some(960), "a 20 ms frame");
            assert_eq!(decoder.decode(&[]), None, "nothing isn't a packet");
        }

        /// Every mic, whatever its rate and channels (VOICE-69): the echo cancelled first channel goes up, and without
        /// echo cancelling a voice on any one channel does
        #[test]
        fn every_mic_goes_up() {
            for rate in [8000., 11025., 16000., 22050., 24000., 32000., 44100., 48000., 96000., 192000.] {
                for channels in [1, 2, 3, 4, 5, 6, 9, 16] {
                    for (voice, on, interleaved) in [(true, 0, false), (false, 0, false), (false, channels - 1, false), (false, channels - 1, true)] {
                        let what = format!("{rate} Hz, channel {on} of {channels}, echo cancelling {voice}, interleaved {interleaved}");
                        let frames = rate as usize / 10;
                        let mut encoder = None;
                        let mut packets = vec![];
                        for chunk in 0..5 {
                            let mut samples = vec![0.; frames * channels];
                            for i in 0..frames {
                                let at = if interleaved { i * channels + on } else { on * frames + i };
                                samples[at] = ((chunk * frames + i) as f32 * std::f32::consts::TAU * 440. / rate as f32).sin() * 0.5;
                            }
                            let m = Mic { rate, channels: channels as u32, interleaved, frames, samples, captured_ms: 0 }.mono(voice);
                            let e = encoder.get_or_insert_with(|| OpusEncoder::new(m.rate, m.channels, m.interleaved, &opus(16000)).unwrap_or_else(|| panic!("{what}: an encoder")));
                            packets.extend(e.encode(&m));
                        }
                        assert!((20..=25).contains(&packets.len()), "{what}: half a second, {} packets", packets.len());
                        let mut decoder = OpusDecoder::new(16000, 1).unwrap();
                        let decoded: Vec<Vec<f32>> = packets.iter().filter_map(|p| decoder.decode(p)).collect();
                        let least = if voice { 0.3 } else { 0.3 / channels as f32 };
                        assert!(loudest(&decoded) > least, "{what}: heard at {}", loudest(&decoded));
                    }
                }
            }
        }

        /// A stereo mic, interleaved, mixed down to the call's mono
        #[test]
        fn a_stereo_mic_goes_up_as_the_calls_mono() {
            let mut encoder = OpusEncoder::new(48000., 2, true, &opus(16000)).unwrap();
            let mut packets = vec![];
            for chunk in 0..50 {
                let mono = tone(chunk * 960, 960);
                let samples = mono.samples.iter().flat_map(|s| [*s, *s]).collect();
                packets.extend(encoder.encode(&Mic { channels: 2, interleaved: true, samples, ..mono }));
            }
            assert!((45..=50).contains(&packets.len()), "{}", packets.len());
            let mut decoder = OpusDecoder::new(16000, 1).unwrap();
            let decoded: Vec<Vec<f32>> = packets.iter().filter_map(|p| decoder.decode(p)).collect();
            assert!(loudest(&decoded) > 0.05);
        }
    }
}
