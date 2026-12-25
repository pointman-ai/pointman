import CoreGraphics
import CryptoKit
import Foundation
import os

// Call panes (docs/dev/call.md; VOICE-10; James, channel 17032 [17048]): sound both ways between this app and the
// node that runs the call, on a direct path only, as a video pane's frames go. Core opens the pane as a video one,
// with a fresh key sealed to the machine with kind `call` and the open signed by this device (Panes/PaneVideo.swift);
// it never hears either way. After `call_attached` every message is a sealed frame, both ways: a binary WebSocket
// message, or on iroh a 4-byte big-endian length then the bytes, an empty one the ping. Each direction counts its
// own seq from 0 under the pane's key: 2 the agents' voices down, 3 the mic up, 4 the call's events down (JSON),
// 5 this app's controls up (JSON). The voices play through a jitter buffer of about 60 ms; the mic is recorded with
// the system's echo cancelling and goes up as Opus (Panes/CallSound.swift). The view is Panes/PaneCallView.swift.
// Shared with the Mac.

/// What the node sends and wants (`opened`'s `call`): `down` the agents' voices, `up` the mic, each one Opus packet of
/// 20 ms a frame.
struct CallInfo: Equatable, Sendable {
    struct Sound: Equatable, Sendable {
        let codec: String
        let rate: Int
        let channels: Int

        /// the only rates Opus takes; the node closes an `opus` pane with any other
        static let opusRates: Set<Int> = [8000, 12000, 16000, 24000, 48000]

        init(codec: String = "opus", rate: Int, channels: Int = 1) {
            self.codec = codec
            self.rate = rate
            self.channels = channels
        }

        /// nil for one this app can't play or record: v1 is Opus at one of its rates, mono or stereo
        init?(_ v: Components.Schemas.PaneCtlFrameOpenedAudio?) {
            guard let v, v.codec == "opus", let rate = v.rate.map(Int.init), Self.opusRates.contains(rate),
                  let channels = v.channels.map(Int.init), (1...2).contains(channels) else { return nil }
            self.init(rate: rate, channels: channels)
        }

        /// samples in one 20 ms packet, each channel
        var frameCount: Int { rate / 50 }
    }

    let down: Sound
    let up: Sound

    init(down: Sound, up: Sound) {
        self.down = down
        self.up = up
    }

    /// nil when `opened` has no `call`, or either way isn't one this app does (stream.proto's PaneCtlFrame.Opened.Call)
    init?(_ c: Components.Schemas.PaneCtlFrameOpenedCall?) {
        guard let c, let down = Sound(c.down), let up = Sound(c.up) else { return nil }
        self.init(down: down, up: up)
    }
}

/// A call's frames on the wire (docs/dev/call.md, "On the direct paths"): the nonce (the direction as a big-endian
/// u32, then the seq as a big-endian u64) ‖ ciphertext ‖ tag, ChaCha20-Poly1305 under the pane's key with no
/// associated data. A sound frame seals `captured_ms ‖ seq ‖ one Opus packet`; an event or a control seals its JSON.
enum CallFrame {
    static let sound: UInt32 = 2
    static let mic: UInt32 = 3
    static let event: UInt32 = 4
    static let control: UInt32 = 5
    /// share frames (docs/dev/call-video.md): this app's own share up, someone else's down for the stage
    static let shareUp: UInt32 = 6
    static let shareDown: UInt32 = 7
    /// a frame bigger than this ends its path: 256 KiB on the share directions, 128 KiB on the rest
    static let most = 128 << 10
    static let mostShare = 256 << 10
    /// captured_ms, seq, share_no, width, height
    static let shareHeader = 8 + 8 + 2 + 2 + 2
    /// the most a share frame's JPEG can be: 256 KiB less the nonce, the header and the tag
    static let mostJPEG = mostShare - 12 - shareHeader - 16
    /// libopus's largest packet, down or up
    static let mostOpus = 4000
    /// a control's JSON, at most
    static let mostControl = 4 << 10
    /// captured_ms, seq
    static let soundHeader = 8 + 8

    /// A sound frame's inside: when its first sample was captured (Unix ms), its seq, and one Opus packet.
    struct Sound: Equatable, Sendable {
        let capturedMs: UInt64
        let seq: UInt64
        let opus: Data
    }

    /// A share frame's inside (call-video.md, "A share frame"): when the device captured it (Unix ms), its seq, which
    /// share (CallShare.no), its size, and one whole JPEG.
    struct Share: Equatable, Sendable {
        let capturedMs: UInt64
        let seq: UInt64
        let no: UInt16
        let width: UInt16
        let height: UInt16
        let jpeg: Data
    }

    struct Unreadable: Error {}

    /// Its nonce's direction and seq, read before any crypto: nil for one too short or too long to be a frame (256 KiB
    /// on the share directions, 128 KiB on the rest).
    static func place(_ wire: Data) -> (direction: UInt32, seq: UInt64)? {
        guard wire.count >= 12 + 16, wire.count <= mostShare else { return nil }
        let direction = UInt32(VideoFrame.number(wire, at: 0, 4))
        guard wire.count <= most || direction == shareUp || direction == shareDown else { return nil }
        return (direction, VideoFrame.number(wire, at: 4, 8))
    }

    /// `plain` sealed as it goes on the wire, under the direction's nonce for `seq`.
    static func seal(_ plain: Data, direction: UInt32, seq: UInt64, key: SymmetricKey) throws -> Data {
        try ChaChaPoly.seal(plain, using: key, nonce: TermCipher.nonce(direction: direction, seq: seq)).combined
    }

    /// What a frame of `direction` seals, once its tag checks under its own nonce.
    static func open(_ wire: Data, direction: UInt32, key: SymmetricKey) throws -> (seq: UInt64, plain: Data) {
        guard let place = place(wire), place.direction == direction else { throw Unreadable() }
        return (place.seq, try ChaChaPoly.open(try ChaChaPoly.SealedBox(combined: wire), using: key))
    }

    /// A sound frame of `direction` (2 down, 3 up), whose inner seq is its nonce's and whose packet is one.
    static func openSound(_ wire: Data, direction: UInt32 = sound, key: SymmetricKey) throws -> Sound {
        let (seq, plain) = try open(wire, direction: direction, key: key)
        guard plain.count > soundHeader, plain.count <= soundHeader + mostOpus, VideoFrame.number(plain, at: 8, 8) == seq else {
            throw Unreadable()
        }
        return Sound(capturedMs: VideoFrame.number(plain, at: 0, 8), seq: seq, opus: Data(plain.dropFirst(soundHeader)))
    }

    /// A sound frame as it goes: the mic's up (3), or the node's down (2) for tests and stand-ins.
    static func sealSound(_ s: Sound, direction: UInt32 = mic, key: SymmetricKey) throws -> Data {
        var plain = Data(capacity: soundHeader + s.opus.count)
        withUnsafeBytes(of: s.capturedMs.bigEndian) { plain.append(contentsOf: $0) }
        withUnsafeBytes(of: s.seq.bigEndian) { plain.append(contentsOf: $0) }
        plain.append(s.opus)
        return try seal(plain, direction: direction, seq: s.seq, key: key)
    }

    /// A share frame of `direction` (7 down, 6 up): its inner seq its nonce's, a share's number (never 0), a size, and
    /// a JPEG's first bytes.
    static func openShare(_ wire: Data, direction: UInt32 = shareDown, key: SymmetricKey) throws -> Share {
        let (seq, plain) = try open(wire, direction: direction, key: key)
        guard plain.count > shareHeader + 2, VideoFrame.number(plain, at: 8, 8) == seq else { throw Unreadable() }
        let no = UInt16(VideoFrame.number(plain, at: 16, 2))
        let width = UInt16(VideoFrame.number(plain, at: 18, 2)), height = UInt16(VideoFrame.number(plain, at: 20, 2))
        let jpeg = Data(plain.dropFirst(shareHeader))
        guard no != 0, width > 0, height > 0, jpeg.starts(with: [0xff, 0xd8]) else { throw Unreadable() }
        return Share(capturedMs: VideoFrame.number(plain, at: 0, 8), seq: seq, no: no, width: width, height: height, jpeg: jpeg)
    }

    /// A share frame as it goes: this app's up (6), or the node's down (7) for tests and stand-ins.
    static func sealShare(_ s: Share, direction: UInt32 = shareUp, key: SymmetricKey) throws -> Data {
        var plain = Data(capacity: shareHeader + s.jpeg.count)
        withUnsafeBytes(of: s.capturedMs.bigEndian) { plain.append(contentsOf: $0) }
        withUnsafeBytes(of: s.seq.bigEndian) { plain.append(contentsOf: $0) }
        withUnsafeBytes(of: s.no.bigEndian) { plain.append(contentsOf: $0) }
        withUnsafeBytes(of: s.width.bigEndian) { plain.append(contentsOf: $0) }
        withUnsafeBytes(of: s.height.bigEndian) { plain.append(contentsOf: $0) }
        plain.append(s.jpeg)
        return try seal(plain, direction: direction, seq: s.seq, key: key)
    }

    /// An event (4) or a control (5): a JSON object.
    static func openJSON(_ wire: Data, direction: UInt32 = event, key: SymmetricKey) throws -> (seq: UInt64, object: [String: Any]) {
        let (seq, plain) = try open(wire, direction: direction, key: key)
        guard let object = (try? JSONSerialization.jsonObject(with: plain)) as? [String: Any] else { throw Unreadable() }
        return (seq, object)
    }

    /// A JSON object sealed for `direction`, its keys sorted so the same object seals the same.
    static func sealJSON(_ object: [String: Any], direction: UInt32 = control, seq: UInt64, key: SymmetricKey) throws -> Data {
        try seal(try JSONSerialization.data(withJSONObject: object, options: [.sortedKeys]), direction: direction, seq: seq, key: key)
    }
}

/// One way's seq, counted from 0 and never used twice: each frame sealed under the pane's key takes the next.
struct CallSeq {
    private(set) var next: UInt64 = 0

    mutating func take() -> UInt64 {
        defer { next += 1 }
        return next
    }
}

// MARK: - what the call says (direction 4)

/// The call as its events tell it (docs/dev/call.md, "Events"): who's in it, who's talking, the captions, what the
/// agents show, and how it ended. Events have no seq of their own here: each shows as it comes. A kind or a field
/// this app doesn't know is passed over.
struct CallRoom: Equatable {
    enum Role: String, Equatable {
        case person, agent
    }

    struct Member: Equatable, Identifiable {
        let handle: String
        var role: Role
        var speaking = false
        /// a hand up, from the call's `floor` (raised by an agent, or another person); this app's own is CallFeed.hand
        var hand = false

        var id: String { handle }
    }

    struct Caption: Equatable, Identifiable {
        let id: String
        let handle: String
        var text: String
        var final: Bool
        /// its final came shorter than what was being heard before: the agent was cut off there (a barge-in)
        var cut = false
    }

    /// what an agent showed mid-call: one block, replaced by another with its id
    struct Shown: Equatable, Identifiable {
        let handle: String?
        let block: JSONValue

        var id: String { block.object?["id"]?.string ?? "" }
    }

    /// something an agent looked up or did mid-call, in words, replaced by another with its id: its start, then its end
    struct Step: Equatable, Identifiable {
        let id: String
        let handle: String
        var text: String
        var done: Bool
        let at: Date
    }

    /// The action view's lines (VOICE-62): steps and what's shown, in the order each first came
    enum Action: Equatable, Identifiable {
        case step(Step), shown(Shown)

        var id: String {
            switch self {
            case .step(let s): "step:" + s.id
            case .shown(let s): "shown:" + s.id
            }
        }
    }

    /// what someone shares (call-video.md, "The `share` event"): their camera, a screen or a video pane, drawn on
    /// the stage from the direction-7 frames under its `no`
    struct Share: Equatable, Identifiable {
        enum Kind: String, Equatable {
            case camera, screen, pane
        }

        let id: String
        let no: UInt16
        let handle: String
        let kind: Kind
        let title: String
    }

    struct Ended: Equatable {
        /// `ended`, `error` or `shutdown`
        let reason: String
        /// who ended it for everyone (with `ended`)
        let by: String?
    }

    /// in the order they joined
    private(set) var members: [Member] = []
    /// in the order each was first heard: the newest last
    private(set) var captions: [Caption] = []
    /// the newest last
    private(set) var shown: [Shown] = []
    private(set) var steps: [Step] = []
    /// the ids of `actions`, in the order each first came
    private var acted: [String] = []
    /// live, in the order each started
    private(set) var shares: [Share] = []
    private(set) var ended: Ended?

    /// captions kept, blocks, and shares (core's own most is a camera and a screen a person, and 4 panes)
    static let mostCaptions = 200
    static let mostShown = 20
    static let mostSteps = 100
    static let mostShares = 16

    /// What an event changes. `flush` is the sound's: it changes nothing here, and its `through` comes back (nil when
    /// it has none) so the player drops what it holds; every other event gives nil.
    @discardableResult
    mutating func take(_ event: [String: Any]) -> Flush? {
        let handle = (event["handle"] as? String).flatMap { $0.isEmpty ? nil : $0 }
        switch event["kind"] as? String {
        case "joined":
            guard let handle else { return nil }
            let role = (event["role"] as? String).flatMap(Role.init) ?? .person
            if let i = members.firstIndex(where: { $0.handle == handle }) { members[i].role = role }
            else { members.append(Member(handle: handle, role: role)) }
        case "left":
            guard let handle else { return nil }
            members.removeAll { $0.handle == handle }
            shares.removeAll { $0.handle == handle }                      // a share ends as its person leaves
        case "members":
            // a replay's first (each path that attaches, voicelab [20416]): the whole list; anyone not in it has left. Who's
            // talking and whose hand is up come after it, in `speaking` and `floor`
            guard let list = event["members"] as? [Any] else { return nil }
            var seen = Set<String>()
            members = list.compactMap { m -> Member? in
                guard let m = m as? [String: Any], let h = m["handle"] as? String, !h.isEmpty, seen.insert(h).inserted else { return nil }
                return Member(handle: h, role: (m["role"] as? String).flatMap(Role.init) ?? .person)
            }
            shares = []                                                     // the replay's `share {on: true}`s follow it
        case "speaking":
            guard let handle, let on = event["on"] as? Bool else { return nil }
            if let i = members.firstIndex(where: { $0.handle == handle }) { members[i].speaking = on }
            else if on { members.append(Member(handle: handle, role: .person, speaking: true)) }     // heard before its joined
        case "caption":
            guard let handle, let id = event["id"] as? String, !id.isEmpty, let text = event["text"] as? String else { return nil }
            let final = event["final"] as? Bool ?? false
            if let i = captions.firstIndex(where: { $0.id == id }) {
                guard !captions[i].final else { return nil }                 // after its final, nothing more
                let before = captions[i].text
                captions[i].text = text
                captions[i].final = final
                captions[i].cut = final && Self.cutShort(text, from: before)
            } else {
                captions.append(Caption(id: id, handle: handle, text: text, final: final))
                if captions.count > Self.mostCaptions { captions.removeFirst(captions.count - Self.mostCaptions) }
            }
        case "block":
            guard case .object(let b)? = PaneJSON.value(event["block"]), let id = b["id"]?.string, !id.isEmpty else { return nil }
            let new = Shown(handle: handle, block: .object(b))
            if let i = shown.firstIndex(where: { $0.id == id }) { shown[i] = new }
            else {
                shown.append(new)
                if shown.count > Self.mostShown { shown.removeFirst(shown.count - Self.mostShown) }
                acted.append(Action.shown(new).id)
            }
        case "step":
            guard let handle, let id = event["id"] as? String, !id.isEmpty else { return nil }
            let text = event["text"] as? String ?? "", done = event["state"] as? String == "end"
            if let i = steps.firstIndex(where: { $0.id == id }) {
                if !text.isEmpty { steps[i].text = text }
                steps[i].done = steps[i].done || done                       // a late start never undoes its end
            } else if !text.isEmpty {
                let at = (event["at"] as? NSNumber).map { Date(timeIntervalSince1970: $0.doubleValue / 1000) } ?? Date()
                let new = Step(id: id, handle: handle, text: text, done: done, at: at)
                steps.append(new)
                if steps.count > Self.mostSteps { steps.removeFirst(steps.count - Self.mostSteps) }
                acted.append(Action.step(new).id)
            }
        case "floor":
            // who has a hand up (the conductor's, VOICE-11): drawn when it says, passed over when it doesn't
            guard let hands = event["hands"] as? [Any] else { return nil }
            let up = Set(hands.compactMap { $0 as? String })
            for i in members.indices { members[i].hand = up.contains(members[i].handle) }
        case "share":
            // on: on the stage (its first frame reached the node, or a replay); off: gone. A `no` takes the place of
            // another share's under it, which can't be live then
            guard let handle, let id = event["id"] as? String, !id.isEmpty, let on = event["on"] as? Bool else { return nil }
            shares.removeAll { $0.id == id }
            guard on, let n = (event["no"] as? NSNumber)?.intValue, (1...Int(UInt16.max)).contains(n),
                  let kind = (event["share"] as? String).flatMap(Share.Kind.init) else { return nil }
            shares.removeAll { $0.no == UInt16(n) }
            shares.append(Share(id: id, no: UInt16(n), handle: handle, kind: kind, title: event["title"] as? String ?? ""))
            if shares.count > Self.mostShares { shares.removeFirst(shares.count - Self.mostShares) }
        case "flush":
            return Flush(through: (event["through"] as? NSNumber).map { $0.uint64Value })
        case "ended":
            ended = Ended(reason: event["reason"] as? String ?? "ended", by: event["by"] as? String)
            shares = []
            hush()
        default:
            break
        }
        return nil
    }

    /// A barge-in: the node dropped the agent's voice through `through` (none: all of it).
    struct Flush: Equatable {
        let through: UInt64?
    }

    /// The final holds less than what was heard before it: the start of it, cut off (voicelab, 17032 [17581]).
    static func cutShort(_ final: String, from partial: String) -> Bool {
        let f = final.trimmingCharacters(in: .whitespaces), p = partial.trimmingCharacters(in: .whitespaces)
        return f.count < p.count && p.hasPrefix(f)
    }

    /// what agents did and showed, the newest last
    var actions: [Action] {
        let all = Dictionary((steps.map(Action.step) + shown.map(Action.shown)).map { ($0.id, $0) }, uniquingKeysWith: { $1 })
        return acted.compactMap { all[$0] }
    }

    /// who's talking now
    var speaking: [String] { members.filter(\.speaking).map(\.handle) }

    /// Nobody's talking: the call's sound stopped here. Ended, nobody's hand is up either.
    mutating func hush() {
        for i in members.indices {
            members[i].speaking = false
            if ended != nil { members[i].hand = false }
        }
    }

    /// What `ended` says in words: who ended it, or why.
    static func words(_ e: Ended, me: String?, name: (String) -> String = { "@" + $0 }) -> String {
        switch e.reason {
        case "error": return "The call ended: something went wrong on its machine."
        case "shutdown": return "The call ended: its machine stopped it."
        default:
            guard let by = e.by else { return "The call ended." }
            return by == me ? "You ended the call." : "\(name(by)) ended the call."
        }
    }
}

// MARK: - the voices' jitter buffer

/// The agents' voices, held about 60 ms before they play (docs/dev/call.md, "The app plays"), so a frame that comes a
/// little late still plays in its place. Packets go in by seq as they're decoded; the player pulls samples as the
/// sound card wants them. One at or below what has played (or was flushed) is dropped. Run dry, it waits until 60 ms
/// are held again. More than `most` held (a burst after a stall), the oldest go. A flush (a barge-in) drops what it
/// holds through that seq. Plain values, so the tests run it without a sound card; the player takes it under a lock.
struct CallJitter {
    /// samples a second, and channels (interleaved)
    let rate: Int
    let channels: Int
    /// held before playing starts, and again after it runs dry
    let target: Int
    /// held at most; past it the oldest go
    let most: Int

    private var queue: [(seq: UInt64, samples: [Float])] = []
    /// the packet playing now, and how far into it
    private var current: (seq: UInt64, samples: [Float], at: Int)?
    /// the last seq played, or flushed: nothing at or below it plays
    private(set) var floor: UInt64?
    private(set) var playing = false
    /// samples (each channel's) held, not counting what's left of the current packet
    private(set) var held = 0
    /// counts, for the call's line and the tests
    private(set) var dropped = 0
    private(set) var underruns = 0

    init(rate: Int, channels: Int = 1, target: Double = 0.06, most: Double = 0.5) {
        self.rate = rate
        self.channels = max(1, channels)
        self.target = Int(Double(rate) * target)
        self.most = Int(Double(rate) * most)
    }

    /// A packet's samples (interleaved): false when it was dropped (old, a copy, or empty).
    @discardableResult
    mutating func put(_ seq: UInt64, _ samples: [Float]) -> Bool {
        guard !samples.isEmpty, floor.map({ seq > $0 }) ?? true, current?.seq != seq,
              !queue.contains(where: { $0.seq == seq }) else {
            dropped += 1
            return false
        }
        let i = queue.firstIndex { $0.seq > seq } ?? queue.endIndex
        queue.insert((seq, samples), at: i)
        held += samples.count / channels
        while held > most, !queue.isEmpty {                                  // far behind: catch up
            let old = queue.removeFirst()
            held -= old.samples.count / channels
            floor = max(floor ?? 0, old.seq)
            dropped += 1
        }
        return true
    }

    /// A barge-in: what's held through `through` goes (all of it without one), and anything older still coming.
    mutating func flush(through: UInt64?) {
        if let through {
            floor = max(floor ?? 0, through)
            if let c = current, c.seq <= through { current = nil }
            let gone = queue.filter { $0.seq <= through }
            queue.removeAll { $0.seq <= through }
            held -= gone.reduce(0) { $0 + $1.samples.count / channels }
        } else {
            if let last = queue.last?.seq ?? current?.seq { floor = max(floor ?? 0, last) }
            queue.removeAll()
            current = nil
            held = 0
        }
        if current == nil, queue.isEmpty { playing = false }
    }

    /// `frames` samples of each channel into `out` (interleaved): what's due, else silence while it fills up.
    mutating func pull(into out: UnsafeMutablePointer<Float>, frames: Int) {
        var written = 0
        let want = frames * channels
        if !playing {
            guard held >= target, !queue.isEmpty else {
                out.update(repeating: 0, count: want)
                return
            }
            playing = true
        }
        while written < want {
            if current == nil {
                guard !queue.isEmpty else {                                  // run dry: silence, and fill up again
                    playing = false
                    underruns += 1
                    break
                }
                let next = queue.removeFirst()
                held -= next.samples.count / channels
                floor = max(floor ?? 0, next.seq)
                current = (next.seq, next.samples, 0)
            }
            guard let c = current else { break }
            let n = min(want - written, c.samples.count - c.at)
            c.samples.withUnsafeBufferPointer { src in
                (out + written).update(from: src.baseAddress! + c.at, count: n)
            }
            written += n
            current = c.at + n >= c.samples.count ? nil : (c.seq, c.samples, c.at + n)
        }
        if written < want { (out + written).update(repeating: 0, count: want - written) }
    }

    /// For tests: `frames` samples of each channel, as an array.
    mutating func pull(_ frames: Int) -> [Float] {
        var out = [Float](repeating: 0, count: frames * channels)
        out.withUnsafeMutableBufferPointer { pull(into: $0.baseAddress!, frames: frames) }
        return out
    }
}

// MARK: - the call's paths

/// One call pane's sound and events: the path it finds and keeps, the voices it plays, the mic it sends, and what
/// the call says. One path at a time, as a video pane's: a mic frame is sealed once and sent on every attached path,
/// which is this one.
@MainActor @Observable
final class CallFeed {
    /// the path, while one's attached
    private(set) var path: TermPath?
    /// none attached for `noPathAfter` since it opened or the last one dropped: it says so, and keeps trying
    private(set) var noPath = false
    /// why the last try at a path didn't attach, each place and its reason (`iroh: no answer in 8 s`), or that the node
    /// sent nowhere to try: on the call's line while there's no path, and in the call log (VOICE-22). nil once one attaches.
    private(set) var pathProblem: String?
    private(set) var info: CallInfo?
    /// what the call's events have said
    private(set) var room = CallRoom()
    /// the mic: off, nothing goes up and no seq is spent
    private(set) var muted = false
    /// this person's hand
    private(set) var hand = false
    /// the sound couldn't start (no microphone, it was refused, the format): why, in a few words
    private(set) var soundProblem: String?
    /// when the first path attached: the call's clock
    private(set) var since: Date?
    /// this person's handle, as the call names them (`viewer.person`): a `floor` without it lowers their hand
    var me: String?
    /// the last action seen in the action view, by id: one after it is new
    var seenAction: String?
    var freshAction: Bool { room.actions.last.map { $0.id != seenAction } ?? false }
    /// the newest picture of each share, by its `no` (call-video.md): someone else's, from direction 7. The stage draws
    /// those the call's `share` events name.
    private(set) var frames: [UInt16: CallShareFrame] = [:]
    /// the share drawn large, by id: the newest to start until someone picks another (nextOnStage)
    private(set) var onStage: String?
    /// the node's `share {on: false}` for a share (CallStore stops one of yours)
    @ObservationIgnored var shareOff: ((String) -> Void)?

    nonisolated let paneID: String
    let machine: String

    static var noPathAfter: Duration = .seconds(10)
    /// the call's log (the sound's category): each try that found no path, and why
    static let log = Logger(subsystem: "ai.aurelio.messageboard", category: "call")
    /// an iroh path gets an empty frame this often, and goes after this long unheard
    static var pingEvery: TimeInterval = 5
    static var silence: TimeInterval = 15
    /// a share of yours resends its newest picture this often until the node says it's on (call-video.md, "A still
    /// screen")
    static var shareResendEvery: Duration = .seconds(1)
    static var ownAddresses: () -> Set<String> = LocalAddresses.mine
    /// the sound card's side: the real one in the apps, a stand-in in tests and keys-smoke (never the microphone there)
    static var makeSound: @MainActor (CallInfo, CallSoundEnds) -> CallSoundIO = { info, ends in CallSound(info, ends: ends) }

    @ObservationIgnored private let key: SymmetricKey
    @ObservationIgnored private let dial: (URL) -> TermSocket
    @ObservationIgnored private let iroh: @Sendable (String, String?) async throws -> TermSocket
    @ObservationIgnored private var direct: DirectInfo?
    @ObservationIgnored private var link: CallSocket?
    @ObservationIgnored private var reading: Task<Void, Never>?
    @ObservationIgnored private var watching: Task<Void, Never>?
    @ObservationIgnored private var attaching: Task<Void, Never>?
    @ObservationIgnored private var noPathClock: Task<Void, Never>?
    @ObservationIgnored private var tries = 0
    @ObservationIgnored private var stopped = false
    /// the node's voices and events, each taken once by seq, whichever path brings it
    @ObservationIgnored private let soundGate = VideoSeqGate()
    @ObservationIgnored private let eventGate = VideoSeqGate()
    /// this app's two ways up
    @ObservationIgnored private var micSeq = CallSeq()
    @ObservationIgnored private var controlSeq = CallSeq()
    /// mute and hand were said by this person: each path that attaches hears where they are now, so one sent on a path
    /// that died on the way still arrives
    @ObservationIgnored private var muteSaid = false
    @ObservationIgnored private var handSaid = false
    @ObservationIgnored private var sound: CallSoundIO?
    @ObservationIgnored private let player = CallPlayerSink()
    /// the share frames down, each taken once by seq whichever path brings it, and decoded off the main thread
    @ObservationIgnored private let shareGate = VideoSeqGate()
    @ObservationIgnored private var shareDecoder: CallShareDecoder?
    /// your shares' way up (6): its seq, the newest picture of each waiting to go (a newer one takes its place), one
    /// frame on the path at a time so the mic is never stuck behind pictures, and each one's newest and when it went
    @ObservationIgnored private var shareSeq = CallSeq()
    @ObservationIgnored private var shareWaiting: [UInt16: CallShareImage] = [:]
    @ObservationIgnored private var shareNewest: [UInt16: CallShareImage] = [:]
    @ObservationIgnored private var shareWent: [UInt16: Date] = [:]
    @ObservationIgnored private var shareTurns: [UInt16] = []
    @ObservationIgnored private var shareSending = false
    @ObservationIgnored private var resending: Task<Void, Never>?

    init(paneID: String, machine: String, key: SymmetricKey,
         dial: @escaping (URL) -> TermSocket = { DirectSocket(url: $0, most: CallFrame.mostShare + 64) },
         iroh: @escaping @Sendable (String, String?) async throws -> TermSocket = { try await IrohPaths.dial(node: $0, relay: $1, .call) }) {
        self.paneID = paneID
        self.machine = machine
        self.key = key
        self.dial = dial
        self.iroh = iroh
    }

    // MARK: from core

    /// `opened`: what the call sends and wants, and where the node can be reached. Sound starts, then the path.
    func opened(_ opened: Components.Schemas.PaneCtlFrameOpened) {
        guard !stopped else { return }
        info = CallInfo(opened.call)
        direct = DirectInfo(opened.direct)
        // nowhere to try until a `direct` control brings somewhere (callprobe, 21260 [22076]: a core that turned the
        // relay away sent none, and the line said only "No direct path")
        if direct == nil { say(opened.direct == nil ? "the node sent no address" : "the node sent no address this app can use") }
        if let info { startSound(info) } else { soundProblem = "This call's sound isn't one this app can play." }
        startNoPathClock()
        attachSoon()
    }

    /// `paneCtl direct`: where the node can be reached now. With no path attached it's tried at once.
    func reachable(_ said: Components.Schemas.PaneCtlFrameDirect) {
        guard !stopped, let info = DirectInfo(said.direct) else { return }
        direct = info
        guard link == nil else { return }
        attaching?.cancel()
        attaching = nil
        tries = 0
        attachSoon()
    }

    /// The pane closed (or this app left): the path, the mic and the voices stop.
    func stop() {
        stopped = true
        attaching?.cancel()
        noPathClock?.cancel()
        reading?.cancel()
        watching?.cancel()
        resending?.cancel()
        link?.close()
        link = nil
        path = nil
        sound?.stop()
        sound = nil
        player.jitter = nil
        shareWaiting = [:]
        shareNewest = [:]
        room.hush()
    }

    /// the call ended for everyone: a pane closed after it isn't opened again
    var ended: Bool { room.ended != nil }

    // MARK: the controls (direction 5)

    /// Mute: no mic goes up and no seq is spent; the node hears `{"kind": "mute", "on"}`.
    func setMuted(_ on: Bool) {
        guard on != muted else { return }
        muted = on
        muteSaid = true
        sound?.muted = on
        sendControl(["kind": "mute", "on": on])
    }

    /// Raise or lower this person's hand: the node hears `{"kind": "hand", "up"}`.
    func setHand(_ up: Bool) {
        guard up != hand else { return }
        hand = up
        handSaid = true
        sendControl(["kind": "hand", "up": up])
    }

    /// A control, sealed once with the next seq, on the path; with none attached it waits for one (`resay`).
    private func sendControl(_ object: [String: Any]) {
        guard !stopped, let link,
              let wire = try? CallFrame.sealJSON(object, direction: CallFrame.control, seq: controlSeq.take(), key: key) else { return }
        link.sendFrame(wire)
    }

    /// A path just attached: where mute and hand are now, if this person ever said (cairn, 17032 [20412]).
    private func resay() {
        if muteSaid { sendControl(["kind": "mute", "on": muted]) }
        if handSaid { sendControl(["kind": "hand", "up": hand]) }
    }

    // MARK: the mic (direction 3)

    /// One Opus packet from the mic: sealed once with the next seq, sent on the path. Muted, with no path, or after the
    /// call ended, it goes nowhere and spends no seq.
    func mic(_ opus: Data, capturedMs: UInt64) {
        guard !stopped, !muted, room.ended == nil, let link, !opus.isEmpty, opus.count <= CallFrame.mostOpus else { return }
        let seq = micSeq.take()
        guard let wire = try? CallFrame.sealSound(CallFrame.Sound(capturedMs: capturedMs, seq: seq, opus: opus), direction: CallFrame.mic, key: key)
        else { return }
        link.sendFrame(wire)
    }

    /// the mic's next seq: how many frames have gone up
    var micSent: UInt64 { micSeq.next }

    // MARK: your shares (direction 6)

    /// One picture of a share of yours (CallStore hands them on from its source): sealed with the next direction-6
    /// seq once the path can take it. Newest wins: while one's on its way, or there's no path, the newest waits and a
    /// newer one takes its place. After the call ended, or one too big for a frame, it goes nowhere.
    func sendShare(jpeg: Data, no: UInt16, width: Int, height: Int, capturedMs: UInt64) {
        guard !stopped, room.ended == nil, no != 0, jpeg.count > 2, jpeg.count <= CallFrame.mostJPEG,
              (1...Int(UInt16.max)).contains(width), (1...Int(UInt16.max)).contains(height) else { return }
        let image = CallShareImage(jpeg: jpeg, width: width, height: height, capturedMs: capturedMs)
        shareWaiting[no] = image
        shareNewest[no] = image
        if !shareTurns.contains(no) { shareTurns.append(no) }             // your own camera shows its live preview, not these
        resendUntilOn()
        sendNextShare()
    }

    /// A share of yours ended: nothing more of it goes up, and it leaves your stage.
    func endShare(_ no: UInt16) {
        shareWaiting[no] = nil
        shareNewest[no] = nil
        shareWent[no] = nil
        shareTurns.removeAll { $0 == no }
        frames[no] = nil
    }

    /// pictures sealed so far: the next direction-6 seq
    var sharesSent: UInt64 { shareSeq.next }

    /// The next waiting picture, the shares taking turns, once the path's done with the last.
    private func sendNextShare() {
        guard !stopped, !shareSending, let link,
              let no = shareTurns.first(where: { shareWaiting[$0] != nil }), let image = shareWaiting.removeValue(forKey: no) else { return }
        shareTurns.removeAll { $0 == no }
        shareTurns.append(no)
        let frame = CallFrame.Share(capturedMs: image.capturedMs, seq: shareSeq.take(), no: no, width: UInt16(image.width),
                                    height: UInt16(image.height), jpeg: image.jpeg)
        guard let wire = try? CallFrame.sealShare(frame, direction: CallFrame.shareUp, key: key) else { return }
        shareSending = true
        shareWent[no] = Date()
        link.sendFrame(wire) { [weak self] in
            Task { @MainActor in
                guard let self, self.link === link else { return }
                self.shareSending = false
                self.sendNextShare()
            }
        }
    }

    /// Each second, a share of yours the node hasn't said is on (its `share {on: true}`) sends its newest again, so a
    /// still screen's first frame that reached the node before core's `call.share` isn't its only one.
    private func resendUntilOn() {
        guard resending == nil else { return }
        let every = Self.shareResendEvery
        resending = Task { [weak self] in
            while !Task.isCancelled {
                try? await Task.sleep(for: every)
                guard let self, !Task.isCancelled, !self.stopped else { return }
                let on = Set(self.room.shares.map(\.no)), now = Date()
                for (no, image) in self.shareNewest where !on.contains(no) && self.shareWaiting[no] == nil {
                    if let went = self.shareWent[no], now.timeIntervalSince(went) < Self.seconds(every) - 0.05 { continue }
                    self.shareWaiting[no] = image
                }
                self.sendNextShare()
                if self.shareNewest.isEmpty {
                    self.resending = nil
                    return
                }
            }
        }
    }

    nonisolated static func seconds(_ d: Duration) -> Double {
        Double(d.components.seconds) + Double(d.components.attoseconds) / 1e18
    }

    // MARK: the stage

    /// The share drawn large: the one picked, else the newest to start.
    var stageShare: CallRoom.Share? {
        room.shares.first { $0.id == onStage } ?? room.shares.last
    }

    /// The next share on the stage (the Mac's key, a tap on one beside it), round to the first after the last.
    func nextOnStage() {
        guard room.shares.count > 1, let now = stageShare, let i = room.shares.firstIndex(of: now) else { return }
        onStage = room.shares[(i + 1) % room.shares.count].id
    }

    /// One share on the stage, by id.
    func putOnStage(_ id: String) {
        guard room.shares.contains(where: { $0.id == id }) else { return }
        onStage = id
    }

    private func decoder() -> CallShareDecoder {
        if let shareDecoder { return shareDecoder }
        let made = CallShareDecoder { [weak self] frame, image in
            Task { @MainActor in self?.show(frame, image) }
        }
        shareDecoder = made
        return made
    }

    /// A decoded picture, as the newest of its share. One for a share the call has said nothing of yet waits here
    /// (a replay's share event and its frame can cross); a share's end takes its picture with it.
    private func show(_ frame: CallFrame.Share, _ image: CGImage) {
        guard !stopped, room.ended == nil else { return }
        if let was = frames[frame.no], was.seq > frame.seq, frame.seq != 0 { return }
        frames[frame.no] = CallShareFrame(image: image, capturedMs: frame.capturedMs, seq: frame.seq,
                                          width: Int(frame.width), height: Int(frame.height))
        if frames.count > CallRoom.mostShares {                            // ones no share ever claimed go first
            let named = Set(room.shares.map(\.no))
            for no in frames.keys where !named.contains(no) && frames.count > CallRoom.mostShares { frames[no] = nil }
        }
    }

    // MARK: the sound card

    private func startSound(_ info: CallInfo) {
        guard sound == nil else { return }
        player.jitter = CallJitterBox(rate: info.down.rate, channels: info.down.channels)
        let ends = CallSoundEnds(player: player, mic: { [weak self] opus, at in
            Task { @MainActor in self?.mic(opus, capturedMs: at) }
        }, failed: { [weak self] why in
            Task { @MainActor in self?.soundProblem = why }
        })
        let made = Self.makeSound(info, ends)
        made.muted = muted
        sound = made
        made.start()
    }

    // MARK: the path

    private func attachSoon(after wait: Duration = .zero) {
        guard !stopped, attaching == nil, link == nil, let direct else { return }
        let attachKey = TermAttach.key(key, .call), id = paneID, dial = dial, iroh = iroh, mine = Self.ownAddresses()
        attaching = Task { [weak self] in
            if wait > .zero { try? await Task.sleep(for: wait) }
            guard !Task.isCancelled else { return }
            let reasons = CallReasons()
            let won = await TermAttach.race(direct, id: id, key: attachKey, .call, mine: mine, dial: dial, iroh: iroh, why: { reasons.add($0) })
            guard let self, !Task.isCancelled else { won?.socket.close(); return }
            self.attaching = nil
            if let won, let socket = won.socket as? CallSocket {
                self.attached(socket, won.path)
            } else {
                won?.socket.close()
                self.failed(reasons.all)
                self.tryAgain()
            }
        }
    }

    /// A try at every place that came to nothing: why, on the call's line and in its log.
    private func failed(_ reasons: [String]) {
        say(reasons.isEmpty ? "nowhere to try" : reasons.joined(separator: " · "), attempt: tries + 1)
    }

    /// Why there's no path, on the call's line and in its log: a try's places, or none to try.
    private func say(_ said: String, attempt n: Int? = nil) {
        if said != pathProblem { pathProblem = said }
        let pane = paneID, machine = machine, tried = n.map { " (try \($0))" } ?? ""
        Self.log.info("CALL \(pane, privacy: .public) no path to \(machine, privacy: .public)\(tried, privacy: .public): \(said, privacy: .public)")
    }

    /// Again after 1, 2 and 4 s, then every 5 s while it's open.
    private func tryAgain() {
        tries += 1
        attachSoon(after: .seconds(min(5, 1 << min(tries - 1, 3))))
    }

    private func attached(_ socket: CallSocket, _ kind: TermPath) {
        guard !stopped, link == nil else { socket.close(); return }
        link = socket
        path = (socket as? RelayAware).map { $0.relayed ? .relayed : .peer } ?? kind
        tries = 0
        noPath = false
        pathProblem = nil
        noPathClock?.cancel()
        noPathClock = nil
        if since == nil { since = Date() }
        resay()                                                          // what was said while no path, or a dying one, had it
        shareSending = false
        sendNextShare()                                                  // your shares' newest, waiting for a path
        let heard = VideoHeard(), key = key, soundGate = soundGate, eventGate = eventGate, player = player
        let shareGate = shareGate, shares = decoder()
        let taken: @Sendable ([String: Any]) -> Void = { [weak self] event in Task { @MainActor in self?.take(event) } }
        reading = Task.detached { [weak self] in
            await Self.read(socket, key: key, soundGate: soundGate, eventGate: eventGate, shareGate: shareGate, shares: shares,
                            player: player, heard: heard, event: taken)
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
                    socket.sendFrame(Data())                      // iroh's ping: an empty frame, answered with one
                    pinged = Date()
                }
            }
        }
    }

    /// One path's frames, off the main thread, until it ends or brings what isn't the node's to send: a frame that
    /// doesn't open under the key with the direction and seq its nonce gives, a direction that's this app's (3, 5, 6),
    /// one over 128 KiB (256 KiB a share frame), or text. That path goes, not the pane. Voices go to the player as they
    /// come; events, each once, to the main thread; share frames to their decoder, the newest of each share.
    nonisolated static func read(_ socket: CallSocket, key: SymmetricKey, soundGate: VideoSeqGate, eventGate: VideoSeqGate,
                                 shareGate: VideoSeqGate, shares: CallShareDecoder, player: CallPlayerSink, heard: VideoHeard,
                                 event: @escaping @Sendable ([String: Any]) -> Void) async {
        while !Task.isCancelled {
            guard let wire = try? await socket.receiveCallFrame() else { return }
            heard.now()
            if wire.isEmpty { continue }                                  // iroh's answer to a ping
            guard let (direction, seq) = CallFrame.place(wire) else { return }
            switch direction {
            case CallFrame.sound:
                guard soundGate.fresh(seq) else { continue }              // another path's copy, or late: unopened
                guard let frame = try? CallFrame.openSound(wire, key: key) else { return }
                if soundGate.take(frame.seq) { player.take(frame) }
            case CallFrame.event:
                guard eventGate.fresh(seq) else { continue }
                guard let (_, object) = try? CallFrame.openJSON(wire, direction: CallFrame.event, key: key) else { return }
                guard eventGate.take(seq) else { continue }
                if object["kind"] as? String == "flush" {                 // the player's at once, not after the main thread
                    player.flush(through: (object["through"] as? NSNumber).map { $0.uint64Value })
                }
                event(object)
            case CallFrame.shareDown:
                guard shareGate.fresh(seq) else { continue }
                guard let frame = try? CallFrame.openShare(wire, key: key) else { return }
                if shareGate.take(frame.seq) { shares.offer(frame) }
            default:
                return                                                    // the app's own directions, or none of a call's
            }
        }
    }

    /// An event the path brought, in the order it came. A `floor` says whose hands are up, this person's too: called
    /// on, theirs comes down.
    private func take(_ event: [String: Any]) {
        guard !stopped else { return }
        let before = room.shares
        room.take(event)
        if room.shares != before { sharesChanged(before, event) }
        if event["kind"] as? String == "floor", let me, let hands = event["hands"] as? [Any] {
            hand = hands.contains { $0 as? String == me }
        }
        if room.ended != nil, let sound {                                 // ended: the mic and voices stop now (cairn, [20412])
            sound.stop()
            self.sound = nil
            player.jitter = nil
        }
    }

    /// What the call's shares are now: a share that ended (its `share {on: false}`, its person leaving, the call
    /// ending) takes its picture with it, and one of yours ends here too. A replay's `members` clears them only for its
    /// `share {on: true}`s to follow: nothing of yours stops for that.
    private func sharesChanged(_ before: [CallRoom.Share], _ event: [String: Any]) {
        let kind = event["kind"] as? String
        if kind != "members" {
            let now = Set(room.shares.map(\.id)), nos = Set(room.shares.map(\.no))
            for gone in before where !now.contains(gone.id) && !nos.contains(gone.no) { frames[gone.no] = nil }
        }
        if kind == "share", event["on"] as? Bool == false, let id = event["id"] as? String { shareOff?(id) }
        if let onStage, !room.shares.contains(where: { $0.id == onStage }), kind != "members" { self.onStage = nil }
    }

    /// The path ended, went silent or brought what doesn't open: look for one again.
    private func lost(_ socket: CallSocket) {
        guard link === socket else { return }
        link = nil
        path = nil
        shareSending = false
        room.hush()                                                      // no path, no voice: no face stays lit
        reading?.cancel()
        watching?.cancel()
        socket.close()
        // ended, its node lets the path go (with no close frame: callprobe, 21420 [21698]) and core closes the pane:
        // nothing to attach to again
        guard room.ended == nil else { return }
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

    #if DEBUG
    /// The call as if a node had said it (keys-smoke's checks and renders, the render tests): events taken as if they
    /// came on a path, and a path shown as attached. Never from a node, and no sound card.
    func stage(_ events: [[String: Any]], info: CallInfo = CallInfo(down: .init(rate: 48000), up: .init(rate: 16000)), since: Date = Date(), fresh: Bool = false) {
        if fresh { room = CallRoom(); seenAction = nil }
        noPathClock?.cancel()
        noPathClock = nil
        noPath = false
        self.info = info
        path = .home
        self.since = since
        for e in events { room.take(e) }
    }

    /// A share's picture as if it had come down (renders, keys-smoke's `share` checks).
    func stageFrame(_ no: UInt16, _ image: CGImage) {
        frames[no] = CallShareFrame(image: image, capturedMs: CallShareJPEG.nowMs(), seq: 1, width: image.width, height: image.height)
    }
    #endif

    // MARK: words

    /// Its header: how long it's been going and how the path's going.
    func line(now: Date = Date()) -> String {
        if let ended = room.ended { return CallRoom.words(ended, me: nil) }
        guard let path else {
            // why each place failed, else why iroh couldn't be tried at all
            return noPath ? ["No direct path to \(MachineNames.shared.name(machine))", pathProblem ?? IrohPaths.home.problem].compactMap { $0 }.joined(separator: " · ")
                : "connecting…"
        }
        var parts: [String] = []
        if let since { parts.append(Self.clock(now.timeIntervalSince(since))) }
        parts.append(path == .relayed ? "via relay" : "direct")
        return parts.joined(separator: " · ")
    }

    /// "0:42", "12:05", "1:02:09"
    static func clock(_ seconds: TimeInterval) -> String {
        let s = max(0, Int(seconds))
        return s >= 3600 ? String(format: "%d:%02d:%02d", s / 3600, s / 60 % 60, s % 60) : String(format: "%d:%02d", s / 60, s % 60)
    }
}

/// The voices' jitter buffer behind a lock: the reader puts packets in from its channel, the sound card pulls from its
/// own, and a flush comes from the reader too.
final class CallJitterBox: Sendable {
    private let state: OSAllocatedUnfairLock<CallJitter>
    let rate: Int
    let channels: Int

    init(rate: Int, channels: Int) {
        state = OSAllocatedUnfairLock(initialState: CallJitter(rate: rate, channels: channels))
        self.rate = rate
        self.channels = max(1, channels)
    }

    func put(_ seq: UInt64, _ samples: [Float]) { state.withLock { _ = $0.put(seq, samples) } }

    func flush(through: UInt64?) { state.withLock { $0.flush(through: through) } }

    /// on the sound card's channel: no allocation, one short lock
    func pull(into out: UnsafeMutablePointer<Float>, frames: Int) {
        state.withLockUnchecked { $0.pull(into: out, frames: frames) }
    }

    var snapshot: CallJitter { state.withLock { $0 } }
}

/// Where the reader hands the voices: decoded off the reader's channel, then into the jitter buffer by seq.
final class CallPlayerSink: @unchecked Sendable {
    private let lock = NSLock()
    private var box: CallJitterBox?
    private var decoder: OpusDecoder?
    private let queue = DispatchQueue(label: "ai.aurelio.messageboard.call.decode", qos: .userInteractive)

    var jitter: CallJitterBox? {
        get { lock.withLock { box } }
        set { lock.withLock { box = newValue; decoder = nil } }
    }

    /// a voice packet, in seq order: decoded on its own queue, then held to play
    func take(_ frame: CallFrame.Sound) {
        queue.async { [self] in
            guard let box = jitter else { return }
            let dec = lock.withLock { () -> OpusDecoder? in
                if decoder == nil { decoder = OpusDecoder(rate: box.rate, channels: box.channels) }
                return decoder
            }
            guard let samples = dec?.decode(frame.opus) else { return }
            box.put(frame.seq, samples)
        }
    }

    /// A barge-in: on the decode queue too, so a packet decoding now can't land after the flush.
    func flush(through: UInt64?) {
        queue.async { [self] in jitter?.flush(through: through) }
    }

    /// waits for what's decoding (tests)
    func settle() { queue.sync {} }
}

/// What the sound card hands back to the call: the player to pull the voices from, the mic's packets, and a failure.
struct CallSoundEnds: Sendable {
    let player: CallPlayerSink
    /// one Opus packet of `up`, and when its first sample was captured (Unix ms)
    let mic: @Sendable (Data, UInt64) -> Void
    let failed: @Sendable (String) -> Void
}

/// The sound card's side of a call: the real one (CallSound), or a stand-in.
@MainActor
protocol CallSoundIO: AnyObject {
    var muted: Bool { get set }
    func start()
    func stop()
}

/// The reasons one try at a call's paths heard, from each place's task.
final class CallReasons: @unchecked Sendable {
    private let lock = NSLock()
    private var said: [String] = []
    func add(_ reason: String) { lock.withLock { said.append(reason) } }
    var all: [String] { lock.withLock { said } }
}

/// A path a call's frames go on once attached: binary both ways (docs/dev/call.md, "On the direct paths").
protocol CallSocket: FrameSocket {
    /// one sealed frame, or an empty one (iroh's ping)
    func sendFrame(_ wire: Data)
    /// one sealed frame, then `sent` once it has gone (or the path ended): a share's next picture waits for it
    func sendFrame(_ wire: Data, sent: @escaping @Sendable () -> Void)
    /// the next frame; throws when the path ends, or when it brings text
    func receiveCallFrame() async throws -> Data
}

extension CallSocket {
    /// a path that can't say when a frame has gone: at once
    func sendFrame(_ wire: Data, sent: @escaping @Sendable () -> Void) {
        sendFrame(wire)
        sent()
    }
}

/// The newest picture of one share, decoded.
struct CallShareFrame {
    let image: CGImage
    let capturedMs: UInt64
    /// its direction-7 seq
    let seq: UInt64
    let width: Int
    let height: Int
}

/// Share frames decoded off the main thread, the newest of each share only: one waits at most per share, and a newer
/// one takes its place.
final class CallShareDecoder: @unchecked Sendable {
    private let lock = NSLock()
    private var waiting: [UInt16: CallFrame.Share] = [:]
    private var busy = false
    private let queue = DispatchQueue(label: "ai.aurelio.messageboard.call.share", qos: .userInitiated)
    private let done: @Sendable (CallFrame.Share, CGImage) -> Void

    init(done: @escaping @Sendable (CallFrame.Share, CGImage) -> Void) { self.done = done }

    func offer(_ frame: CallFrame.Share) {
        let start = lock.withLock { () -> Bool in
            waiting[frame.no] = frame
            if busy { return false }
            busy = true
            return true
        }
        if start { queue.async { self.run() } }
    }

    private func run() {
        while let frame = lock.withLock({ () -> CallFrame.Share? in
            guard let next = waiting.first else {
                busy = false
                return nil
            }
            waiting[next.key] = nil
            return next.value
        }) {
            if let image = VideoDecoder.decode(frame.jpeg) { done(frame, image) }
        }
    }

    /// waits for what's decoding (tests)
    func settle() { queue.sync {} }
}

/// A call's pane refused here: the call wasn't started or joined on this device in this run (CallStore.mayOpen). A
/// call panel a layout brings back (a cold launch, a layout that arrives late, another device's) opens no call and no
/// mic: it says so and offers Join (loupe, 17032 [20398]).
struct CallNotJoined: LocalizedError {
    var errorDescription: String? { "Not joined on this device: start or join the call here to open it." }
}

extension AppModel {
    /// A call's pane (docs/dev/call.md, "Opening one: exactly as a video pane"): its key sealed with kind `call`.
    func openCallPane(_ r: PaneRequest, api: API) async throws -> PaneOpened {
        try await openDirectPane(r, api: api, kind: .call)
    }

    /// what an extension's call pane gets (the voice extension's, before VOICE-16): calls are the apps' own now
    static let callsBuiltIn = "Calls are built into Pointman now: start one with the channel's Call button."
}
