import AVFoundation
import CoreMedia
import CryptoKit
import Foundation

// Sound in a video pane (docs/dev/video.md, "Sound"; James, #extensions "Cam" 11576 [11837]): AAC from the
// node on the pictures' key and paths, told apart by its nonce's direction (2), played about 150 ms behind
// what comes in so a late frame still plays in its place, and a clock of what's being heard, which the
// pictures show by (Panes/PaneVideo.swift). Shared with the Mac.

/// What the extension said its sound is (`opened`'s `video.audio`): AAC-LC in ADTS.
struct AudioInfo: Equatable {
    let codec: String
    let rate: Int
    let channels: Int

    init(codec: String = "aac", rate: Int, channels: Int) {
        self.codec = codec
        self.rate = rate
        self.channels = channels
    }

    /// nil for none, or for one this app can't play
    init?(_ video: [String: Any]?) {
        guard let a = video?["audio"] as? [String: Any], (a["codec"] as? String ?? "aac") == "aac",
              let rate = (a["rate"] as? NSNumber)?.intValue, (8000...96000).contains(rate),
              let channels = (a["channels"] as? NSNumber)?.intValue, (1...2).contains(channels) else { return nil }
        self.init(rate: rate, channels: channels)
    }
}

/// A sound frame on the wire (docs/dev/video.md, "Sound"): the nonce (a big-endian u32 2, then its own seq as a
/// big-endian u64) ‖ ciphertext ‖ tag under the pane's key. Inside: when its first sample was captured (Unix ms),
/// the seq again, then whole ADTS frames.
enum SoundFrame {
    static let fromNode: UInt32 = 2
    static let headerSize = 8 + 8

    struct Opened: Equatable, Sendable {
        let capturedMs: UInt64
        let seq: UInt64
        let adts: Data
    }

    static func open(_ wire: Data, key: SymmetricKey) throws -> Opened {
        guard let (direction, seq) = VideoFrame.place(wire), direction == fromNode, wire.count >= 12 + headerSize + 16
        else { throw VideoFrame.Unreadable() }
        let plain = try ChaChaPoly.open(try ChaChaPoly.SealedBox(combined: wire), using: key)
        guard plain.count > headerSize, VideoFrame.number(plain, at: 8, 8) == seq else { throw VideoFrame.Unreadable() }
        return Opened(capturedMs: VideoFrame.number(plain, at: 0, 8), seq: seq, adts: Data(plain.dropFirst(headerSize)))
    }

    /// The node's side, for tests and stand-ins.
    static func seal(_ frame: Opened, key: SymmetricKey) throws -> Data {
        var plain = Data()
        withUnsafeBytes(of: frame.capturedMs.bigEndian) { plain.append(contentsOf: $0) }
        withUnsafeBytes(of: frame.seq.bigEndian) { plain.append(contentsOf: $0) }
        plain.append(frame.adts)
        return try ChaChaPoly.seal(plain, using: key, nonce: try TermCipher.nonce(direction: fromNode, seq: frame.seq)).combined
    }
}

/// ADTS (ISO/IEC 14496-3, 1.A.2): AAC frames, each with a 7-byte header (9 with a CRC) that says its length.
enum ADTS {
    static let rates = [96000, 88200, 64000, 48000, 44100, 32000, 24000, 22050, 16000, 12000, 11025, 8000, 7350]

    struct Header: Equatable {
        /// the audio object type less 1 (1: AAC-LC)
        let profile: Int
        let rateIndex: Int
        let channels: Int
        /// the whole frame's, header included
        let length: Int
        let headerLength: Int

        var rate: Int { ADTS.rates.indices.contains(rateIndex) ? ADTS.rates[rateIndex] : 0 }
    }

    static func header(_ d: Data, at i: Int) -> Header? {
        let b = [UInt8](d.dropFirst(i).prefix(7))
        guard b.count == 7, b[0] == 0xFF, b[1] & 0xF6 == 0xF0 else { return nil }      // the sync word, layer 0
        let length = Int(b[3] & 0x03) << 11 | Int(b[4]) << 3 | Int(b[5]) >> 5
        let headerLength = b[1] & 0x01 == 1 ? 7 : 9
        guard length > headerLength else { return nil }
        return Header(profile: Int(b[2] >> 6), rateIndex: Int(b[2] >> 2 & 0x0F),
                      channels: Int(b[2] & 0x01) << 2 | Int(b[3] >> 6), length: length, headerLength: headerLength)
    }

    /// Each frame's header and its raw AAC; nil unless it's whole frames, one after another.
    static func packets(_ d: Data) -> [(header: Header, payload: Data)]? {
        var out: [(Header, Data)] = []
        var i = 0
        while i < d.count {
            guard let h = header(d, at: i), i + h.length <= d.count else { return nil }
            let start = d.startIndex + i
            out.append((h, Data(d[start + h.headerLength..<start + h.length])))
            i += h.length
        }
        return out.isEmpty ? nil : out
    }

    /// The decoder's AudioSpecificConfig: object type (5 bits), rate index (4), channels (4), then 3 zero bits.
    static func config(_ h: Header) -> Data {
        let value = UInt16(h.profile + 1) << 11 | UInt16(h.rateIndex) << 7 | UInt16(h.channels) << 3
        return Data([UInt8(value >> 8), UInt8(value & 0xFF)])
    }
}

/// ADTS AAC to PCM (32-bit float, not interleaved, at the sound's own rate and channels).
final class SoundDecoder {
    let pcm: AVAudioFormat
    private let converter: AVAudioConverter
    private let aac: AVAudioFormat

    init?(_ first: ADTS.Header) {
        guard first.rate > 0, (1...2).contains(first.channels) else { return nil }
        var asbd = AudioStreamBasicDescription(mSampleRate: Double(first.rate), mFormatID: kAudioFormatMPEG4AAC,
                                               mFormatFlags: AudioFormatFlags(first.profile + 1), mBytesPerPacket: 0,
                                               mFramesPerPacket: 1024, mBytesPerFrame: 0, mChannelsPerFrame: UInt32(first.channels),
                                               mBitsPerChannel: 0, mReserved: 0)
        let cookie = ADTS.config(first)
        var described: CMAudioFormatDescription?
        let made = cookie.withUnsafeBytes { raw in
            CMAudioFormatDescriptionCreate(allocator: nil, asbd: &asbd, layoutSize: 0, layout: nil, magicCookieSize: cookie.count,
                                           magicCookie: raw.baseAddress, extensions: nil, formatDescriptionOut: &described)
        }
        guard made == noErr, let described,
              let pcm = AVAudioFormat(commonFormat: .pcmFormatFloat32, sampleRate: Double(first.rate),
                                      channels: AVAudioChannelCount(first.channels), interleaved: false) else { return nil }
        let aac = AVAudioFormat(cmAudioFormatDescription: described)
        guard let converter = AVAudioConverter(from: aac, to: pcm) else { return nil }
        self.aac = aac
        self.pcm = pcm
        self.converter = converter
    }

    /// The frames' samples, or nil when they don't decode.
    func decode(_ packets: [(header: ADTS.Header, payload: Data)]) -> AVAudioPCMBuffer? {
        let size = packets.map(\.payload.count).max() ?? 0
        let input = AVAudioCompressedBuffer(format: aac, packetCapacity: AVAudioPacketCount(packets.count), maximumPacketSize: size)
        var offset = 0
        for (i, p) in packets.enumerated() {
            p.payload.withUnsafeBytes { input.data.advanced(by: offset).copyMemory(from: $0.baseAddress!, byteCount: p.payload.count) }
            input.packetDescriptions?[i] = AudioStreamPacketDescription(mStartOffset: Int64(offset), mVariableFramesInPacket: 0,
                                                                         mDataByteSize: UInt32(p.payload.count))
            offset += p.payload.count
        }
        input.packetCount = AVAudioPacketCount(packets.count)
        input.byteLength = UInt32(offset)
        guard let out = AVAudioPCMBuffer(pcmFormat: pcm, frameCapacity: AVAudioFrameCount(1024 * packets.count)) else { return nil }
        var fed = false
        var error: NSError?
        let status = converter.convert(to: out, error: &error) { _, given in
            if fed { given.pointee = .noDataNow; return nil }
            fed = true
            given.pointee = .haveData
            return input
        }
        guard status != .error, error == nil, out.frameLength > 0 else { return nil }
        return out
    }
}

/// Where a pane's sound goes: played, or a test's fake. `take` is called off the main thread, in seq order.
protocol SoundOutput: AnyObject, Sendable {
    func take(_ frame: SoundFrame.Opened)
    /// the captured time (Unix ms) of what's being heard now; nil while nothing plays (filling the buffer, run dry)
    var clock: UInt64? { get }
    func stop()
}

/// What's scheduled to play, as a clock: from which sample on, what captured moment, for how long.
struct SoundClock {
    struct Segment: Equatable {
        let start: Int64
        let capturedMs: UInt64
        let frames: Int64
    }

    let rate: Double
    private(set) var segments: [Segment] = []

    init(rate: Double) { self.rate = rate }

    /// where the last one ends: the next goes there
    var end: Int64? { segments.last.map { $0.start + $0.frames } }

    mutating func add(_ s: Segment) {
        segments.append(s)
        if segments.count > 64 { segments.removeFirst(segments.count - 64) }
    }

    mutating func reset() { segments = [] }

    /// The captured time being heard at `sample`, nil in a gap or past the end.
    func captured(at sample: Int64) -> UInt64? {
        guard let s = segments.last(where: { $0.start <= sample }), sample < s.start + s.frames else { return nil }
        return s.capturedMs + UInt64(Double(sample - s.start) / rate * 1000)
    }
}

/// A pane's sound, played (AVAudioEngine): decoded on its own queue, held until `jitter` of it has come, then
/// scheduled one after another, so a frame that came late still plays in its place. Run dry, it fills up again;
/// more than `most` ahead of what's heard (a burst after a stall), what comes is dropped until it catches up.
/// The engine is touched only on that queue: it notes where playing has got every 20 ms, and the clock other
/// threads read goes from that note.
final class SoundPlayer: SoundOutput, @unchecked Sendable {
    static var jitter: Double = 0.15
    static var most: Double = 0.5
    /// the engine's output volume (keys-smoke plays at 0: its clock runs, nothing's heard)
    static var volume: Float = 1

    private let queue = DispatchQueue(label: "ai.aurelio.messageboard.sound", qos: .userInitiated)
    private let engine = AVAudioEngine()
    private let player = AVAudioPlayerNode()
    private let lock = NSLock()
    private var decoder: SoundDecoder?
    private var clockMap: SoundClock?
    private var filling: [(capturedMs: UInt64, buffer: AVAudioPCMBuffer)] = []
    private var stopped = false
    /// where playing had got, and when (system uptime): noted on the queue, read by `clock` (under the lock)
    private var heard: (sample: Int64, at: TimeInterval)?
    private var noting: DispatchSourceTimer?

    func take(_ frame: SoundFrame.Opened) {
        queue.async { [self] in
            guard !lock.withLock({ stopped }), let packets = ADTS.packets(frame.adts) else { return }
            if decoder == nil {
                guard let made = SoundDecoder(packets[0].header) else { return }
                decoder = made
                engine.attach(player)
                engine.connect(player, to: engine.mainMixerNode, format: made.pcm)
                lock.withLock { clockMap = SoundClock(rate: made.pcm.sampleRate) }
            }
            guard let decoder, let buffer = decoder.decode(packets) else { return }
            play(buffer, capturedMs: frame.capturedMs, rate: decoder.pcm.sampleRate)
        }
    }

    /// on the queue
    private func play(_ buffer: AVAudioPCMBuffer, capturedMs: UInt64, rate: Double) {
        let now = sample()
        let end = lock.withLock { clockMap?.end }
        if let now, engine.isRunning, let end, end >= now {
            guard Double(end - now) / rate < Self.most else { return }           // far ahead: dropped, to catch up
            schedule(buffer, at: end, capturedMs: capturedMs)
            return
        }
        // not started, or run dry: fill up again first
        filling.append((capturedMs, buffer))
        let held = filling.reduce(0.0) { $0 + Double($1.buffer.frameLength) / rate }
        guard held >= Self.jitter else { return }
        if !engine.isRunning {
            #if os(iOS)
            try? AVAudioSession.sharedInstance().setActive(true)
            #endif
            engine.mainMixerNode.outputVolume = Self.volume
            do { try engine.start() } catch { filling = []; return }
            player.play()
            note()
        }
        var at = (sample() ?? 0) + Int64(rate * 0.02)
        lock.withLock { clockMap?.reset() }
        for f in filling {
            schedule(f.buffer, at: at, capturedMs: f.capturedMs)
            at += Int64(f.buffer.frameLength)
        }
        filling = []
    }

    private func schedule(_ buffer: AVAudioPCMBuffer, at start: Int64, capturedMs: UInt64) {
        player.scheduleBuffer(buffer, at: AVAudioTime(sampleTime: start, atRate: buffer.format.sampleRate), options: [])
        lock.withLock { clockMap?.add(.init(start: start, capturedMs: capturedMs, frames: Int64(buffer.frameLength))) }
    }

    /// Notes where playing has got every 20 ms, on the queue.
    private func note() {
        guard noting == nil else { return }
        let timer = DispatchSource.makeTimerSource(queue: queue)
        timer.schedule(deadline: .now(), repeating: .milliseconds(20))
        timer.setEventHandler { [weak self] in
            guard let self else { return }
            let now = self.sample()
            self.lock.withLock { self.heard = now.map { ($0, ProcessInfo.processInfo.systemUptime) } }
        }
        timer.resume()
        noting = timer
    }

    /// the player's sample now, while it plays (on the queue)
    private func sample() -> Int64? {
        guard let rendered = player.lastRenderTime, rendered.isSampleTimeValid,
              let time = player.playerTime(forNodeTime: rendered) else { return nil }
        return time.sampleTime
    }

    /// From the last note, carried on to now: nil while nothing plays, or the note's stale (the engine stopped).
    var clock: UInt64? {
        lock.withLock {
            guard let heard, let map = clockMap else { return nil }
            let since = ProcessInfo.processInfo.systemUptime - heard.at
            guard since < 0.2 else { return nil }
            return map.captured(at: heard.sample + Int64(since * map.rate))
        }
    }

    func stop() {
        lock.withLock { stopped = true; heard = nil }
        queue.async { [self] in
            noting?.cancel()
            noting = nil
            player.stop()
            engine.stop()
            filling = []
        }
    }
}

/// The pictures that came before their moment in the sound: held, in captured order (a few, at most), and each
/// shown when the sound's clock reaches it. With no clock (no sound, or it's filling up), the newest shows.
struct PicturesOnClock {
    static let most = 8

    private(set) var held: [(shown: VideoFrame.Opened.Shown, image: CGImage)] = []

    mutating func add(_ shown: VideoFrame.Opened.Shown, _ image: CGImage) {
        held.append((shown, image))
        held.sort { $0.shown.capturedMs < $1.shown.capturedMs }
        if held.count > Self.most { held.removeFirst(held.count - Self.most) }
    }

    /// What to show now: the newest at or before the clock (those before it go), else nothing yet.
    mutating func due(at clock: UInt64?) -> (shown: VideoFrame.Opened.Shown, image: CGImage)? {
        guard let clock else {
            defer { held = [] }
            return held.last
        }
        guard let i = held.lastIndex(where: { $0.shown.capturedMs <= clock }) else { return nil }
        let due = held[i]
        held.removeFirst(i + 1)
        return due
    }

    mutating func clear() { held = [] }
}
