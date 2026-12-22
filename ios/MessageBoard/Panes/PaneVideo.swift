import CoreGraphics
import CryptoKit
import Foundation
import ImageIO

// Video panes (docs/dev/video.md; James, #extensions "Cam", channel 11576): live frames from a node, a
// camera's or a screen's, drawn by one renderer for every extension. Core opens the pane as any other, with
// a fresh key sealed to the machine and the open signed by this device, as a terminal's is
// (Support/TerminalSigning.swift); it never sees a frame. The frames come only on a direct path, found and
// attached as a terminal's are (Support/TerminalDirect.swift, DirectKind.video): this Mac's listener, then
// the machine's addresses and iroh together. Each is sealed under the pane's key; the newest wins, an old
// one is dropped before any crypto, and JPEGs are decoded off the main thread, one waiting at most.
// Shared with the Mac.

/// What the extension said it sends (`opened`'s `video`), and its sound, if it has any (Panes/PaneSound.swift).
struct VideoInfo: Equatable {
    let codec: String
    let width: Int
    let height: Int
    let fps: Int
    var audio: AudioInfo? = nil

    init(codec: String = "mjpeg", width: Int, height: Int, fps: Int, audio: AudioInfo? = nil) {
        self.codec = codec
        self.width = width
        self.height = height
        self.fps = fps
        self.audio = audio
    }

    /// `opened`'s `video`; nil when it has none
    init?(_ v: Components.Schemas.PaneCtlFrameOpenedVideo?) {
        guard let v else { return nil }
        func int(_ n: Double?) -> Int { n.map { $0.isFinite ? Int(max(0, min($0, Double(1 << 16)))) : 0 } ?? 0 }
        self.init(codec: v.codec ?? "mjpeg", width: int(v.width.map(Double.init)), height: int(v.height.map(Double.init)), fps: int(v.fps),
                  audio: AudioInfo(v.audio))
    }
}

/// A frame on the wire (docs/dev/video.md, "A frame"; its layout settled in channel 11576 [11666]): the
/// nonce (a big-endian u32 1, the node's direction for pictures, then the seq as a big-endian u64) ‖
/// ciphertext ‖ tag, ChaCha20-Poly1305 under the pane's key with no associated data. Inside: the time it was
/// captured (Unix ms), the seq again, its width and height, and a whole JPEG. Sound comes the same way with
/// direction 2 and a count of its own (SoundFrame).
enum VideoFrame {
    /// at most this many bytes on the wire
    static let most = 4 << 20
    static let fromNode: UInt32 = 1
    /// captured_ms, seq, width, height
    static let headerSize = 8 + 8 + 2 + 2

    struct Opened: Equatable, Sendable {
        let capturedMs: UInt64
        let seq: UInt64
        let width: Int
        let height: Int
        let jpeg: Data
    }

    struct Unreadable: Error {}

    /// The seq a picture's nonce carries, read before any crypto: nil for one too short or too big to be a
    /// frame, or one not a picture from the node.
    static func seq(_ wire: Data) -> UInt64? {
        guard let (direction, seq) = place(wire), direction == fromNode, wire.count >= 12 + headerSize + 16 else { return nil }
        return seq
    }

    /// Its nonce's direction (1 pictures, 2 sound) and seq, before any crypto: nil for one that can't be either.
    static func place(_ wire: Data) -> (direction: UInt32, seq: UInt64)? {
        guard wire.count >= 12 + 16, wire.count <= most else { return nil }
        let direction = UInt32(number(wire, at: 0, 4))
        guard direction == fromNode || direction == SoundFrame.fromNode else { return nil }
        return (direction, number(wire, at: 4, 8))
    }

    /// The frame inside, once its tag checks and its inner seq is its nonce's.
    static func open(_ wire: Data, key: SymmetricKey) throws -> Opened {
        guard let seq = seq(wire) else { throw Unreadable() }
        let plain = try ChaChaPoly.open(try ChaChaPoly.SealedBox(combined: wire), using: key)
        guard plain.count >= headerSize, number(plain, at: 8, 8) == seq else { throw Unreadable() }
        return Opened(capturedMs: number(plain, at: 0, 8), seq: seq, width: Int(number(plain, at: 16, 2)),
                      height: Int(number(plain, at: 18, 2)), jpeg: Data(plain.dropFirst(headerSize)))
    }

    /// The node's side, for tests and stand-ins: a frame sealed as it goes on the wire.
    static func seal(_ frame: Opened, key: SymmetricKey) throws -> Data {
        var plain = Data()
        func put<T: FixedWidthInteger>(_ n: T) { withUnsafeBytes(of: n.bigEndian) { plain.append(contentsOf: $0) } }
        put(frame.capturedMs)
        put(frame.seq)
        put(UInt16(clamping: frame.width))
        put(UInt16(clamping: frame.height))
        plain.append(frame.jpeg)
        let nonce = try TermCipher.nonce(direction: fromNode, seq: frame.seq)
        return try ChaChaPoly.seal(plain, using: key, nonce: nonce).combined
    }

    /// `count` bytes at `offset`, big-endian
    static func number(_ data: Data, at offset: Int, _ count: Int) -> UInt64 {
        data.dropFirst(offset).prefix(count).reduce(0) { $0 << 8 | UInt64($1) }
    }
}

/// JPEGs decoded off the main thread, the newest only: one waits at most, and a newer one takes its place.
final class VideoDecoder: @unchecked Sendable {
    private let lock = NSLock()
    private var waiting: VideoFrame.Opened?
    private var busy = false
    private let queue = DispatchQueue(label: "ai.aurelio.messageboard.video", qos: .userInitiated)
    private let done: @Sendable (VideoFrame.Opened, CGImage) -> Void

    init(done: @escaping @Sendable (VideoFrame.Opened, CGImage) -> Void) { self.done = done }

    func offer(_ frame: VideoFrame.Opened) {
        let start = lock.withLock { () -> Bool in
            waiting = frame
            if busy { return false }
            busy = true
            return true
        }
        if start { queue.async { self.run() } }
    }

    private func run() {
        while let frame = lock.withLock({ () -> VideoFrame.Opened? in
            defer { waiting = nil }
            if waiting == nil { busy = false }
            return waiting
        }) {
            if let image = Self.decode(frame.jpeg) { done(frame, image) }
        }
    }

    /// decoded now, not when it's first drawn (on the main thread)
    static func decode(_ jpeg: Data) -> CGImage? {
        guard let source = CGImageSourceCreateWithData(jpeg as CFData, [kCGImageSourceShouldCache: false] as CFDictionary) else { return nil }
        return CGImageSourceCreateImageAtIndex(source, 0, [kCGImageSourceShouldCacheImmediately: true] as CFDictionary)
    }
}

/// The highest seq taken so far, across paths and channels: a frame at or below it is dropped.
final class VideoSeqGate: @unchecked Sendable {
    private let lock = NSLock()
    private var last: UInt64?

    func fresh(_ seq: UInt64) -> Bool { lock.withLock { last.map { seq > $0 } ?? true } }

    /// true once, for a seq above the last; it's the last then
    func take(_ seq: UInt64) -> Bool {
        lock.withLock {
            guard last.map({ seq > $0 }) ?? true else { return false }
            last = seq
            return true
        }
    }
}

/// When a path last heard anything, from any channel.
final class VideoHeard: @unchecked Sendable {
    private let lock = NSLock()
    private var at = Date()
    func now() { lock.withLock { at = Date() } }
    var since: TimeInterval { lock.withLock { Date().timeIntervalSince(at) } }
}

/// One video pane's frames: the path it finds and keeps, what it draws, and the hints it sends.
@MainActor @Observable
final class VideoFeed {
    /// The newest frame drawn, and what it said of itself.
    private(set) var image: CGImage?
    private(set) var shown: VideoFrame.Opened.Shown?
    /// the path its frames come on, while one's attached
    private(set) var path: TermPath?
    /// none attached for `noPathAfter` since it opened or the last one dropped: it says so, and keeps trying
    private(set) var noPath = false
    private(set) var info: VideoInfo?
    /// once a second: frames drawn in the second before, and how old the newest was then
    private(set) var rate = Rate()
    /// the speaker button: on until it's turned off, when the pane has sound
    private(set) var speaker = true

    struct Rate: Equatable {
        var fps = 0
        /// now − captured_ms of the newest frame drawn, in seconds
        var age: Double?
    }

    nonisolated let paneID: String
    let machine: String

    static var noPathAfter: Duration = .seconds(10)
    /// a path that doesn't ping itself (iroh) gets `{"t": "ping"}` this often, and goes after this long unheard
    static var pingEvery: TimeInterval = 5
    static var silence: TimeInterval = 15
    /// this device's addresses, to tell whether the pane's machine is this Mac
    static var ownAddresses: () -> Set<String> = LocalAddresses.mine
    /// how long a size has to hold before it's hinted (a panel being dragged doesn't restart a camera each step)
    static var hintSettle: Duration = .milliseconds(400)
    /// where a pane's sound plays (a test's fake)
    static var makeSound: (AudioInfo) -> SoundOutput = { _ in SoundPlayer() }

    @ObservationIgnored private let key: SymmetricKey
    @ObservationIgnored private let dial: (URL) -> TermSocket
    @ObservationIgnored private let iroh: @Sendable (String, String?) async throws -> TermSocket
    @ObservationIgnored private var direct: DirectInfo?
    @ObservationIgnored private var link: FrameSocket?
    @ObservationIgnored private var reading: Task<Void, Never>?
    @ObservationIgnored private var watching: Task<Void, Never>?
    @ObservationIgnored private var attaching: Task<Void, Never>?
    @ObservationIgnored private var noPathClock: Task<Void, Never>?
    @ObservationIgnored private var ticker: Task<Void, Never>?
    @ObservationIgnored private var tries = 0
    @ObservationIgnored private var stopped = false
    @ObservationIgnored private let gate = VideoSeqGate()
    @ObservationIgnored private let soundGate = VideoSeqGate()
    /// the sound's player while it's wanted; the reader hands it frames from its own channel
    @ObservationIgnored private let sink = SoundSink()
    /// pictures waiting for their moment in the sound, and what shows them when it comes
    @ObservationIgnored private var pictures = PicturesOnClock()
    @ObservationIgnored private var pacing: Task<Void, Never>?
    /// what the node last heard of the sound on this path (nil: nothing, which it takes as on)
    @ObservationIgnored private var toldSound: Bool?
    @ObservationIgnored private var decoder: VideoDecoder?
    /// Show in Call (call-video.md, VOICE-35): each picture as it's decoded, forwarded up a call's pane while that
    /// share is on
    @ObservationIgnored var forward: ((VideoFrame.Opened, CGImage) -> Void)? {
        didSet { if (oldValue == nil) != (forward == nil) { tell() } }
    }
    @ObservationIgnored private var drawn: [Date] = []
    /// what the view wants (its width in pixels, and whether it's in sight), and what the node was told last
    @ObservationIgnored private var wanted: (width: Int, visible: Bool)?
    @ObservationIgnored private var told: [String: Any]?
    @ObservationIgnored private var settling: Task<Void, Never>?

    init(paneID: String, machine: String, key: SymmetricKey,
         dial: @escaping (URL) -> TermSocket = { DirectSocket(url: $0, most: VideoFrame.most) },
         iroh: @escaping @Sendable (String, String?) async throws -> TermSocket = { try await IrohPaths.dial(node: $0, relay: $1, .video) }) {
        self.paneID = paneID
        self.machine = machine
        self.key = key
        self.dial = dial
        self.iroh = iroh
        decoder = VideoDecoder { [weak self] frame, image in
            Task { @MainActor in self?.show(frame, image) }
        }
    }

    // MARK: from core

    /// `opened`: what it sends and where the node can be reached. The clock for "no direct path" starts.
    func opened(_ opened: Components.Schemas.PaneCtlFrameOpened) {
        guard !stopped else { return }
        if let v = VideoInfo(opened.video) { info = v }
        direct = DirectInfo(opened.direct)
        soundFollows()
        startTicker()
        startNoPathClock()
        attachSoon()
    }

    /// `pane_ctl.direct` with `direct`: where the node can be reached now (iroh came up, its relay changed).
    /// With no path attached, it's tried at once; an attached one stays. One with only `on` changes nothing:
    /// the app goes by its own signals, as for terminals.
    func reachable(_ said: Components.Schemas.PaneCtlFrameDirect) {
        guard !stopped, let info = DirectInfo(said.direct) else { return }
        direct = info
        guard link == nil else { return }
        attaching?.cancel()
        attaching = nil
        tries = 0
        attachSoon()
    }

    /// The pane closed: its path and everything waiting go.
    func stop() {
        stopped = true
        attaching?.cancel()
        noPathClock?.cancel()
        ticker?.cancel()
        settling?.cancel()
        reading?.cancel()
        watching?.cancel()
        link?.close()
        link = nil
        path = nil
        stopSound()
    }

    // MARK: the path

    private func attachSoon(after wait: Duration = .zero) {
        guard !stopped, attaching == nil, link == nil, let direct else { return }
        let attachKey = TermAttach.key(key, .video), id = paneID, dial = dial, iroh = iroh, mine = Self.ownAddresses()
        attaching = Task { [weak self] in
            if wait > .zero { try? await Task.sleep(for: wait) }
            guard !Task.isCancelled else { return }
            let won = await TermAttach.race(direct, id: id, key: attachKey, .video, mine: mine, dial: dial, iroh: iroh)
            guard let self, !Task.isCancelled else { won?.socket.close(); return }
            self.attaching = nil
            if let won, let socket = won.socket as? FrameSocket {
                self.attached(socket, won.path)
            } else {
                won?.socket.close()
                self.tryAgain()
            }
        }
    }

    /// Again after 1, 2 and 4 s, then every 5 s while it's open: with no path there's no picture at all.
    private func tryAgain() {
        tries += 1
        attachSoon(after: .seconds(min(5, 1 << min(tries - 1, 3))))
    }

    private func attached(_ socket: FrameSocket, _ kind: TermPath) {
        guard !stopped, link == nil else { socket.close(); return }
        link = socket
        path = (socket as? RelayAware).map { $0.relayed ? .relayed : .peer } ?? kind
        tries = 0
        noPath = false
        noPathClock?.cancel()
        noPathClock = nil
        told = nil
        toldSound = nil
        tell()                                              // what the view wants, on the new path
        tellSound()
        let heard = VideoHeard(), key = key, gate = gate, soundGate = soundGate, sink = sink, decoder = decoder
        reading = Task.detached { [weak self] in
            if let decoder {
                await Self.read(socket, key: key, gate: gate, soundGate: soundGate, sink: sink, heard: heard, decoder: decoder)
            }
            await self?.lost(socket)
        }
        watching = Task { [weak self] in
            var pinged = Date()
            while !Task.isCancelled {
                try? await Task.sleep(for: .seconds(1))
                guard let self, !Task.isCancelled, self.link === socket else { return }
                if let iroh = socket as? RelayAware {           // iroh may punch through after a relayed start
                    let now: TermPath = iroh.relayed ? .relayed : .peer
                    if self.path != now { self.path = now }
                }
                guard !socket.pingsItself else { continue }      // a WebSocket pings and finds silence itself
                if heard.since > Self.silence { self.lost(socket); return }
                if Date().timeIntervalSince(pinged) >= Self.pingEvery {
                    socket.send(["t": "ping"])
                    pinged = Date()
                }
            }
        }
    }

    /// One path's frames, off the main thread, until it ends or brings one that doesn't open (forged on the
    /// way, or not the node's): that path goes, not the pane. Pictures and sound are told apart by their
    /// nonce's direction, and each counts its own seq.
    nonisolated private static func read(_ socket: FrameSocket, key: SymmetricKey, gate: VideoSeqGate, soundGate: VideoSeqGate,
                                         sink: SoundSink, heard: VideoHeard, decoder: VideoDecoder) async {
        while !Task.isCancelled {
            guard let wire = try? await socket.receiveFrame() else { return }
            heard.now()
            if wire.isEmpty { continue }                                  // iroh's answer to a ping
            guard let (direction, seq) = VideoFrame.place(wire) else { return }
            if direction == SoundFrame.fromNode {
                guard soundGate.fresh(seq) else { continue }
                guard let frame = try? SoundFrame.open(wire, key: key) else { return }
                if soundGate.take(frame.seq) { sink.output?.take(frame) }  // the speaker off: dropped
                continue
            }
            guard gate.fresh(seq) else { continue }                       // at or below the last: dropped unopened
            guard let frame = try? VideoFrame.open(wire, key: key) else { return }
            if gate.take(frame.seq) { decoder.offer(frame) }
        }
    }

    /// The path ended, went silent or brought what doesn't open: look for one again.
    private func lost(_ socket: FrameSocket) {
        guard link === socket else { return }
        link = nil
        path = nil
        reading?.cancel()
        watching?.cancel()
        socket.close()
        startNoPathClock()
        tryAgain()
    }

    private func startNoPathClock() {
        guard !stopped, noPathClock == nil, !noPath else { return }
        let wait = Self.noPathAfter
        noPathClock = Task { [weak self] in
            try? await Task.sleep(for: wait)
            guard let self, !Task.isCancelled else { return }
            self.noPathClock = nil
            if self.link == nil { self.noPath = true }
        }
    }

    // MARK: drawing

    /// A decoded picture: drawn now, or with sound, when its moment comes up in what's heard (pacing).
    private func show(_ frame: VideoFrame.Opened, _ image: CGImage) {
        guard !stopped else { return }
        forward?(frame, image)                                            // shown in a call too (call-video.md)
        if sink.output != nil {
            pictures.add(frame.shown, image)
        } else {
            draw(frame.shown, image)
        }
    }

    private func draw(_ frame: VideoFrame.Opened.Shown, _ image: CGImage) {
        guard shown.map({ frame.seq > $0.seq }) ?? true else { return }      // a decode that finished late
        self.image = image
        shown = frame
        drawn.append(Date())
    }

    private func startTicker() {
        guard ticker == nil else { return }
        ticker = Task { [weak self] in
            while !Task.isCancelled {
                try? await Task.sleep(for: .seconds(1))
                guard let self, !Task.isCancelled else { return }
                let now = Date()
                self.drawn.removeAll { now.timeIntervalSince($0) > 1 }
                let age = self.shown.map { now.timeIntervalSince1970 - Double($0.capturedMs) / 1000 }
                let next = Rate(fps: self.drawn.count, age: age)
                if next != self.rate { self.rate = next }
            }
        }
    }

    #if DEBUG
    /// A picture drawn as if a frame had come on a direct path (keys-smoke's checks and renders): never from a node.
    func stage(_ image: CGImage) {
        noPathClock?.cancel()
        noPathClock = nil
        noPath = false
        if info == nil { info = VideoInfo(width: image.width, height: image.height, fps: 10) }
        path = .peer
        draw(VideoFrame.Opened.Shown(capturedMs: UInt64(Date().timeIntervalSince1970 * 1000), seq: (shown?.seq ?? 0) + 1,
                                     width: image.width, height: image.height), image)
    }
    #endif

    // MARK: hints

    /// The view's width in pixels, and whether it's in sight: the node hears `video_ctl hint` once a new size
    /// has held a moment, and at once when it goes out of sight (`max_fps: 0` pauses it) or comes back. Out of
    /// sight, the sound stops too.
    func want(width: Int, visible: Bool) {
        let before = wanted
        wanted = (width, visible)
        if before?.visible != visible { soundFollows() }
        settling?.cancel()
        if before == nil || before?.visible != visible {
            tell()
        } else {
            let wait = Self.hintSettle
            settling = Task { [weak self] in
                try? await Task.sleep(for: wait)
                guard !Task.isCancelled else { return }
                self?.tell()
            }
        }
    }

    /// `{"t": "video_ctl", "id", "op": "hint", "max_fps", "max_width"}` on the path, unless it's what it
    /// heard last. Never through core: it carries none of a video pane's frames.
    private func tell() {
        guard let wanted, let link else { return }
        // shown in a call, it goes on out of sight, and as wide as a share's picture (call-video.md: 1920 px, 5 a second)
        let shown = forward != nil
        let fps = wanted.visible ? max(1, info?.fps ?? 15) : shown ? min(5, max(1, info?.fps ?? 5)) : 0
        let wantedWidth = shown ? max(wanted.width, CallShareJPEG.mostScreen) : wanted.width
        let width = max(1, info.map { $0.width > 0 ? min(wantedWidth, $0.width) : wantedWidth } ?? wantedWidth)
        let hint: [String: Any] = ["t": "video_ctl", "id": paneID, "op": "hint", "max_fps": fps, "max_width": width]
        if let told, told["max_fps"] as? Int == fps, told["max_width"] as? Int == width { return }
        told = hint
        link.send(hint)
    }

    // MARK: sound (Panes/PaneSound.swift)

    var hasSound: Bool { info?.audio != nil }

    /// The speaker button: off, the node hears `{"op": "hint", "audio": false}`, and with no path wanting it
    /// the extension stops capturing, so no microphone is open with no one listening.
    func setSpeaker(_ on: Bool) {
        speaker = on
        soundFollows()
    }

    /// heard while the pane has sound, its speaker's on and it's in sight
    private var wantsSound: Bool { hasSound && speaker && (wanted?.visible ?? true) && !stopped }

    private func soundFollows() {
        if wantsSound { startSound() } else { stopSound() }
        tellSound()
    }

    private func startSound() {
        guard let audio = info?.audio, sink.output == nil else { return }
        sink.output = Self.makeSound(audio)
        pacing = Task { [weak self] in                       // each picture when the sound reaches it
            while !Task.isCancelled {
                try? await Task.sleep(for: .milliseconds(16))
                guard let self, !Task.isCancelled, let out = self.sink.output else { return }
                if let due = self.pictures.due(at: out.clock) { self.draw(due.shown, due.image) }
            }
        }
    }

    private func stopSound() {
        sink.output?.stop()
        sink.output = nil
        pacing?.cancel()
        pacing = nil
        if let last = pictures.due(at: nil) { draw(last.shown, last.image) }     // what waited shows now
    }

    /// `{"t": "video_ctl", "id", "op": "hint", "audio"}` on the path when it changes; a new path takes sound as on
    private func tellSound() {
        guard hasSound, let link else { return }
        let on = wantsSound
        guard toldSound.map({ $0 != on }) ?? !on else { return }
        toldSound = on
        link.send(["t": "video_ctl", "id": paneID, "op": "hint", "audio": on])
    }

    // MARK: words

    /// Its header (James, #extensions [11637]): "direct" or "via relay", the frames a second and how old the
    /// newest is; else how the path's going.
    var line: String {
        guard let path else {
            return noPath ? ["No direct path to \(MachineNames.shared.name(machine))", IrohPaths.home.problem].compactMap { $0 }.joined(separator: " · ") : "connecting…"
        }
        var parts = [path == .relayed ? "via relay" : "direct", "\(rate.fps) fps"]
        if let age = rate.age { parts.append(Self.age(age)) }
        return parts.joined(separator: " · ")
    }

    /// "0.12 s", "3 s", "2 min"
    static func age(_ seconds: Double) -> String {
        let s = max(0, seconds)
        if s < 10 { return String(format: "%.2g s", s < 0.01 ? 0 : s) }
        if s < 120 { return "\(Int(s)) s" }
        return "\(Int(s / 60)) min"
    }
}

extension VideoFrame.Opened {
    /// What a drawn frame said of itself, without its bytes.
    struct Shown: Equatable {
        let capturedMs: UInt64
        let seq: UInt64
        let width: Int
        let height: Int
    }

    var shown: Shown { Shown(capturedMs: capturedMs, seq: seq, width: width, height: height) }
}

/// The sound's player, held where the reader (off the main thread) can hand it frames.
final class SoundSink: @unchecked Sendable {
    private let lock = NSLock()
    private var held: SoundOutput?

    var output: SoundOutput? {
        get { lock.withLock { held } }
        set { lock.withLock { held = newValue } }
    }
}

/// A video or call pane's key, carried from its open to its session: core's answer never has it.
struct VideoKey: Hashable {
    let raw: Data
    let machine: String

    var key: SymmetricKey { SymmetricKey(data: raw) }
}

extension AppModel {
    /// Opens a pane through core (the hub's opener): a `video` pane by its manifest with a fresh key sealed to
    /// its machine and the open signed by this device; any other as it is.
    func openPane(_ r: PaneRequest, on api: API) async throws -> PaneOpened {
        try await Self.openPane(r, list: {
            let v1 = BoardV1(api)
            guard let ws = try await self.workspaceID(v1) else { throw TerminalProblem("Couldn't find the workspace.") }
            return try await v1.extensions(in: ws)
        }, plain: { try await api.openPane(r) }, video: { try await self.openDirectPane(r, api: api, kind: .video) },
           call: { try await self.openCallPane(r, api: api) }, mayOpen: { self.calls.mayOpen($0) })
    }

    /// By the format a pane's manifest gives it, as last learned from the extensions list (`list`), which is asked
    /// for when it's not known (a layout restored before the list came); a list that doesn't come says why. A plain
    /// open that fails learns the formats again, since the ones kept here can be stale (James's iPad sent Screen
    /// plain, channel 11576 [12421]), and opens as video once if the pane turns out to be; else its failure stands. A
    /// call's pane (docs/dev/calls.md, VOICE-16) names its call and no extension: it opens as a video one does, its key
    /// sealed with kind `call`, and only for a call this device started or joined (CallStore.mayOpen). No extension's
    /// pane is a call any more.
    static func openPane(_ r: PaneRequest, list: () async throws -> [BoardV1.Extension],
                         plain: () async throws -> PaneOpened, video: () async throws -> PaneOpened,
                         call: () async throws -> PaneOpened = { throw TerminalProblem("This app can't open a call here.") },
                         mayOpen: (String) -> Bool = { _ in false }) async throws -> PaneOpened {
        if let id = r.call {
            guard mayOpen(id) else { throw CallNotJoined() }
            return try await call()
        }
        func learned() async throws -> PaneFormat? {
            do { ExtensionPanes.learn(from: try await list()) } catch is CancellationError { throw CancellationError() } catch {
                throw TerminalProblem(LoadFailure.line("Couldn't tell whether it's a video pane", error), cause: error)
            }
            return ExtensionPanes.format(r.ext, r.open)
        }
        var format = ExtensionPanes.format(r.ext, r.open)
        let kept = format != nil
        if !kept { format = try await learned() }
        if format == .video { return try await video() }
        if format == .call { throw TerminalProblem(Self.callsBuiltIn) }
        do { return try await plain() } catch is CancellationError { throw CancellationError() } catch {
            guard kept else { throw error }
            switch try? await learned() {
            case .video?: return try await video()
            case .call?: throw TerminalProblem(Self.callsBuiltIn)
            default: throw error
            }
        }
    }

    /// A step before the open: a connection failure says which step it was; a refusal keeps its own words.
    static func step<T>(_ failed: String, _ run: () async throws -> T) async throws -> T {
        do { return try await run() } catch where LoadFailure(error).offline {
            throw TerminalProblem(LoadFailure.line(failed, error), cause: error)
        }
    }

    /// A video pane (docs/dev/video.md, "Opening one"): its machine (the one asked for, else the one that runs
    /// the extension), a fresh 32-byte key sealed to that machine's confirmed key as a terminal's is with kind
    /// `video`, and the open signed by this device with `open_id`. The key goes on with the answer, to its session.
    /// A call's pane the same, with kind `call`, its open signed for the call rather than an extension's pane
    /// (docs/dev/calls.md; shipwright, 21420 [21519]).
    func openDirectPane(_ r: PaneRequest, api: API, kind: PaneFormat) async throws -> PaneOpened {
        let what = kind == .call ? "a call" : "video"
        let v1 = BoardV1(api)
        guard let ws = try await Self.step("Couldn't find the workspace", { try await workspaceID(v1) }) else {
            throw TerminalProblem("Couldn't find the workspace.")
        }
        IrohPaths.registering(v1, ws: ws)                      // away from home: our relays, as this device
        guard let machine = r.machine ?? ExtensionPanes.machine(for: r.ext) else {
            throw TerminalProblem(r.call == nil ? "No machine runs the \(r.ext) extension now." : "Core didn't say which machine has the call.")
        }
        guard DeviceKey.available else {
            throw TerminalProblem("This device has no key of its own to sign with, so it can't open \(what).")
        }
        let name = MachineNames.shared.name(machine)
        guard let machineKey = try await Self.step("Couldn't get \(name)'s key", { try await sealingKey(machine, v1: v1, ws: ws) }) else {
            throw TerminalProblem("Not opened: \(name)'s key wasn't confirmed on this device.")
        }
        let cipher = TermCipher()
        let sealed = try cipher.sealed(to: machineKey, machine: machine, kind: kind.rawValue)
        let openID = TerminalSigning.openID()
        let target = PaneJSON.any(r.target) as? [String: Any] ?? [:]
        let payload: String
        if let call = r.call {
            payload = try TerminalSigning.callOpenPayload(call: call, target: target, machine: machine, ws: ws, sealedKey: sealed, openID: openID)
        } else {
            payload = try TerminalSigning.paneOpenPayload(ext: r.ext, open: r.open, target: target, machine: machine, ws: ws,
                                                          sealedKey: sealed, openID: openID)
        }
        let signed = try TerminalSigning.sign(payload)
        var opened = try await api.openPane(r, adding: API.PaneAdding(machine: machine, sealedKey: sealed, openId: openID, signed: signed))
        let key = VideoKey(raw: cipher.raw, machine: opened.machine ?? machine)
        if kind == .call { opened.call = key } else { opened.video = key }
        return opened
    }
}
