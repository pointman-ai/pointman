import AVFoundation
import Foundation
import os

// A call's sound on this device (docs/dev/call.md, "On the direct paths"; loupe, 17032 [17576]): Opus both ways
// through AVAudioConverter, so no codec library comes with the apps; it resamples the mic to `up.rate` in the same
// step. One AVAudioEngine plays the voices and records the mic with the system's voice processing on, so its echo
// canceller hears what the speaker plays. The voices are pulled from the call's jitter buffer (Panes/PaneCall.swift)
// as the sound card wants them. Tests never make one: they hand CallFeed a stand-in (CallFeed.makeSound), so no
// test touches the microphone. Shared with the Mac.

/// Opus as Core Audio describes it: `rate`, `channels`, 20 ms a packet.
enum OpusFormat {
    static func format(_ s: CallInfo.Sound) -> AVAudioFormat? {
        var asbd = AudioStreamBasicDescription(mSampleRate: Double(s.rate), mFormatID: kAudioFormatOpus, mFormatFlags: 0, mBytesPerPacket: 0,
                                               mFramesPerPacket: UInt32(s.frameCount), mBytesPerFrame: 0,
                                               mChannelsPerFrame: UInt32(s.channels), mBitsPerChannel: 0, mReserved: 0)
        return AVAudioFormat(streamDescription: &asbd)
    }
}

/// One Opus packet at a time to samples (32-bit float, interleaved), at the stream's own rate and channels. Used on one
/// queue at a time (the call's decode queue).
final class OpusDecoder: @unchecked Sendable {
    let sound: CallInfo.Sound
    private let opus: AVAudioFormat
    private let pcm: AVAudioFormat
    private let converter: AVAudioConverter
    private let input: AVAudioCompressedBuffer
    private let output: AVAudioPCMBuffer

    init?(rate: Int, channels: Int) {
        let sound = CallInfo.Sound(rate: rate, channels: channels)
        guard let opus = OpusFormat.format(sound),
              let pcm = AVAudioFormat(commonFormat: .pcmFormatFloat32, sampleRate: Double(rate), channels: AVAudioChannelCount(channels),
                                      interleaved: true),
              let converter = AVAudioConverter(from: opus, to: pcm),
              let output = AVAudioPCMBuffer(pcmFormat: pcm, frameCapacity: AVAudioFrameCount(rate / 50 * 6))   // up to 120 ms a packet
        else { return nil }
        self.sound = sound
        self.opus = opus
        self.pcm = pcm
        self.converter = converter
        self.output = output
        input = AVAudioCompressedBuffer(format: opus, packetCapacity: 1, maximumPacketSize: CallFrame.mostOpus)
    }

    /// The packet's samples, or nil when it doesn't decode.
    func decode(_ packet: Data) -> [Float]? {
        guard !packet.isEmpty, packet.count <= CallFrame.mostOpus else { return nil }
        packet.withUnsafeBytes { input.data.copyMemory(from: $0.baseAddress!, byteCount: packet.count) }
        input.packetDescriptions?[0] = AudioStreamPacketDescription(mStartOffset: 0, mVariableFramesInPacket: 0, mDataByteSize: UInt32(packet.count))
        input.packetCount = 1
        input.byteLength = UInt32(packet.count)
        output.frameLength = 0
        var fed = false
        var error: NSError?
        let status = converter.convert(to: output, error: &error) { [input] _, given in
            if fed { given.pointee = .noDataNow; return nil }
            fed = true
            given.pointee = .haveData
            return input
        }
        guard status != .error, error == nil, output.frameLength > 0, let data = output.floatChannelData else { return nil }
        let count = Int(output.frameLength) * sound.channels
        return Array(UnsafeBufferPointer(start: data[0], count: count))
    }
}

/// The mic's samples to Opus packets of `up`: resampled, mixed down and encoded in one step, 20 ms a packet. Used on one
/// queue at a time (the mic's).
final class OpusEncoder: @unchecked Sendable {
    let up: CallInfo.Sound
    private let converter: AVAudioConverter
    private let opus: AVAudioFormat
    private var waiting: AVAudioPCMBuffer?

    init?(from input: AVAudioFormat, to up: CallInfo.Sound) {
        guard let opus = OpusFormat.format(up), let converter = AVAudioConverter(from: input, to: opus) else { return nil }
        self.up = up
        self.opus = opus
        self.converter = converter
    }

    /// What the samples so far make: whole packets, each one Opus packet of 20 ms. What's left waits for more.
    func encode(_ buffer: AVAudioPCMBuffer) -> [Data] {
        waiting = buffer
        var packets: [Data] = []
        while true {
            let out = AVAudioCompressedBuffer(format: opus, packetCapacity: 1, maximumPacketSize: CallFrame.mostOpus)
            var error: NSError?
            let status = converter.convert(to: out, error: &error) { [weak self] _, given in
                guard let self, let next = self.waiting else { given.pointee = .noDataNow; return nil }
                self.waiting = nil
                given.pointee = .haveData
                return next
            }
            for i in 0..<Int(out.packetCount) {
                guard let d = out.packetDescriptions?[i], d.mDataByteSize > 0 else { continue }
                packets.append(Data(bytes: out.data.advanced(by: Int(d.mStartOffset)), count: Int(d.mDataByteSize)))
            }
            guard status == .haveData, error == nil, out.packetCount > 0 else { break }
        }
        return packets
    }
}

/// The captured time of each packet the encoder gives: from a buffer's wall clock, then 20 ms a packet, taken afresh
/// when that drifts more than 200 ms from what the buffers say (the mic stalled, the device changed).
struct MicClock {
    /// a packet's number and its time (Unix ms)
    private var anchor: (packet: UInt64, ms: UInt64)?
    /// packets timed so far
    private(set) var count: UInt64 = 0

    /// `buffer`: the wall-clock time (Unix ms) of the newest buffer's first sample; one time per packet
    mutating func times(_ n: Int, buffer: UInt64) -> [UInt64] {
        if let a = anchor {
            let next = a.ms + (count - a.packet) * 20
            if next > buffer + 200 || buffer > next + 200 { anchor = (count, buffer) }
        } else {
            anchor = (count, buffer)
        }
        guard let a = anchor else { return [] }
        var out: [UInt64] = []
        for _ in 0..<max(0, n) {
            out.append(a.ms + (count - a.packet) * 20)
            count += 1
        }
        return out
    }
}

/// The mic's encoder and clock, used on the mic's queue only.
private final class MicWork: @unchecked Sendable {
    let encoder: OpusEncoder
    var clock = MicClock()
    /// the tap's buffer size last logged
    private var frames: AVAudioFrameCount = 0
    static let log = Logger(subsystem: "ai.aurelio.messageboard", category: "call")

    init(_ encoder: OpusEncoder) { self.encoder = encoder }

    /// How big the tap's buffers come, and so how many packets go up at once: logged when it changes. The tap asks for
    /// 20 ms, but AVAudioNode.h allows 100 to 400 ms; past 20 ms the mic goes up in bursts (cairn, 17032 [20412]), which a
    /// real call measures here ("CALL mic …" in the log).
    func measure(_ buffer: AVAudioPCMBuffer, packets: Int) {
        guard buffer.frameLength != frames, buffer.format.sampleRate > 0 else { return }
        frames = buffer.frameLength
        let n = Int(buffer.frameLength), rate = Int(buffer.format.sampleRate)
        let ms = Int((Double(n) / buffer.format.sampleRate * 1000).rounded())
        Self.log.notice("CALL mic \(n, privacy: .public)-frame buffers (\(ms, privacy: .public) ms) at \(rate, privacy: .public) Hz: \(packets, privacy: .public) packets went up together")
    }
}

/// The sound card in a call: AVAudioEngine with voice processing (echo cancelling) on its input, the voices pulled
/// from the jitter buffer, and the mic encoded to Opus on its own queue. Asks for the microphone first; refused,
/// the voices still play and nothing goes up.
@MainActor
final class CallSound: CallSoundIO {
    private let info: CallInfo
    private let ends: CallSoundEnds
    private let engine = AVAudioEngine()
    private var source: AVAudioSourceNode?
    private var tapped = false
    /// the microphone was allowed: the input is tapped, now and after a device change
    private var mic = false
    private let micQueue = DispatchQueue(label: "ai.aurelio.messageboard.call.mic", qos: .userInteractive)
    private var started = false
    private var stopped = false
    private var watching: [NSObjectProtocol] = []
    /// read on the mic's queue
    private let mutedNow = OSAllocatedUnfairLock(initialState: false)

    var muted = false {
        didSet {
            let on = muted
            mutedNow.withLock { $0 = on }
        }
    }

    init(_ info: CallInfo, ends: CallSoundEnds) {
        self.info = info
        self.ends = ends
    }

    func start() {
        guard !started else { return }
        started = true
        Task {
            let mic = await AVAudioApplication.requestRecordPermission()
            guard !stopped else { return }
            if !mic {
                #if os(iOS)
                ends.failed("Pointman can't use the microphone: turn it on in Settings › Pointman.")
                #else
                ends.failed("Pointman can't use the microphone: turn it on in System Settings › Privacy & Security › Microphone.")
                #endif
            }
            run(mic: mic)
        }
    }

    private func run(mic: Bool) {
        #if os(iOS)
        let session = AVAudioSession.sharedInstance()
        do {
            try session.setCategory(mic ? .playAndRecord : .playback, mode: mic ? .voiceChat : .spokenAudio,
                                    options: mic ? [.defaultToSpeaker, .allowBluetooth] : [])
            try session.setActive(true)
        } catch {
            startFailed("the audio session", error)
            return
        }
        #endif
        self.mic = mic
        let failure = CallSoundStart.tried(mic: mic, build: build, unbuild: unbuild) { step, error in
            MicWork.log.error("CALL sound: \(step, privacy: .public) failed with echo cancelling on: \(String(describing: error), privacy: .public); starting once more without it")
        }
        if let failure {
            startFailed(failure.step, failure.error)
            return
        }
        watch()
    }

    /// The start, step by step; `step` is the one under way when it throws.
    private func build(echoCancelling: Bool, step: inout String) throws {
        step = CallSoundStart.echoCancelling
        if mic { try engine.inputNode.setVoiceProcessingEnabled(echoCancelling) }  // on both ends, when the device can
        step = "the speaker"
        try play()
        step = "the microphone"
        if mic { try record() }
        step = CallSoundStart.engine
        engine.prepare()
        try engine.start()
    }

    /// What a start that failed had built, taken off again, so the second one begins clean.
    private func unbuild() {
        engine.stop()
        if tapped {
            engine.inputNode.removeTap(onBus: 0)
            tapped = false
        }
        if let source {
            engine.detach(source)
            self.source = nil
        }
    }

    /// A start that failed: which step, with its error's code, and the whole error in the log. An AVFAudio error has no
    /// sentence of its own, so LoadFailure's words for it were only "Something went wrong." (VOICE-38, call_4)
    private func startFailed(_ step: String, _ error: Error) {
        MicWork.log.error("CALL sound: \(step, privacy: .public) failed: \(String(describing: error), privacy: .public)")
        ends.failed("The call's sound couldn't start: \(step) failed (error \((error as NSError).code)).")
    }

    /// The voices: a source node pulling from the jitter buffer, at the call's own rate (the mixer resamples).
    private func play() throws {
        guard let box = ends.player.jitter,
              let format = AVAudioFormat(commonFormat: .pcmFormatFloat32, sampleRate: Double(info.down.rate),
                                         channels: AVAudioChannelCount(info.down.channels), interleaved: info.down.channels > 1)
        else { throw CallSoundProblem("no format for the voices") }
        let node = Self.voices(format, box)
        engine.attach(node)
        engine.connect(node, to: engine.mainMixerNode, format: format)
        source = node
    }

    /// The source node's render block, made off the main actor: the sound card calls it on its own channel.
    nonisolated private static func voices(_ format: AVAudioFormat, _ box: CallJitterBox) -> AVAudioSourceNode {
        AVAudioSourceNode(format: format) { _, _, frames, list -> OSStatus in
            let buffers = UnsafeMutableAudioBufferListPointer(list)
            guard let out = buffers.first?.mData?.assumingMemoryBound(to: Float.self) else { return noErr }
            box.pull(into: out, frames: Int(frames))                       // mono, or interleaved: one buffer either way
            return noErr
        }
    }

    /// The mic: tapped as the input gives it (voice processed), encoded on its own queue, each packet timed.
    private func record() throws {
        let input = engine.inputNode
        let format = input.outputFormat(forBus: 0)
        guard format.sampleRate > 0, let encoder = OpusEncoder(from: format, to: info.up) else {
            throw CallSoundProblem("the microphone's sound can't be made into Opus at \(info.up.rate) Hz")
        }
        input.installTap(onBus: 0, bufferSize: AVAudioFrameCount(format.sampleRate / 50), format: format,
                         block: Self.tap(MicWork(encoder), queue: micQueue, muted: mutedNow, ends: ends))
        tapped = true
    }

    /// The mic tap's block, made off the main actor: each buffer copied, then encoded and sent on the mic's queue.
    nonisolated private static func tap(_ work: MicWork, queue: DispatchQueue, muted: OSAllocatedUnfairLock<Bool>,
                                        ends: CallSoundEnds) -> AVAudioNodeTapBlock {
        { buffer, when in
            let lag = when.isHostTimeValid ? max(0, ProcessInfo.processInfo.systemUptime - AVAudioTime.seconds(forHostTime: when.hostTime)) : 0
            let at = UInt64(max(0, (Date().timeIntervalSince1970 - lag) * 1000))
            guard let copy = buffer.copy() as? AVAudioPCMBuffer else { return }
            queue.async {
                let packets = work.encoder.encode(copy)
                let times = work.clock.times(packets.count, buffer: at)
                work.measure(copy, packets: packets.count)
                guard !muted.withLock({ $0 }) else { return }               // muted: nothing goes up, no seq is spent
                for (packet, t) in zip(packets, times) { ends.mic(packet, t) }
            }
        }
    }

    /// The device changing under it (AirPods, headphones in, another input or output) or an interruption ending (iOS):
    /// built again for the device there is now.
    private func watch() {
        let centre = NotificationCenter.default
        watching.append(centre.addObserver(forName: .AVAudioEngineConfigurationChange, object: engine, queue: .main) { [weak self] _ in
            Task { @MainActor in self?.rebuild() }
        })
        #if os(iOS)
        watching.append(centre.addObserver(forName: AVAudioSession.interruptionNotification, object: nil, queue: .main) { [weak self] note in
            let ended = (note.userInfo?[AVAudioSessionInterruptionTypeKey] as? UInt).flatMap(AVAudioSession.InterruptionType.init) == .ended
            Task { @MainActor in
                guard ended, let self, !self.stopped else { return }
                try? AVAudioSession.sharedInstance().setActive(true)
                self.rebuild()
            }
        })
        #endif
    }

    /// After a configuration change the engine has stopped, and the input chain follows the hardware's rate now
    /// (AVAudioEngine.h), so the old tap and its encoder are for a format that's gone: the tap comes off, the input's
    /// format is read again with a new encoder for it, and the engine starts again. One that won't start is said, not
    /// left silent (cairn, 17032 [20412]).
    private func rebuild() {
        guard !stopped, started else { return }
        if tapped {
            engine.inputNode.removeTap(onBus: 0)
            tapped = false
        }
        do {
            if mic { try record() }
            engine.prepare()
            try engine.start()
        } catch {
            ends.failed(LoadFailure.line("The call's sound stopped when the audio device changed", error))
        }
    }

    func stop() {
        guard !stopped else { return }
        stopped = true
        for w in watching { NotificationCenter.default.removeObserver(w) }
        watching = []
        guard started else { return }
        if tapped { engine.inputNode.removeTap(onBus: 0) }
        engine.stop()
        #if os(iOS)
        // back to what the app plays with otherwise (AppDelegate: review audio, past the silent switch)
        try? AVAudioSession.sharedInstance().setActive(false, options: .notifyOthersOnDeactivation)
        try? AVAudioSession.sharedInstance().setCategory(.playback, mode: .moviePlayback)
        #endif
    }
}

/// A call's sound is started with echo cancelling, and once more without it when that is what failed: turning it on,
/// or the engine starting with it on. Bluetooth earbuds that are both the microphone and the speaker fail the second
/// way with -10875 (VOICE-38, call_22: Xiaomi Buds 5 Pro as the Mac's input and output); the call then goes on with
/// the earbuds' own sound. A speaker, a microphone or a refused microphone failing is not tried again: echo
/// cancelling isn't its cause. Kept apart from the sound card so the rule is tested without one.
enum CallSoundStart {
    static let echoCancelling = "echo cancelling"
    static let engine = "the sound engine"

    /// nil when the sound started; else the step that failed last and its error.
    @MainActor
    static func tried(mic: Bool, build: (_ echoCancelling: Bool, _ step: inout String) throws -> Void, unbuild: () -> Void,
                      retrying: (_ step: String, _ error: Error) -> Void) -> (step: String, error: Error)? {
        var step = echoCancelling
        do {
            try build(true, &step)
            return nil
        } catch {
            guard mic, step == echoCancelling || step == engine else { return (step, error) }
            retrying(step, error)
        }
        unbuild()
        do {
            try build(false, &step)
            return nil
        } catch {
            return (step, error)
        }
    }
}

struct CallSoundProblem: Error, LocalizedError {
    let words: String
    init(_ words: String) { self.words = words }
    var errorDescription: String? { words }
}
