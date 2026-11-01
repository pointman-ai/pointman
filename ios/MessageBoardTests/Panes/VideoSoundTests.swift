import AVFoundation
import CryptoKit
import XCTest
#if os(macOS)
@testable import Message_Board
#else
@testable import MessageBoard
#endif

/// Sound in a video pane (Panes/PaneSound.swift; docs/dev/video.md, "Sound"): a sound frame on the wire (a
/// known answer from Python's cryptography), ADTS, real AAC made here by the system's encoder and decoded
/// back, the sound's clock, pictures shown on it, and the feed's routing and speaker against fake paths and a
/// fake player. Nothing here reaches the board, the Keychain or ~/.config.
@MainActor
final class VideoSoundTests: XCTestCase {
    static let key = SymmetricKey(data: Data(0..<32))
    /// AAC-LC, 48 kHz, mono, 9 bytes: a 7-byte header and 2 of payload
    static let adts = Data([0xFF, 0xF1, 0x4C, 0x40, 0x01, 0x3F, 0xFC, 0x21, 0x10])

    override func setUp() {
        super.setUp()
        TermAttach.network = { true }                                   // fakes dial; a test build lists no LAN otherwise
    }

    override func tearDown() {
        TermAttach.network = { DirectNetwork.reachesBeyondThisMac }
        VideoFeed.makeSound = { _ in SoundPlayer() }
        VideoFeed.ownAddresses = LocalAddresses.mine
        super.tearDown()
    }

    /// nonce (BE u32 2 ‖ BE u64 seq) ‖ ciphertext ‖ tag, sealing captured_ms, seq and the ADTS frames:
    /// `ChaCha20Poly1305(bytes(range(32))).encrypt(pack(">IQ", 2, 3), pack(">QQ", 1760576400123, 3) + adts, None)`
    func testASoundFrameOnTheWire() throws {
        let frame = SoundFrame.Opened(capturedMs: 1_760_576_400_123, seq: 3, adts: Self.adts)
        let wire = try SoundFrame.seal(frame, key: Self.key)
        XCTAssertEqual(wire.map { String(format: "%02x", $0) }.joined(),
                       "000000020000000000000003ce27d550ab5189aaf9d997d100abc13cc18bed5f7b60cde10e4eeebc18a8b737a1d72df00ce6424100")
        // vidnode's known answer (docs/dev/video.md, "Sound"; node/src/video.rs): AAC-LC 44.1 kHz stereo, one byte of payload
        let theirs = Data([0xff, 0xf1, 0x50, 0x80, 0x01, 0x1f, 0xfc, 0x21])
        XCTAssertEqual(try SoundFrame.seal(.init(capturedMs: 1_760_576_400_123, seq: 3, adts: theirs), key: Self.key)
                        .map { String(format: "%02x", $0) }.joined(),
                       "000000020000000000000003ce27d550ab5189aaf9d997d100abc13cc18bf19f7b40cde1bbc0cc6d7fc291c403967db6464ea617")
        XCTAssertEqual(ADTS.packets(theirs)?.first?.header, ADTS.Header(profile: 1, rateIndex: 4, channels: 2, length: 8, headerLength: 7))
        XCTAssertEqual(VideoFrame.place(wire)?.direction, 2)
        XCTAssertEqual(VideoFrame.place(wire)?.seq, 3)
        XCTAssertEqual(try SoundFrame.open(wire, key: Self.key), frame)
        XCTAssertNil(VideoFrame.seq(wire), "not a picture")
        XCTAssertThrowsError(try VideoFrame.open(wire, key: Self.key))
        let picture = try VideoFrame.seal(VideoFrame.Opened(capturedMs: 1, seq: 3, width: 2, height: 2, jpeg: Data([0xff, 0xd8, 0xff, 0xd9])), key: Self.key)
        XCTAssertThrowsError(try SoundFrame.open(picture, key: Self.key), "not sound")
        var other = wire
        other[3] = 3
        XCTAssertNil(VideoFrame.place(other), "no third direction")
        let lying = try ChaChaPoly.seal(try ChaChaPoly.open(try ChaChaPoly.SealedBox(combined: wire), using: Self.key),
                                        using: Self.key, nonce: try TermCipher.nonce(direction: 2, seq: 4)).combined
        XCTAssertThrowsError(try SoundFrame.open(lying, key: Self.key), "inner seq 3 under nonce 4")
    }

    func testADTS() throws {
        let h = try XCTUnwrap(ADTS.header(Self.adts, at: 0))
        XCTAssertEqual(h, ADTS.Header(profile: 1, rateIndex: 3, channels: 1, length: 9, headerLength: 7))
        XCTAssertEqual(h.rate, 48000)
        XCTAssertEqual(ADTS.config(h), Data([0x11, 0x88]), "AudioSpecificConfig: AAC-LC, 48 kHz, mono")
        let two = try XCTUnwrap(ADTS.packets(Self.adts + Self.adts))
        XCTAssertEqual(two.count, 2)
        XCTAssertEqual(two[1].payload, Data([0x21, 0x10]))
        XCTAssertNil(ADTS.packets(Self.adts.dropLast()), "a frame cut short")
        XCTAssertNil(ADTS.packets(Data([0x00]) + Self.adts), "not on a frame's start")
        XCTAssertNil(ADTS.packets(Data()))
        func audio(_ json: [String: Any]) -> Components.Schemas.PaneCtlFrameOpenedAudio? {
            VideoPaneTests.opened(["video": ["codec": "mjpeg", "audio": json]]).video?.audio
        }
        XCTAssertNil(AudioInfo(audio(["codec": "aac", "rate": 4000, "channels": 1])), "a rate out of range")
        XCTAssertEqual(AudioInfo(audio(["codec": "aac", "rate": 48000, "channels": 2])), AudioInfo(rate: 48000, channels: 2))
        XCTAssertEqual(AudioInfo(audio(["rate": 48000, "channels": 1])), AudioInfo(rate: 48000, channels: 1), "AAC unless it says")
        XCTAssertNil(AudioInfo(audio(["codec": "opus", "rate": 48000, "channels": 1])), "one this app can't play")
        XCTAssertNil(AudioInfo(VideoPaneTests.opened(["video": ["codec": "mjpeg"]]).video?.audio), "no sound")
    }

    /// The system's own AAC encoder makes a tone; wrapped in ADTS, it decodes back to a tone of the same length.
    func testRealAACDecodes() throws {
        let packets = try Self.aacTone(seconds: 0.5)
        XCTAssertGreaterThan(packets.count, 20)
        let adts = packets.reduce(Data()) { $0 + Self.wrap($1) }
        let parsed = try XCTUnwrap(ADTS.packets(adts))
        XCTAssertEqual(parsed.count, packets.count)
        let decoder = try XCTUnwrap(SoundDecoder(parsed[0].header))
        var frames = 0, peak: Float = 0
        for chunk in stride(from: 0, to: parsed.count, by: 4) {
            let pcm = try XCTUnwrap(decoder.decode(Array(parsed[chunk..<min(chunk + 4, parsed.count)])), "chunk \(chunk)")
            frames += Int(pcm.frameLength)
            let samples = UnsafeBufferPointer(start: pcm.floatChannelData![0], count: Int(pcm.frameLength))
            peak = max(peak, samples.map(abs).max() ?? 0)
        }
        XCTAssertGreaterThan(frames, 1024 * (packets.count - 3), "about a packet's 1024 samples each")
        XCTAssertGreaterThan(peak, 0.2, "the tone, not silence")
    }

    func testTheSoundsClock() {
        var clock = SoundClock(rate: 48000)
        XCTAssertNil(clock.captured(at: 0))
        clock.add(.init(start: 960, capturedMs: 10_000, frames: 4800))           // 100 ms from sample 960
        clock.add(.init(start: 5760, capturedMs: 10_100, frames: 4800))
        XCTAssertEqual(clock.end, 10560)
        XCTAssertNil(clock.captured(at: 0), "before the first")
        XCTAssertEqual(clock.captured(at: 960), 10_000)
        XCTAssertEqual(clock.captured(at: 960 + 2400), 10_050)
        XCTAssertEqual(clock.captured(at: 5760 + 480), 10_110)
        XCTAssertNil(clock.captured(at: 10560), "run dry")
        clock.add(.init(start: 20000, capturedMs: 12_000, frames: 480))          // after a gap, its own moment
        XCTAssertNil(clock.captured(at: 15000))
        XCTAssertEqual(clock.captured(at: 20240), 12_005)
    }

    func testPicturesWaitForTheirMomentInTheSound() throws {
        let image = try XCTUnwrap(CGContext(data: nil, width: 2, height: 2, bitsPerComponent: 8, bytesPerRow: 0,
                                            space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: CGImageAlphaInfo.noneSkipLast.rawValue)?.makeImage())
        func shown(_ seq: UInt64, _ at: UInt64) -> VideoFrame.Opened.Shown { .init(capturedMs: at, seq: seq, width: 2, height: 2) }
        var pictures = PicturesOnClock()
        pictures.add(shown(1, 1100), image)
        pictures.add(shown(0, 1000), image)
        pictures.add(shown(2, 1200), image)
        XCTAssertNil(pictures.due(at: 900), "all still ahead of what's heard")
        XCTAssertEqual(pictures.due(at: 1150)?.shown.seq, 1, "the newest that's come up; the one before it goes")
        XCTAssertEqual(pictures.held.map(\.shown.seq), [2])
        XCTAssertNil(pictures.due(at: 1150))
        for seq in 3..<20 { pictures.add(shown(UInt64(seq), 1000 + UInt64(seq) * 100), image) }
        XCTAssertEqual(pictures.held.count, PicturesOnClock.most, "a few at most")
        XCTAssertEqual(pictures.due(at: nil)?.shown.seq, 19, "no clock: the newest, as they come")
        XCTAssertTrue(pictures.held.isEmpty)
    }

    /// Sound frames go to the player in order (a copy dropped), pictures wait for its clock, and the speaker's
    /// hints go on the path.
    func testTheFeedPlaysSoundAndShowsPicturesOnItsClock() async throws {
        VideoFeed.ownAddresses = { [] }
        let fake = FakeSound()
        VideoFeed.makeSound = { _ in fake }
        let net = FakeVideoNet(key: TermAttach.key(Self.key, .video), pane: "pane_31")
        net.set("192.168.1.20", .attaches())
        let feed = VideoFeed(paneID: "pane_31", machine: "mac-m4", key: Self.key, dial: net.dial, iroh: { try await net.iroh($0, $1) })
        feed.opened(VideoPaneTests.opened(addrs: ["192.168.1.20"], audio: ["codec": "aac", "rate": 48000, "channels": 1]))
        XCTAssertTrue(feed.hasSound)
        XCTAssertTrue(feed.speaker, "on by default")
        try await waitFor { feed.path != nil }
        let link = try XCTUnwrap(net.attached.first)
        XCTAssertFalse(link.sent.contains { $0["audio"] != nil }, "a new path takes sound as on: nothing to say")

        for seq: UInt64 in [0, 1, 1, 2] {
            link.push(try SoundFrame.seal(.init(capturedMs: 10_000 + seq * 20, seq: seq, adts: Self.adts), key: Self.key))
        }
        try await waitFor { fake.frames.count == 3 }
        XCTAssertEqual(fake.frames.map(\.seq), [0, 1, 2], "in order, the copy dropped")

        fake.clock = 9_000                                               // what's heard is behind the picture
        link.push(try Self.picture(seq: 0, at: 10_000))
        try await Task.sleep(for: .milliseconds(300))
        XCTAssertNil(feed.shown, "waits for its moment in the sound")
        fake.clock = 10_010
        try await waitFor { feed.shown?.seq == 0 }
        XCTAssertEqual(feed.shown?.seq, 0, "shown when the sound reaches it")

        feed.setSpeaker(false)
        XCTAssertEqual(link.sent.last?["audio"] as? Bool, false)
        XCTAssertEqual(link.sent.last?["op"] as? String, "hint")
        XCTAssertTrue(fake.stopped, "its player stops")
        link.push(try SoundFrame.seal(.init(capturedMs: 10_100, seq: 3, adts: Self.adts), key: Self.key))
        link.push(try Self.picture(seq: 1, at: 20_000))                  // far ahead of the old clock: shown at once now
        try await waitFor { feed.shown?.seq == 1 }
        XCTAssertEqual(fake.frames.count, 3, "the speaker off: nothing more plays")
        feed.setSpeaker(true)
        XCTAssertEqual(link.sent.last?["audio"] as? Bool, true)
        feed.want(width: 640, visible: false)
        XCTAssertTrue(link.sent.contains { $0["audio"] as? Bool == false && $0["max_fps"] == nil }, "out of sight: no sound either")
        feed.stop()
    }

    // MARK: - helpers

    static func picture(seq: UInt64, at capturedMs: UInt64) throws -> Data {
        try VideoFrame.seal(VideoFrame.Opened(capturedMs: capturedMs, seq: seq, width: 32, height: 18,
                                              jpeg: VideoPaneTests.jpeg(32, 18)), key: key)
    }

    /// 1024-sample AAC-LC packets of a 440 Hz tone at 48 kHz, mono, from the system's encoder
    static func aacTone(seconds: Double) throws -> [Data] {
        let rate = 48000.0
        let pcm = try XCTUnwrap(AVAudioFormat(commonFormat: .pcmFormatFloat32, sampleRate: rate, channels: 1, interleaved: false))
        var asbd = AudioStreamBasicDescription(mSampleRate: rate, mFormatID: kAudioFormatMPEG4AAC, mFormatFlags: 2, mBytesPerPacket: 0,
                                               mFramesPerPacket: 1024, mBytesPerFrame: 0, mChannelsPerFrame: 1, mBitsPerChannel: 0, mReserved: 0)
        let aac = try XCTUnwrap(AVAudioFormat(streamDescription: &asbd))
        let encoder = try XCTUnwrap(AVAudioConverter(from: pcm, to: aac))
        let count = AVAudioFrameCount(rate * seconds)
        let tone = try XCTUnwrap(AVAudioPCMBuffer(pcmFormat: pcm, frameCapacity: count))
        tone.frameLength = count
        for i in 0..<Int(count) { tone.floatChannelData![0][i] = 0.5 * sin(2 * .pi * 440 * Float(i) / Float(rate)) }
        var given = false
        var out: [Data] = []
        while true {
            let packets = AVAudioCompressedBuffer(format: aac, packetCapacity: 8, maximumPacketSize: max(encoder.maximumOutputPacketSize, 1536))
            var error: NSError?
            let status = encoder.convert(to: packets, error: &error) { _, state in
                if given { state.pointee = .endOfStream; return nil }
                given = true
                state.pointee = .haveData
                return tone
            }
            XCTAssertNil(error)
            for i in 0..<Int(packets.packetCount) {
                let d = packets.packetDescriptions![i]
                out.append(Data(bytes: packets.data.advanced(by: Int(d.mStartOffset)), count: Int(d.mDataByteSize)))
            }
            if status == .endOfStream || status == .error || packets.packetCount == 0 { break }
        }
        return out
    }

    /// a raw AAC-LC packet (48 kHz, mono) with its 7-byte ADTS header
    static func wrap(_ payload: Data) -> Data {
        let length = payload.count + 7
        return Data([0xFF, 0xF1, 0x4C, 0x40 | UInt8(length >> 11 & 0x03), UInt8(length >> 3 & 0xFF), UInt8((length & 0x07) << 5 | 0x1F), 0xFC]) + payload
    }

    private func waitFor(seconds: Double = 2, _ done: @MainActor () -> Bool) async throws {
        let end = Date().addingTimeInterval(seconds)
        while !done(), Date() < end { try await Task.sleep(for: .milliseconds(10)) }
    }
}

/// A player that keeps what it was given, with a clock the test sets.
final class FakeSound: SoundOutput, @unchecked Sendable {
    private let lock = NSLock()
    private var got: [SoundFrame.Opened] = []
    private var at: UInt64?
    private var done = false

    var frames: [SoundFrame.Opened] { lock.withLock { got } }
    var stopped: Bool { lock.withLock { done } }

    func take(_ frame: SoundFrame.Opened) { lock.withLock { got.append(frame) } }

    var clock: UInt64? {
        get { lock.withLock { at } }
        set { lock.withLock { at = newValue } }
    }

    func stop() { lock.withLock { done = true } }
}
