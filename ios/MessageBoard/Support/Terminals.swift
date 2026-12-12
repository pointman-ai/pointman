import CryptoKit
import Foundation
import SwiftUI

// Terminals from the apps (MB-259, MB-265; James, channel 2800 [3738]): an agent's session to watch,
// read-only until "Take the keys", or a shell on a machine. Nothing here is ssh: the bytes go over
// core's stream, or a path of their own once one attaches (Support/TerminalDirect.swift), sealed with a
// key only this app and the machine's node hold. The app makes a fresh
// key, seals it to the machine's vault key with the vault's construction in a domain of its own
// (Support/Secrets.swift; channel 2800 [3956]), and core relays the frames by id without ever being
// able to read them (docs/dev/terminals.md). Owners only, signed by a device that's in. Shared with the Mac; Ghostty draws it (Support/TerminalGhostty.swift)
// in each app's views.

/// Typing into a terminal (a shell, or a session's keys) is on (James, channel 2800 [3955]: "implement
/// all now"; signed opens, MB-269, follow). This is its off switch, without an app update:
/// `-MBTerminalTyping NO`, or `defaults write … MBTerminalTyping -bool NO`, leaves cards and watching.
enum TerminalTyping {
    static var allowed: Bool { UserDefaults.standard.object(forKey: "MBTerminalTyping") as? Bool ?? true }
}

/// What a terminal opens onto: an agent's session (its pane in its node) or a shell in a folder.
struct TerminalTarget: Hashable, Identifiable {
    enum Kind: String { case session, shell }
    let kind: Kind
    let machine: String
    /// a session: the agent (it has one session, whatever channel it's at work in; channel 1018 [5655])
    var handle: String? = nil
    /// a shell: where it starts (the login shell's home when nil)
    var folder: String? = nil
    /// a shell an agent asked for to type in (Panel Control, channel 7347 [7363]): that agent, granted
    /// with the open
    var driver: String? = nil
    /// a shell's layout pane, which core routes an agent's reading and typing by (every shell has one,
    /// [7374]): sent with the open, never signed
    var paneRef: String? = nil
    /// a shell that starts a program instead of a prompt (`nvim .`; EXT-16): the line as the layout's pane
    /// says it, signed with the open, so its title says it too
    var command: String? = nil

    /// What an open sends as its pane's ref: agents find a shell by it. One you open yourself gets a new one
    /// each time, so a terminal of this device's that froze and still holds the old ref in core can't turn
    /// the next open down (409; James, 6653 [7829]); an agent's pane keeps its own, which two devices sharing
    /// a layout open once. A session has none.
    func refForOpen() -> TerminalTarget {
        var t = self
        if kind == .shell, driver == nil || paneRef == nil { t.paneRef = Self.newRef() }
        return t
    }

    /// A shell you opened takes the keys as it opens, so you can type at once; one an agent's pane opened by
    /// itself doesn't, so what you were typing (a reply) never goes into the agent's shell, and a ⌘W meant for
    /// what you were in doesn't close it (panels, 7347 [7867]). A click or tap gives it the keys.
    var takesKeysOnOpen: Bool { kind == .shell && driver == nil }

    /// a fresh `ref` for a shell's pane
    static func newRef() -> String { "ref_" + (0..<8).map { _ in String(format: "%02x", UInt8.random(in: 0...255)) }.joined() }

    var id: String { [kind.rawValue, machine, handle ?? "", folder ?? ""].joined(separator: "|") + (command.map { "|" + $0 } ?? "") }

    static func session(_ handle: String, on machine: String) -> TerminalTarget {
        TerminalTarget(kind: .session, machine: machine, handle: handle)
    }

    /// `command` goes as it is (the device signs that line), and none when it's empty
    static func shell(on machine: String, in folder: String?, driver: String? = nil, paneRef: String? = nil,
                      command: String? = nil) -> TerminalTarget {
        let f = folder?.trimmingCharacters(in: .whitespaces)
        return TerminalTarget(kind: .shell, machine: machine, folder: f?.isEmpty == false ? f : nil, driver: driver, paneRef: paneRef,
                              command: command?.isEmpty == false ? command : nil)
    }

    /// "@shipwright's session on mac-m4", "Shell on nixos · ~/Documents", "nvim . on nixos · ~/Documents"
    var title: String {
        switch kind {
        case .session: return "@\(handle ?? "agent")'s session on \(MachineNames.shared.name(machine))"
        case .shell: return "\(command ?? "Shell") on \(MachineNames.shared.name(machine))" + (folder.map { " · \($0)" } ?? "")
        }
    }

    /// the agent and the machine its title names, each opening its own (MB-660)
    var named: [(name: String, url: URL?)] {
        var out: [(name: String, url: URL?)] = []
        if let handle { out.append((name: "@" + handle, url: Ref.member(handle))) }
        out.append((name: machine, url: Ref.machine(machine)))
        return out
    }

}

/// A terminal's frames: ChaCha20-Poly1305 under a fresh 32-byte key. The nonce is the direction (a
/// big-endian u32: 0 from the app, 1 from the node) and then the frame's seq (a big-endian u64), so
/// no nonce is used twice under one key. A frame's `data` is base64 of ciphertext ‖ tag, with no
/// associated data (channel 2800 [3835], agreed by node and core).
struct TermCipher {
    static let fromApp: UInt32 = 0
    static let fromNode: UInt32 = 1

    let key: SymmetricKey

    init(key: SymmetricKey = SymmetricKey(size: .bits256)) { self.key = key }

    /// the key's 32 bytes, which go to the node sealed
    var raw: Data { key.withUnsafeBytes { Data($0) } }

    static func nonce(direction: UInt32, seq: UInt64) throws -> ChaChaPoly.Nonce {
        var bytes = Data()
        withUnsafeBytes(of: direction.bigEndian) { bytes.append(contentsOf: $0) }
        withUnsafeBytes(of: seq.bigEndian) { bytes.append(contentsOf: $0) }
        return try ChaChaPoly.Nonce(data: bytes)
    }

    func seal(_ plain: Data, seq: UInt64, direction: UInt32 = TermCipher.fromApp) throws -> String {
        let box = try ChaChaPoly.seal(plain, using: key, nonce: Self.nonce(direction: direction, seq: seq))
        return (box.ciphertext + box.tag).base64EncodedString()
    }

    /// Resume's epochs (docs/dev/terminals.md, "Resume"): epoch 0 is the terminal's key, epoch n is
    /// HKDF-SHA256 of it, no salt, info "pointman-term-epoch-v1" ‖ n as a big-endian u32. Each resume
    /// seals under a new one and counts from 0 again, so no nonce is used twice under one key.
    static let epochInfo = Data("pointman-term-epoch-v1".utf8)

    func epoch(_ n: UInt32) -> TermCipher {
        guard n > 0 else { return self }
        var info = Self.epochInfo
        withUnsafeBytes(of: n.bigEndian) { info.append(contentsOf: $0) }
        return TermCipher(key: HKDF<SHA256>.deriveKey(inputKeyMaterial: key, info: info, outputByteCount: 32))
    }

    /// the node's frame opens under this key
    func opens(_ data: String, seq: UInt64) -> Bool { (try? open(data, seq: seq)) != nil }

    func open(_ data: String, seq: UInt64, direction: UInt32 = TermCipher.fromNode) throws -> Data {
        guard let raw = Data(base64Encoded: data), raw.count >= 16 else { throw TerminalProblem("A frame from the node wasn't readable.") }
        let box = try ChaChaPoly.SealedBox(nonce: Self.nonce(direction: direction, seq: seq),
                                           ciphertext: raw.prefix(raw.count - 16), tag: raw.suffix(16))
        return try ChaChaPoly.open(box, using: key)
    }

    /// The terminal key's own domain (channel 2800 [3956], after the review's B1: sealed as a vault
    /// secret, a node's reseal job could be made to hand it over).
    static let keyInfo = Data("pointman terminal v1".utf8)

    /// What the sealed key is for, as associated data: a key sealed for a session can't open a shell, nor
    /// one sealed for a video pane (kind `video`; docs/dev/video.md) a terminal. The machine by its name, as
    /// the node opens it with its own (TYPES-28: the apps keep it by id since TYPES-20).
    static func keyContext(machine: String, kind: String) -> Data {
        Data("\(MachineNames.shared.name(machine))\n\(kind)".utf8)
    }

    /// The key sealed to the machine's vault key: the vault's v1 layout (ephemeral key ‖ nonce ‖
    /// ciphertext ‖ tag, 92 bytes) in the terminal's domain. The node opens it with
    /// `unseal_terminal_key(sealed, key, machine, kind)`.
    func sealed(to machineKey: String, for target: TerminalTarget) throws -> String {
        try sealed(to: machineKey, machine: target.machine, kind: target.kind.rawValue)
    }

    func sealed(to machineKey: String, machine: String, kind: String) throws -> String {
        try VaultSeal.seal(raw, to: machineKey, info: Self.keyInfo, authenticating: Self.keyContext(machine: machine, kind: kind))
    }
}

struct TerminalProblem: LocalizedError {
    let message: String
    init(_ message: String) { self.message = message }
    var errorDescription: String? { message }
}

/// What the app asks core for (`POST /v1/workspaces/{ws}/terminals`).
struct TerminalRequest {
    let target: TerminalTarget
    let cols: Int
    let rows: Int
    let sealedKey: String
    /// a signed open (MB-274): the id it was signed with, and the signature
    var openID: String? = nil
    var signed: SignedRequest? = nil
    /// how long the target's driver may type, in unix seconds (signed with the rest)
    var driverUntil: Int? = nil
}

/// An agent let into a shell (Panel Control, channel 7347 [7363], [7374]): who, reading or typing, and until
/// when. The node holds it and says when it's set, renewed, taken back or runs out; the person grants it
/// with the open (an agent's pane: typing), or later with Let @x read or type, and takes it back.
struct TerminalDriver: Equatable {
    enum Mode: String { case read, type }

    let handle: String
    let until: Date
    var mode: Mode = .type

    /// "@panels is typing", "@panels is reading"
    var words: String { "@\(handle) is \(mode == .type ? "typing" : "reading")" }

    /// an hour, the grant's default; 8 hours at most, as long as a terminal lives
    static let grant: TimeInterval = 3600
    static let most: TimeInterval = 8 * 3600

    /// the grant's end as the node and core take it: unix seconds
    static func until(_ length: TimeInterval = grant, from now: Date = Date()) -> Int {
        Int(now.timeIntervalSince1970 + min(length, most))
    }
}

/// The keys an on-screen key bar sends (Esc, Tab and the arrows); Ctrl is a modifier on the next key.
/// Ghostty encodes them as the program asked (TermKey.ghostty).
enum TermKey: String, CaseIterable, Identifiable {
    case esc, tab, up, down, left, right
    var id: String { rawValue }

    var label: String {
        switch self {
        case .esc: return "Esc"
        case .tab: return "Tab"
        case .up: return "Up"
        case .down: return "Down"
        case .left: return "Left"
        case .right: return "Right"
        }
    }

    /// the arrows draw as symbols; Esc and Tab as words, as on a keyboard
    var symbol: String? {
        switch self {
        case .up: return "arrow.up"
        case .down: return "arrow.down"
        case .left: return "arrow.left"
        case .right: return "arrow.right"
        case .esc, .tab: return nil
        }
    }
}

/// A terminal's frames on core's stream (stream.proto's TermFrame and TermCtlFrame): `term`, its sealed bytes, and
/// `termCtl`, its controls (opened, closed, resize, keys, close…), each by the terminal's id.
enum TermFrame {
    static func term(_ id: String, seq: UInt64, data: String) -> Frame {
        Frame(term: .init(data: data, seq: StreamFrames.text(seq), terminal: .init(id)))
    }

    static func control(_ id: String, _ ctl: Components.Schemas.TermCtlFrame) -> Frame {
        var ctl = ctl
        ctl.terminal = .init(id)
        return Frame(termCtl: ctl)
    }

    /// The app's close, which core records, and its node hears unless the close is sealed for it.
    static func close(_ id: String, _ reason: String) -> Frame { control(id, .init(close: .init(reason: reason))) }

    /// Why it closed, in words: core's and the node's reasons are short codes or a sentence.
    static func reason(_ code: String?) -> String {
        let code = code?.trimmingCharacters(in: .whitespaces) ?? ""
        switch code.lowercased() {
        case "": return "It closed."
        case "idle": return "Closed after 15 minutes with nothing typed or shown."
        case "exited", "exit": return "The shell exited."
        case "not_allowed", "not allowed", "forbidden": return "That machine's node refused it."
        case "no_session", "no pane", "not_found": return "That agent has no session open on its machine."
        case "app", "closed": return "You closed it."
        case "node gone", "node_gone", "node offline", "offline": return "The machine's node went offline."
        case "app gone", "app_gone": return "This device was away for over 30 seconds, so it was closed."
        case "gone": return "It closed while this device was away."
        case "core restarted", "restart": return "The board restarted, so it was closed."
        default: return code.prefix(1).uppercased() + code.dropFirst() + (code.hasSuffix(".") ? "" : ".")
        }
    }

    /// The node closed it because what ran in it ended by itself: the shell exited ("the shell exited (0)")
    /// or the agent's session ended. Not a close you asked for, a drop or an error.
    static func ended(_ code: String?) -> Bool {
        let code = code?.trimmingCharacters(in: .whitespaces).lowercased() ?? ""
        return code == "exited" || code == "exit" || code.hasPrefix("the shell exited") || code == "the agent's session ended"
    }

    /// It ended by itself, and well: the node said its shell exited with 0
    static func clean(_ code: String?) -> Bool {
        code?.trimmingCharacters(in: .whitespaces).lowercased() == "the shell exited (0)"
    }
}

/// A control the app sends a terminal's node: a `termCtl` core relays, or for a signed terminal sealed inside a `term`
/// as JSON (`{"op": "resize", "cols", "rows"}`), which core never sees and stream.proto doesn't carry, so it stays as
/// it was. A driver goes only sealed.
enum TermControl {
    case resize(cols: Int, rows: Int)
    case keys(Bool)
    case close(String)
    /// an agent let in until a time (unix seconds), or taken back
    case driver(handle: String, until: Int, mode: TerminalDriver.Mode)
    case noDriver

    var sealed: [String: Any] {
        switch self {
        case .resize(let cols, let rows): return ["op": "resize", "cols": cols, "rows": rows]
        case .keys(let on): return ["op": "keys", "on": on]
        case .close(let reason): return ["op": "close", "reason": reason]
        case .driver(let handle, let until, let mode): return ["op": "driver", "handle": handle, "until": until, "mode": mode.rawValue]
        case .noDriver: return ["op": "driver", "handle": NSNull()]
        }
    }

    /// As core relays it; nil for one that only goes sealed.
    var ctl: Components.Schemas.TermCtlFrame? {
        switch self {
        case .resize(let cols, let rows): return .init(resize: .init(cols: Int32(clamping: cols), rows: Int32(clamping: rows)))
        case .keys(let on): return .init(keys: .init(on: on))
        case .close(let reason): return .init(close: .init(reason: reason))
        case .driver, .noDriver: return nil
        }
    }
}

/// Where a terminal's frames go when it's open in your own terminal app: the app's end of
/// `pointman attach`'s socket (the Mac's AttachRelay), or a test's fake.
protocol OutsideLink: AnyObject {
    /// attach's first line: the terminal, its key and where the counts are (TerminalSession.handoff), not a frame
    func handoff(_ line: [String: Any])
    /// a terminal's frame, as on the stream
    func send(_ frame: Frame)
    func close()
}

/// The stream to core as terminals and panes use it: a WebSocket to `/v1/stream` with the app's token, the app's hello,
/// then stream.proto's Frames both ways (StreamFrames). Events also come on it; terminals and panes leave them be.
/// `send` queues: frames leave in the order they're sent, which the seq each side checks depends on.
protocol CoreSocket: AnyObject {
    func send(_ frame: Frame)
    func receive() async throws -> Frame
    func close()
    /// Is it still there? A link that doesn't answer within `within` is ended, so its reader finds out.
    @discardableResult func check(within: Duration) async -> Bool
    /// core keeps a shell open while no app looks at it, for its opener to reattach (its welcome's `keepsShells`)
    var keepsShells: Bool { get }
}

extension CoreSocket {
    @discardableResult func check(within: Duration) async -> Bool { true }
    var keepsShells: Bool { false }
}

/// A direct path to a node (TerminalDirect.swift; docs/dev/terminals.md, "Direct paths"): its own JSON lines, which
/// aren't stream.proto's and don't change with it (`term`, `term_ack`, `term_ctl`, a video pane's `video_ctl`, `ping`).
protocol TermSocket: AnyObject {
    func send(_ frame: [String: Any])
    func receive() async throws -> [String: Any]
    func close()
    /// Is it still there? A link that doesn't answer within `within` is ended, so its reader finds out.
    @discardableResult func check(within: Duration) async -> Bool
}

extension TermSocket {
    @discardableResult func check(within: Duration) async -> Bool { true }
}

/// true for the first caller only: a pong and its deadline race, and one answers
final class FirstOnly: @unchecked Sendable {
    private let lock = NSLock()
    private var taken = false

    func take() -> Bool {
        lock.withLock {
            defer { taken = true }
            return !taken
        }
    }
}

final class StreamSocket: CoreSocket {
    private let task: URLSessionWebSocketTask
    private var ping: Task<Void, Never>?
    private(set) var keepsShells = false

    /// Connects and says hello; returns once core welcomes it.
    static func connect(_ api: API, app: String) async throws -> StreamSocket {
        guard var parts = URLComponents(url: api.baseURL.appending(path: "v1/stream"), resolvingAgainstBaseURL: false) else {
            throw TerminalProblem("The board's address isn't one the stream can use.")
        }
        parts.scheme = parts.scheme == "http" ? "ws" : "wss"
        guard let url = parts.url else { throw TerminalProblem("The board's address isn't one the stream can use.") }
        var req = URLRequest(url: url)
        req.setValue("Bearer \(api.token)", forHTTPHeaderField: "Authorization")
        req.timeoutInterval = 20
        let socket = StreamSocket(task: PinnedTrust.session.webSocketTask(with: req))   // a pinned board's key, as the Wire checks it
        socket.task.maximumMessageSize = 1 << 20                    // core's frame limit (stream.md)
        socket.task.resume()
        let version = Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String ?? "0"
        socket.send(StreamFrames.hello(app: app, version: version))
        while true {
            let data: Data
            do { data = try await socket.message() } catch {
                socket.close()
                throw TerminalProblem(StreamSocket.words(error))
            }
            if let refused = StreamFrames.refusal(data) {         // a hello this core can't take, in the old shape
                socket.close()
                throw StreamRefused(message: refused.isEmpty ? "The board turned this app down." : refused)
            }
            guard let frame = StreamFrames.frame(data) else { continue }
            if let welcome = frame.appWelcome {
                socket.keepsShells = welcome.keepsShells ?? false
                socket.keepAlive()
                return socket
            }
            if let error = frame.error {
                socket.close()
                let why = error.message.flatMap { $0.isEmpty ? nil : $0 } ?? "no reason given"
                throw StreamRefused(message: "Core turned the stream down: \(why).")
            }
        }
    }

    private init(task: URLSessionWebSocketTask) { self.task = task }

    /// a ping this often, and the time its pong has: a link that died without a word (a phone's network
    /// change, a wake) is found within about 10 s and the reader reconnects, rather than typing going nowhere
    /// for minutes while it looks live (James, 6653 [7829])
    static var pingEvery: Duration = .seconds(5)
    static var pongWithin: Duration = .seconds(5)

    private func keepAlive() {
        ping = Task { [weak self] in
            while !Task.isCancelled {
                try? await Task.sleep(for: Self.pingEvery)
                guard let self, !Task.isCancelled else { return }
                await self.check(within: Self.pongWithin)
            }
        }
    }

    /// One ping: no pong within `within`, or an error, ends the stream (its reader then says it dropped).
    @discardableResult func check(within: Duration) async -> Bool {
        let first = FirstOnly()
        let ponged = await withCheckedContinuation { (answer: CheckedContinuation<Bool, Never>) in
            task.sendPing { error in if first.take() { answer.resume(returning: error == nil) } }
            Task { try? await Task.sleep(for: within); if first.take() { answer.resume(returning: false) } }
        }
        if !ponged { task.cancel(with: .goingAway, reason: nil) }
        return ponged
    }

    func send(_ frame: Frame) {
        guard let data = StreamFrames.data(frame) else { return }
        task.send(.string(String(decoding: data, as: UTF8.self))) { [task] error in
            if error != nil { task.cancel(with: .goingAway, reason: nil) }     // the reader then says it dropped
        }
    }

    /// The next frame; one that isn't a Frame reads as one of no kind, which every reader skips.
    func receive() async throws -> Frame {
        StreamFrames.frame(try await message()) ?? Frame()
    }

    private func message() async throws -> Data {
        switch try await task.receive() {
        case .string(let text): return Data(text.utf8)
        case .data(let data): return data
        @unknown default: return Data()
        }
    }

    func close() {
        ping?.cancel()
        task.cancel(with: .normalClosure, reason: nil)
    }

    static func words(_ error: Error) -> String {
        if let refused = error as? StreamRefused { return refused.message }
        if let e = error as? URLError {
            switch e.code {
            case .badServerResponse: return "This board doesn't have the stream switched on, so terminals can't open yet."
            case .timedOut: return "The board didn't answer in time."
            default: break
            }
        }
        if (error as NSError).domain == NSPOSIXErrorDomain { return "The connection dropped." }
        return LoadFailure(error).message
    }
}

/// One terminal while it's open: the stream, the key, the frames each way, and what the screen shows
/// (connecting, live, read-only or with the keys, closed and why). `output` feeds Ghostty (TerminalBytes),
/// which hands what's typed to `send`.
@MainActor @Observable
final class TerminalSession: Identifiable {
    enum Phase: Equatable {
        case connecting, opening, live
        /// its node is away (core keeps it 60 s for the node to claim): the view and the key stay, and
        /// nothing is sent until it's resumed (docs/dev/terminals.md, "Resume")
        case away
        case closed(String)

        var isOpen: Bool { if case .closed = self { return false } else { return true } }
    }

    struct Size: Equatable { let cols: Int; let rows: Int }

    nonisolated let id = UUID()
    let target: TerminalTarget
    private(set) var phase: Phase = .connecting
    /// the node takes keys: a shell from the start, a session after "Take the keys"
    private(set) var keysOn: Bool
    /// the agent typing in it now, as the node last said (or as this app just granted)
    private(set) var driver: TerminalDriver?
    /// the grant the open carries, when an agent asked for this shell (unix seconds)
    @ObservationIgnored private var openGrant: Int?
    /// core's id for it, once the open is in
    private(set) var terminalID: String?
    /// a session's pane, as the node said it is (the view draws it at that size)
    private(set) var paneSize: Size?
    private(set) var openedAt: Date?
    /// its shell exited or its agent's session ended (TermFrame.ended): a pane then does what
    /// `app.panes.terminal.on_exit` says (James, 4841 [5609])
    private(set) var ended = false
    private(set) var bytesIn = 0
    private(set) var bytesOut = 0

    /// where the node's bytes go: the terminal's Ghostty session, once its view is made (bytes before that wait)
    @ObservationIgnored var output: ((Data) -> Void)? {
        didSet {
            guard let output, !early.isEmpty else { return }
            early.forEach(output)
            early = []
        }
    }
    @ObservationIgnored private var early: [Data] = []
    /// the terminal's key, and the epoch's it seals with now (the same until a resume)
    @ObservationIgnored private let base: TermCipher
    @ObservationIgnored private var cipher: TermCipher
    /// resumes so far: the epoch it seals under
    private(set) var epoch: UInt32 = 0
    /// the last epoch's key for a moment after a resume: a frame still in flight under it is dropped
    @ObservationIgnored private var lastEpoch: (cipher: TermCipher, until: Date)?
    /// it was live when its node went away (a resume makes it live again, else it's still opening)
    @ObservationIgnored private var liveBeforeAway = false
    @ObservationIgnored private var socket: CoreSocket?
    @ObservationIgnored private var reader: Task<Void, Never>?
    /// how to reach the stream again: core keeps a terminal 30 s after its opener's apps drop off
    @ObservationIgnored private var connect: (() async throws -> CoreSocket)?
    /// core turned the stream down when it came back (this app needs an update): said, and not tried again
    @ObservationIgnored private var refused: StreamRefused?
    /// it dropped and came back: what the node sent in between is lost
    private(set) var reconnected = 0
    /// core's stream is coming back: what's for core waits for it, in order
    @ObservationIgnored private var coreDown = false
    @ObservationIgnored private var forCore: [Frame] = []
    @ObservationIgnored private var awaySince: Date?
    /// asked core for the same shell again after the stream came back (core keeps it): typing waits for the
    /// node's `resumed`, or carries on in this epoch if none comes in time (an older node)
    @ObservationIgnored private var reattaching: Date?
    @ObservationIgnored private var reattachTimer: Task<Void, Never>?
    static var reattachWait: Duration = .seconds(15)
    /// away longer than this, a shell core doesn't keep is closed when the app comes back (core's 30 s)
    static var awayLimit: TimeInterval = 25
    /// core keeps this shell open while no app looks at it (James, 6653 [7829]; its stream's `welcome`)
    private var kept: Bool { target.kind == .shell && socket?.keepsShells == true }
    /// its view is on screen: the node's idle clock counts only frames from the app that open, so a
    /// terminal being watched sends an empty one every 5 minutes (channel 2800 [3954])
    @ObservationIgnored var onScreen = false
    @ObservationIgnored private var heartbeat: Task<Void, Never>?
    static var beat: Duration = .seconds(300)
    @ObservationIgnored private var sendSeq: UInt64 = 0
    /// the node's frames in seq order, from core and the direct path both
    @ObservationIgnored private var order = SeqOrder<FromNode>()
    @ObservationIgnored private var gapTimer: Task<Void, Never>?
    /// how long a frame above the next waits for the gap to fill before it's taken anyway
    static var gapHold: Duration = .seconds(2)
    /// gaps carried past: some of the node's output was lost, and the live line says so
    private(set) var lost = 0
    /// the view's size in cells: the shell is opened at it, and follows it
    @ObservationIgnored private var viewSize: Size?
    /// frames for a terminal id we don't know yet: the node can answer before core's reply arrives
    @ObservationIgnored private var unclaimed: [Frame] = []
    /// input typed before the node said it's open, sent once it has
    @ObservationIgnored private var queued: [Data] = []

    /// opened with this device's signature: its frames carry a tag byte, and its controls (keys,
    /// resize, close) go sealed inside them, where core can't forge them (channel 2800 [4007], [4047])
    let signed: Bool

    /// Opened for your own terminal app (docs/dev/panes.md, "Terminals: built in, or your own"; pm-cli
    /// and loupe, channel 5179 [5194]/[5206]): its name ("Ghostty"). The app then only relays: the node's
    /// frames go unopened to `pointman attach` there (kept here until it connects), and attach's go to
    /// the stream as they come. attach holds the key and does the sealing; core and the node don't change.
    var outsideApp: String?
    /// attach is connected
    private(set) var outsideLinked = false
    @ObservationIgnored private var outside: OutsideLink?
    @ObservationIgnored private var forOutside: [Frame] = []
    /// the highest seq attach sent: the app's own close for it goes after
    @ObservationIgnored private var outsideSeq: UInt64?

    // MARK: direct paths (docs/dev/terminals.md, "Direct paths")

    /// the way its frames go now, for its header: this Mac, home, or via core
    private(set) var path: TermPath = .core
    /// where the node said it can be reached, with `opened` or in a `direct` control after it
    @ObservationIgnored private(set) var direct: DirectInfo?
    /// the attached path, while there is one: frames go on it, and come on it and through core
    @ObservationIgnored private var link: TermSocket?
    @ObservationIgnored private var linkReader: Task<Void, Never>?
    @ObservationIgnored private var linkWatch: Task<Void, Never>?
    @ObservationIgnored private var attaching: Task<Void, Never>?
    /// tries since a path last attached: the next waits 1, 2, 4 … 30 s
    @ObservationIgnored private var attachTries = 0
    /// what was sent on the path and not acked yet
    @ObservationIgnored private var unacked = Unacked()
    /// frames waiting to go on the path while half its window is unacked, in order
    @ObservationIgnored private var waitingForAcks: [Frame] = []
    /// when an ack last took something off (or the path attached): a path is slow while that moves
    @ObservationIgnored private var ackMoved = Date()
    @ObservationIgnored private var ackTimer: Task<Void, Never>?
    @ObservationIgnored private let dial: (URL) -> TermSocket
    /// a stream to the node by its iroh ID and relay (IrohPaths; a test's fake)
    @ObservationIgnored private let iroh: @Sendable (String, String?) async throws -> TermSocket
    /// acks that haven't moved for this long while frames are unacked: the path stalled (a slow path that
    /// keeps acking is slow, not dead; an idle one has nothing unacked, so it stays)
    static var stall: TimeInterval = 5
    /// this device's addresses, to tell whether the terminal's machine is this Mac
    static var ownAddresses: () -> Set<String> = LocalAddresses.mine

    init(_ target: TerminalTarget, cipher: TermCipher = TermCipher(), signed: Bool = false,
         dial: @escaping (URL) -> TermSocket = { DirectSocket(url: $0) },
         iroh: @escaping @Sendable (String, String?) async throws -> TermSocket = { try await IrohPaths.dial(node: $0, relay: $1) }) {
        self.target = target
        self.base = cipher
        self.cipher = cipher
        self.signed = signed
        self.dial = dial
        self.iroh = iroh
        keysOn = target.kind == .shell
    }

    /// Its key, sealed to the machine's (the vault's v1 in the terminal's own domain).
    func sealedKey(to machineKey: String) throws -> String { try base.sealed(to: machineKey, for: target) }

    /// The node's sealed bytes, from core or a path: one from a path is opened there, and its plaintext rides with it.
    private struct FromNode {
        let seq: UInt64
        let data: String
        var plain: Data? = nil
    }

    /// What a signed terminal's frame starts with: keystrokes, or a control as JSON.
    static let keysTag: UInt8 = 0x00
    static let controlTag: UInt8 = 0x01

    var isLive: Bool { phase == .live }
    var isOpen: Bool { phase.isOpen }

    /// Opens it: the stream first, so nothing the node sends is missed, then core's POST with the key
    /// sealed to the machine (`sealedKey(to:)`), and its signature when it's signed.
    func start(socket connect: @escaping () async throws -> CoreSocket,
               open: @escaping (TerminalRequest) async throws -> String,
               sealedKey sealed: String, openID: String? = nil, signature: SignedRequest? = nil,
               driverUntil: Int? = nil) async {
        openGrant = target.driver == nil ? nil : driverUntil
        do {
            phase = .connecting
            let socket = try await connect()
            guard phase.isOpen else { socket.close(); return }      // closed while connecting
            self.socket = socket
            self.connect = connect
            reader = Task { [weak self] in await self?.read(socket) }
            let size = await sizeFromView()
            phase = .opening
            let id = try await open(TerminalRequest(target: target, cols: size.cols, rows: size.rows, sealedKey: sealed,
                                                    openID: openID, signed: signature, driverUntil: openGrant))
            terminalID = id
            if let handle = target.driver, let until = openGrant {         // until the node says otherwise
                driver = TerminalDriver(handle: handle, until: Date(timeIntervalSince1970: TimeInterval(until)))
            }
            guard phase.isOpen else {                                // ended while core was opening it
                socket.send(TermFrame.close(id, "app"))
                Task { try? await Task.sleep(for: .milliseconds(300)); socket.close() }
                return
            }
            let waiting = unclaimed
            unclaimed = []
            for frame in waiting { take(frame, for: id) }
        } catch is CancellationError {
            finish("You closed it.")
        } catch {
            finish(StreamSocket.words(error))
        }
    }

    /// The terminal's size in cells, as its Ghostty surface measures it. The first one lets the open go; a shell
    /// follows the rest.
    func resized(cols: Int, rows: Int) {
        guard cols > 0, rows > 0 else { return }
        let size = Size(cols: cols, rows: rows)
        guard size != viewSize else { return }
        let first = viewSize == nil
        viewSize = size
        if !first, isLive, target.kind == .shell {
            // a session's pane is the agent's: it keeps its size, and the view draws it at that
            control(.resize(cols: cols, rows: rows))
        }
    }

    /// Typed bytes, sealed and sent: only with the keys, and only once the node is attached.
    func send(_ bytes: Data) {
        guard keysOn, phase.isOpen, !bytes.isEmpty else { return }
        guard isLive, terminalID != nil, socket != nil, reattaching == nil else {
            queued.append(bytes)
            return
        }
        seal(signed ? Data([Self.keysTag]) + bytes : bytes, counting: bytes.count)
    }

    /// One frame to the node, next in seq: typed bytes, a signed terminal's control, or the
    /// heartbeat's nothing (no tag: empty is the keepalive either way).
    private func seal(_ bytes: Data, counting typed: Int = 0) {
        guard isLive, reattaching == nil, let id = terminalID, socket != nil || link != nil else { return }
        do {
            let data = try cipher.seal(bytes, seq: sendSeq)
            put(TermFrame.term(id, seq: sendSeq, data: data))
            sendSeq += 1
            bytesOut += typed
        } catch {
            finish("A frame couldn't be sealed.")
        }
    }

    /// "Take the keys" on a session (only its opener may), and back.
    func takeKeys(_ on: Bool = true) {
        guard target.kind == .session, terminalID != nil, phase.isOpen else { return }
        keysOn = on
        control(.keys(on))
    }

    /// A shell this device opened, signed, can be handed to an agent: the grant is a sealed control, so
    /// core can't make one.
    var canHandOver: Bool { signed && target.kind == .shell && isLive && outsideApp == nil }

    /// Let @x read, or type, for an hour (channel 7347 [7363], [7374]).
    func hand(to handle: String, _ mode: TerminalDriver.Mode, for length: TimeInterval = TerminalDriver.grant) {
        guard canHandOver else { return }
        let until = TerminalDriver.until(length)
        control(.driver(handle: handle, until: until, mode: mode))
        driver = TerminalDriver(handle: handle, until: Date(timeIntervalSince1970: TimeInterval(until)), mode: mode)
    }

    /// Take back: the agent stops typing here at once.
    func takeBack() {
        guard signed, isLive, driver != nil else { return }
        control(.noDriver)
        driver = nil
    }

    /// Closes it from the app: the node and core hear, then the stream goes.
    func close() {
        guard phase.isOpen else { return }
        if outsideApp != nil {                           // attach sealed with the counts after ours
            if let last = outsideSeq { sendSeq = max(sendSeq, last + 1) }
            outside?.close()
            outside = nil
        }
        if let id = terminalID, let socket {
            if signed, isLive { control(.close("app")) }                       // the node's, sealed
            socket.send(TermFrame.close(id, "app"))                           // and core's, so it records it
            let link = link
            self.link = nil                                                     // finish leaves it to go after
            Task { try? await Task.sleep(for: .milliseconds(300)); socket.close(); link?.close() }   // after the close has gone
        } else if phase != .opening {
            socket?.close()
        }                                                // opening: start() sends the close once core answers
        finish("You closed it.")
    }

    // MARK: - the stream

    /// the view's first size, or 80 × 24 if it hasn't laid out within 1.5 s
    private func sizeFromView() async -> Size {
        for _ in 0..<30 where viewSize == nil { try? await Task.sleep(for: .milliseconds(50)) }
        return viewSize ?? Size(cols: 80, rows: 24)
    }

    private func read(_ socket: CoreSocket) async {
        while !Task.isCancelled {
            let frame: Frame
            do { frame = try await socket.receive() } catch {
                guard phase.isOpen, !Task.isCancelled else { return }
                coreDown = true
                if terminalID != nil, let again = await reconnect() {
                    coreDown = false
                    let waiting = forCore
                    forCore = []
                    waiting.forEach(again.send)
                    reader = Task { [weak self] in await self?.read(again) }
                    if kept { reattach() }                       // frames went past while it was down
                } else if let refused {
                    finish(refused.message)
                } else {
                    finish(openedAt == nil ? StreamSocket.words(error) : "The connection dropped.")
                }
                return
            }
            if let error = frame.error {
                finish("Core closed the stream: \(error.message.flatMap { $0.isEmpty ? nil : $0 } ?? "no reason given").")
                return
            }
            guard frame.term != nil || frame.termCtl != nil else { continue }   // events, gaps, panes: not the terminal's
            if let mine = terminalID {
                take(frame, for: mine)
            } else if unclaimed.count < 512 {
                unclaimed.append(frame)
            }
        }
    }

    /// The app went to the background (the iPhone suspends its sockets).
    func wentAway() { awaySince = Date() }

    /// Back: within 25 s the stream comes back by itself (`reconnect`), and it's asked at once whether it's
    /// still there, since a phone's suspended socket can look open and be dead (James, 6653 [7829]); after
    /// 25 s core has closed it ("app gone", 30 s), and no one is left to say so, so it's closed here too.
    /// A shell core keeps is never closed here for being away: a dead stream comes back and reattaches.
    func cameBack() {
        defer { awaySince = nil }
        guard let since = awaySince, phase.isOpen else { return }
        guard !kept, Date().timeIntervalSince(since) > Self.awayLimit else {
            Task { [socket] in await socket?.check(within: .seconds(2)) }
            return
        }
        socket?.close()
        finish(TermFrame.reason("app gone"))
    }

    /// The stream again after a drop (a phone's blip, a network change), within the 30 s core holds
    /// the terminal for: three tries, 1, 3 and 8 s apart; for about 2 min when core keeps the shell.
    private func reconnect() async -> CoreSocket? {
        guard let connect else { return nil }
        for wait in kept ? [1.0, 3.0, 8.0, 15, 30, 30, 30] : [1.0, 3.0, 8.0] {
            try? await Task.sleep(for: .seconds(wait))
            guard phase.isOpen else { return nil }
            do {
                let socket = try await connect()
                guard phase.isOpen else { socket.close(); return nil }
                self.socket = socket
                reconnected += 1
                return socket
            } catch let no as StreamRefused {
                refused = no                                     // asking again won't change its answer
                return nil
            } catch {
                continue
            }
        }
        return nil
    }

    /// A terminal's frame from core: this one's only.
    private func take(_ frame: Frame, for id: String) {
        if let term = frame.term, term.terminal?.id == id {
            guard let seq = StreamFrames.number(term.seq), let data = term.data else { return }
            take(FromNode(seq: seq, data: data))
        } else if let ctl = frame.termCtl, ctl.terminal?.id == id {
            take(ctl)
        }
    }

    private func take(_ bytes: FromNode) {
        guard phase.isOpen else { return }
        if bytes.plain == nil, let last = lastEpoch, Date() < last.until,
           !cipher.opens(bytes.data, seq: bytes.seq), last.cipher.opens(bytes.data, seq: bytes.seq) {
            return                                        // sealed before the resume: dropped
        }
        order.offer(bytes.seq, bytes).forEach(takeInOrder)
        saySkipped()
        holdForGap()
    }

    private func take(_ ctl: Components.Schemas.TermCtlFrame) {
        guard phase.isOpen else { return }
        if let opened = ctl.opened, direct == nil, let info = DirectInfo(opened.direct) {
            direct = info
            attachSoon()
        }
        if let d = ctl.direct {
            // the node's word on its paths comes through core, so it can come after this app attached again:
            // a path goes by its own signals only (a close, the ack stall, the cap; loupe, 6653 [6737]). Where
            // it can be reached can come after `opened` too, once iroh is up (ttydirect, 7347 [7527])
            if let info = DirectInfo(d.direct), info != direct { reachable(info) }
            return
        }
        if ctl.away != nil { nodeAway() }
        if let r = ctl.resumed, let n = r.epoch, let epoch = UInt32(exactly: n) { resumed(epoch, screen: r.screen == true) }
        if let d = ctl.driver {                           // the node's word on who types: set, renewed, gone
            let mode = BoardV1.word(d.mode, "DRIVER_MODE_").flatMap(TerminalDriver.Mode.init) ?? .type
            driver = d.agent?.name.flatMap { h in d.until.map { TerminalDriver(handle: h, until: $0, mode: mode) } }
            return
        }
        if outsideApp != nil {
            relay(Frame(termCtl: ctl))
            return
        }
        if let o = ctl.opened, phase != .away {
            opened(o.cols.flatMap { c in o.rows.map { Size(cols: Int(c), rows: Int($0)) } })
        } else if ctl.closed != nil || ctl.close != nil {
            let reason = ctl.closed?.reason ?? ctl.close?.reason
            socket?.close()
            finish(TermFrame.reason(reason), ended: endedByItself(reason))
        }
    }

    /// The node's next frame, in seq order whichever path it came by: opened here, or passed to attach.
    private func takeInOrder(_ bytes: FromNode) {
        guard phase.isOpen else { return }
        if outsideApp != nil {
            relay(TermFrame.term(terminalID ?? "", seq: bytes.seq, data: bytes.data))
        } else {
            do {
                let plain = try bytes.plain ?? cipher.open(bytes.data, seq: bytes.seq)
                bytesIn += plain.count
                if phase == .opening { opened(nil) }           // output means it's attached
                deliver(plain)
            } catch {
                finish("A frame didn't open with this terminal's key, so it was closed.")
                return
            }
        }
        ackSoon()
    }

    /// A frame above the next waits for the gap to fill from the other path, then is taken anyway: what
    /// was in flight through core when a path attached comes after the path's first frames.
    private func holdForGap() {
        guard order.holding, gapTimer == nil else { return }
        gapTimer = Task { [weak self] in
            try? await Task.sleep(for: Self.gapHold)
            guard let self, !Task.isCancelled else { return }
            self.gapTimer = nil
            self.order.skipGap().forEach(self.takeInOrder)
            self.saySkipped()
            self.holdForGap()
        }
    }

    /// A gap carried past (here, or when too much was held): say so, and have a shell redraw, since a
    /// full-screen program's screen may now be wrong. A resize to the size it has signals nothing, so it
    /// goes one row smaller and back.
    private func saySkipped() {
        guard order.skipped > lost else { return }
        lost = order.skipped
        guard target.kind == .shell, outsideApp == nil, isLive, let size = viewSize, size.rows > 1 else { return }
        control(.resize(cols: size.cols, rows: size.rows - 1))
        control(.resize(cols: size.cols, rows: size.rows))
    }

    private func opened(_ size: Size?) {
        if phase != .live {
            phase = .live
            if openedAt == nil { openedAt = Date() }
        }
        if heartbeat == nil {
            heartbeat = Task { [weak self] in
                while !Task.isCancelled {
                    try? await Task.sleep(for: Self.beat)
                    guard let self, !Task.isCancelled else { return }
                    if self.onScreen, self.outsideApp == nil { self.seal(Data()) }
                }
            }
        }
        if target.kind == .session, let size { paneSize = size }
        let waiting = queued
        queued = []
        waiting.forEach(send)
    }

    private func deliver(_ data: Data) {
        if let output { output(data) } else if early.count < 4096 { early.append(data) }
    }

    /// A control to the node: sealed inside a frame for a signed terminal, else as core relays it.
    private func control(_ c: TermControl) {
        guard let id = terminalID else { return }
        if signed {
            guard let body = try? JSONSerialization.data(withJSONObject: c.sealed, options: [.sortedKeys]) else { return }
            seal(Data([Self.controlTag]) + body)
        } else if let ctl = c.ctl {
            put(TermFrame.control(id, ctl))
        }
    }

    // MARK: - direct paths

    /// A frame to the node: on the attached path, else through core. A `term` sent on the path is kept
    /// until the node acks it. While half the window is unacked, frames wait their turn for acks.
    private func put(_ frame: Frame) {
        guard let link, let line = DirectLine.line(frame) else {
            toCore(frame)
            return
        }
        guard waitingForAcks.isEmpty, !unacked.half else {
            waitingForAcks.append(frame)
            return
        }
        link.send(line)
        if let term = frame.term, let seq = StreamFrames.number(term.seq) {
            unacked.add(seq, frame)
            if unacked.full { dropLink() }
        }
    }

    /// A frame for core: now, or once its stream is back if it's coming back.
    private func toCore(_ frame: Frame) {
        if coreDown {
            if forCore.count < 4096 { forCore.append(frame) }
        } else {
            socket?.send(frame)
        }
    }

    /// The node acked up to `seq`: what waited for room goes now.
    private func acked(through seq: UInt64) {
        guard seq < sendSeq else { return }              // above what was sent: forged on the way
        let before = unacked.frames.count
        unacked.acked(through: seq)
        if unacked.frames.count < before { ackMoved = Date() }
        let waiting = waitingForAcks
        waitingForAcks = []
        waiting.forEach(put)
    }

    /// Looks for a path of its own: this Mac's listener first (it fails at once when no node listens
    /// there), then the machine's addresses and iroh together (iroh gets longer: a relay takes a moment).
    /// The first to attach takes the frames.
    private func attachSoon(after wait: Duration = .zero) {
        guard attaching == nil, link == nil, phase.isOpen, phase != .away, let direct, let id = terminalID else { return }
        let key = TermAttach.key(cipher.key), dial = dial, iroh = iroh
        attaching = Task { [weak self] in
            if wait > .zero { try? await Task.sleep(for: wait) }
            guard !Task.isCancelled else { return }
            let won = await TermAttach.race(direct, id: id, key: key, mine: Self.ownAddresses(), dial: dial, iroh: iroh)
            guard let self, !Task.isCancelled else { won?.socket.close(); return }
            self.attaching = nil
            if let won { self.attached(won.socket, won.path) } else { self.tryAgain() }
        }
    }

    /// Where the node can be reached, said again after `opened`: it takes the place of what `opened` said.
    /// With no path attached, it's tried at once, iroh too, rather than after the wait between tries; an
    /// attached path stays, and the next try after it drops goes by this.
    private func reachable(_ info: DirectInfo) {
        direct = info
        guard link == nil else { return }
        attaching?.cancel()
        attaching = nil
        attachTries = 0
        attachSoon()
    }

    private func attached(_ socket: TermSocket, _ kind: TermPath) {
        guard phase.isOpen, link == nil else { socket.close(); return }
        link = socket
        path = (socket as? RelayAware).map { $0.relayed ? .relayed : .peer } ?? kind
        attachTries = 0
        ackMoved = Date()
        let pending = forCore                            // still queued for core: first, and kept for a resend
        forCore = []
        pending.forEach(put)
        linkReader = Task { [weak self] in await self?.readLink(socket) }
        linkWatch = Task { [weak self] in                 // acks that stop moving: the path stalled
            while !Task.isCancelled {
                try? await Task.sleep(for: .seconds(1))
                guard let self, !Task.isCancelled, self.link === socket else { return }
                if let iroh = socket as? RelayAware {           // iroh may punch through after a relayed start
                    let now: TermPath = iroh.relayed ? .relayed : .peer
                    if self.path != now { self.path = now }
                }
                if let oldest = self.unacked.oldest, Date().timeIntervalSince(max(oldest, self.ackMoved)) > Self.stall {
                    self.dropLink()
                }
            }
        }
    }

    /// Again after 1, 2, 4, 8, 16, then every 30 s, while it's open.
    private func tryAgain() {
        attachTries += 1
        attachSoon(after: .seconds(min(30, 1 << min(attachTries - 1, 5))))
    }

    private func readLink(_ socket: TermSocket) async {
        while !Task.isCancelled {
            let frame: [String: Any]
            do { frame = try await socket.receive() } catch {
                if link === socket { dropLink() }
                return
            }
            guard link === socket, phase.isOpen else { return }
            guard let id = terminalID, frame["id"] as? String == id else { continue }
            switch frame["t"] as? String {
            case "term":
                // the cleartext around a frame can be forged on the network: one that doesn't open drops
                // this path, not the terminal, and it's opened once, here
                guard let seq = DirectLine.seq(frame), let data = frame["data"] as? String,
                      let plain = try? cipher.open(data, seq: seq) else {
                    dropLink()
                    return
                }
                take(FromNode(seq: seq, data: data, plain: plain))
            case "term_ack":
                if let seq = DirectLine.seq(frame) { acked(through: seq) }
            default:
                continue                                // the node's controls come through core
            }
        }
    }

    /// The path went (closed, stalled, too much unacked, or the node says it has none): its unacked
    /// frames go again through core before anything new, and it looks for a path again.
    private func dropLink() {
        guard let gone = link else { return }
        link = nil
        linkReader?.cancel()
        linkWatch?.cancel()
        ackTimer?.cancel()
        ackTimer = nil
        gone.close()
        path = .core
        for frame in unacked.takeAll() + waitingForAcks { toCore(frame) }
        waitingForAcks = []
        tryAgain()
    }

    /// The highest seq taken in order, to the node on the path, within 100 ms of taking frames (the
    /// protocol asks for at least every 200 ms while they come). Never through core.
    private func ackSoon() {
        guard link != nil, ackTimer == nil else { return }
        ackTimer = Task { [weak self] in
            try? await Task.sleep(for: .milliseconds(100))
            guard let self, !Task.isCancelled else { return }
            self.ackTimer = nil
            if let link = self.link, let id = self.terminalID, let seq = self.order.last {
                link.send(["t": "term_ack", "id": id, "seq": seq])
            }
        }
    }

    /// The same shell again after the stream came back: core asks the node, which moves to its next epoch
    /// and answers `resumed` with the screen (ttydirect, 6653 [7833]); core says `closed` "gone" if it no
    /// longer has it. Typing waits meanwhile, and carries on in this epoch if no word comes (an older node).
    private func reattach() {
        guard let id = terminalID, phase.isOpen, let socket else { return }
        reattaching = Date()
        socket.send(TermFrame.control(id, .init(reattach: .init())))
        reattachTimer?.cancel()
        reattachTimer = Task { [weak self] in
            try? await Task.sleep(for: Self.reattachWait)
            guard let self, !Task.isCancelled, self.reattaching != nil else { return }
            self.reattaching = nil
            let waiting = self.queued
            self.queued = []
            waiting.forEach(self.send)
        }
    }

    // MARK: - resume (docs/dev/terminals.md, "Resume")

    /// Its node went, and core keeps the terminal 60 s for it: the view and the key stay, nothing is sent
    /// (typing waits), and the path goes without sending its unacked again, since the node counts from 0
    /// when it's back.
    private func nodeAway() {
        guard phase.isOpen, phase != .away else { return }
        liveBeforeAway = phase == .live
        phase = .away
        leaveLink()
    }

    /// Its node is back and claimed it under epoch `n`: that epoch's key from now on and counts from 0 each
    /// way, what was typed meanwhile sent, and a path of its own looked for again with the epoch's attach
    /// key. A frame still in flight under the last epoch is dropped for a moment rather than closing it.
    private func resumed(_ n: UInt32, screen: Bool = false) {
        guard phase.isOpen, n != epoch else { return }
        reattaching = nil
        reattachTimer?.cancel()
        // the node's snapshot of the screen comes next, as the new epoch's first frames: drawn on a reset
        // emulator, not over what was there (ttydirect, 6653 [7833])
        if screen { deliver(Data("\u{1b}c".utf8)) }
        let wasLive = phase == .away ? liveBeforeAway : phase == .live
        lastEpoch = (cipher, Date().addingTimeInterval(10))
        cipher = base.epoch(n)
        epoch = n
        sendSeq = 0
        order = SeqOrder()
        gapTimer?.cancel()
        gapTimer = nil
        leaveLink()
        forCore.removeAll { $0.term != nil }                    // sealed under the last epoch
        phase = wasLive ? .live : .opening
        if wasLive {
            if target.kind == .session { control(.keys(keysOn)) }
            else if let size = viewSize { control(.resize(cols: size.cols, rows: size.rows)) }   // it may have changed meanwhile
            let waiting = queued
            queued = []
            waiting.forEach(send)
        }
        attachTries = 0
        attachSoon()
    }

    /// The path goes as it is: what it carried belongs to an epoch that's over.
    private func leaveLink() {
        attaching?.cancel()
        attaching = nil
        guard let gone = link else { return }
        link = nil
        linkReader?.cancel()
        linkWatch?.cancel()
        ackTimer?.cancel()
        ackTimer = nil
        gone.close()
        _ = unacked.takeAll()
        waitingForAcks = []
        path = .core
    }

    // MARK: - your own terminal app

    /// A frame from the node, for attach: as it came, or kept until attach connects.
    private func relay(_ frame: Frame) {
        if frame.term != nil || frame.termCtl?.opened != nil { if phase == .opening { opened(nil) } }
        if let outside { outside.send(frame) } else if forOutside.count < 4096 { forOutside.append(frame) }
        if let ctl = frame.termCtl, ctl.closed != nil || ctl.close != nil {
            let reason = ctl.closed?.reason ?? ctl.close?.reason
            socket?.close()
            outside?.close()
            finish(TermFrame.reason(reason), ended: endedByItself(reason))
        }
    }

    /// The line attach gets first: the terminal, its key, and where the counts are.
    func handoff(cols: Int = 120, rows: Int = 40) -> [String: Any]? {
        guard let id = terminalID else { return nil }
        // kind lets attach take a session's keys (Ctrl-] k); machine and handle title its window (pm-cli, [5344])
        var line: [String: Any] = ["v": 2, "terminal": id, "key": base.raw.base64EncodedString(), "epoch": epoch, "signed": signed,
                                   "seq_up": sendSeq, "cols": cols, "rows": rows, "kind": target.kind.rawValue,
                                   "machine": target.machine]
        if let handle = target.handle { line["handle"] = handle }
        return line
    }

    /// attach connected: it gets the key line, then what the node sent so far, then the rest live.
    func link(_ outside: OutsideLink, cols: Int = 120, rows: Int = 40) {
        guard phase.isOpen, outsideApp != nil, let first = handoff(cols: cols, rows: rows) else {
            outside.close()
            return
        }
        self.outside = outside
        outsideLinked = true
        outside.handoff(first)
        let waiting = forOutside
        forOutside = []
        waiting.forEach(outside.send)
    }

    /// A frame from attach, for the node through core: this terminal's only, `term` and `termCtl`.
    func fromOutside(_ frame: Frame) {
        guard phase.isOpen, outside != nil, let id = terminalID else { return }
        if let term = frame.term, term.terminal?.id == id {
            if let seq = StreamFrames.number(term.seq) { outsideSeq = max(outsideSeq ?? seq, seq) }
            put(frame)
        } else if let ctl = frame.termCtl, ctl.terminal?.id == id {
            if ctl.close != nil {
                if let line = DirectLine.line(frame) { link?.send(line) }
                socket?.send(frame)                      // core's too, so it records it
                outside?.close()
                finish("Closed in \(outsideApp ?? "your terminal").")
            } else {
                put(frame)
            }
        }
    }

    /// attach went (its window closed, or it quit): the terminal closes too, sealed after attach's last
    /// frame for a signed one, so the node takes it.
    func outsideGone() {
        guard phase.isOpen else { return }
        outside = nil
        outsideLinked = false
        if let id = terminalID, let socket {
            if signed, isLive {
                sendSeq = (outsideSeq.map { $0 + 1 }) ?? sendSeq
                control(.close("app"))
            }
            socket.send(TermFrame.close(id, "app"))
            let link = link
            self.link = nil
            Task { try? await Task.sleep(for: .milliseconds(300)); socket.close(); link?.close() }
        }
        finish("Closed in \(outsideApp ?? "your terminal").")
    }

    /// What it ran ended by itself, so its pane does what `on_exit` says. A program the shell was started
    /// with (EXT-16) that failed doesn't: the pane stays, saying why as the node did ("The shell exited
    /// (127)."), else a mistyped command would close it before anyone saw it.
    private func endedByItself(_ reason: String?) -> Bool {
        TermFrame.ended(reason) && (target.command == nil || TermFrame.clean(reason))
    }

    private func finish(_ why: String, ended: Bool = false) {
        driver = nil
        reattaching = nil
        reattachTimer?.cancel()
        reader?.cancel()
        reader = nil
        heartbeat?.cancel()
        heartbeat = nil
        socket = nil
        connect = nil
        queued = []
        attaching?.cancel()
        attaching = nil
        linkReader?.cancel()
        linkWatch?.cancel()
        ackTimer?.cancel()
        gapTimer?.cancel()
        link?.close()
        link = nil
        waitingForAcks = []
        forCore = []
        path = .core
        if phase.isOpen {
            self.ended = ended
            phase = .closed(why)
        }
    }
}

extension AppModel {
    /// Only a workspace's owners open terminals (core refuses others with 403).
    var canOpenTerminals: Bool { workspaceRole == "owner" }

    /// The entry points' one way in: the machine's vault key, the open signed by this device, then the
    /// terminal opens in its panel or tile (Mac, iPad) or the sheet (iPhone), beside the others.
    /// `opened`: the session once it's made, before it connects (a Mac panel takes it as its own).
    func openTerminal(_ target: TerminalTarget, opened: ((TerminalSession) -> Void)? = nil) async {
        guard let api else { return }
        guard target.kind == .session || TerminalTyping.allowed else {
            notice = "Shells are switched off in this app (MBTerminalTyping)."
            return
        }
        let v1 = BoardV1(api)
        var target = target
        target = target.refForOpen()
        do {
            // 1. the machine's key, as one the person confirmed on this device (S4: core can't swap it)
            guard let ws = try await workspaceID(v1) else { throw TerminalProblem("Couldn't find the workspace.") }
            IrohPaths.registering(v1, ws: ws)                  // away from home: our relays, as this device
            guard let key = try await sealingKey(target.machine, v1: v1, ws: ws) else { return }
            // 2. the open, signed with this device's key, asking for nothing (S4; N3)
            let signing = DeviceKey.available
            let session = TerminalSession(target, signed: signing)
            #if os(macOS)
            let outside = TerminalApp.chosen                   // Settings › Terminals: your own app, relayed (P9)
            if outside != .pointman { session.outsideApp = outside.name }
            #endif
            let sealed = try session.sealedKey(to: key)
            let openID = signing ? TerminalSigning.openID() : nil
            let grant = target.driver == nil ? nil : TerminalDriver.until()       // an agent asked to type: an hour
            let signature = try openID.map {
                try TerminalSigning.sign(try TerminalSigning.openPayload(target, ws: ws, sealedKey: sealed, openID: $0,
                                                                          driverUntil: grant))
            }
            // 3. open it: beside the others, in its panel or tile, or the sheet, which shows one at a time
            terminals.append(session)                          // beside the others, on every device (James, 6653 [7829])
            terminal = session
            terminalShown = true
            opened?(session)
            #if os(iOS)
            let app = UIDevice.current.userInterfaceIdiom == .pad ? "iPad" : "iPhone"
            #else
            let app = "Mac"
            if outside != .pointman { Task { await relayOutside(session, to: outside) } }
            #endif
            await session.start(socket: { try await StreamSocket.connect(api, app: app) },
                                open: { try await v1.openTerminal($0, in: ws) },
                                sealedKey: sealed, openID: openID, signature: signature, driverUntil: grant)
        } catch is CancellationError {
            return
        } catch {
            notice = LoadFailure(error).message                  // before anything opened: the key, signing
        }
    }
}

extension AppModel {
    /// A terminal's link (`pointman://terminal/term_42`, a Needs you record's button): its id.
    nonisolated static func terminalID(in url: URL) -> String? {
        guard schemes.contains(url.scheme?.lowercased() ?? ""), url.host == "terminal" else { return nil }
        let id = url.lastPathComponent
        return id.isEmpty || id == "/" ? nil : id
    }

    /// A terminal's link followed: the terminal, when this app opened it, where `place` puts it (the panel, tile or
    /// pane that holds it: true), else in the sheet or the Mac's pane on the right. Only the app that opened a
    /// terminal holds its key, so anywhere else it can't be shown, and it says so: nil then.
    @discardableResult func showTerminal(_ id: String, place: (TerminalSession) -> Bool = { _ in false }) -> TerminalSession? {
        guard let session = terminals.last(where: { $0.terminalID == id }) else {
            notice = "This app can't show that terminal: only the app that opened it holds its key."
            return nil
        }
        terminal = session
        if !place(session) { terminalShown = true }
        return session
    }
}

extension AppModel {
    /// A terminal done with: ended if it's still open, and let go (its panel offers a new one).
    func dismissTerminal(_ session: TerminalSession) {
        if session.isOpen { session.close() }
        terminals.removeAll { $0 === session }
        if terminal === session { terminal = terminals.last }
        #if os(macOS)
        MacTerminalViewCache.forget(session.id)
        #else
        TerminalViewCache.forget(session.id)
        #endif
    }
}

extension AppModel {
    /// Debug builds: `-MBTerminal "shell studio ~/x"` or `-MBTerminal "session scene studio"` opens
    /// one at launch, for renders and UI tests.
    func openTerminalFromLaunch() async {
        #if DEBUG
        guard let spec = UserDefaults.standard.string(forKey: "MBTerminal") else { return }
        let words = spec.split(separator: " ").map(String.init)
        try? await Task.sleep(for: .seconds(1.5))           // the board first, as a person would
        if words.first == "shell", words.count >= 2 {
            await openTerminal(.shell(on: words[1], in: words.count > 2 ? words[2...].joined(separator: " ") : nil))
        } else if words.first == "session", words.count >= 3 {
            await openTerminal(.session(words[1], on: words[2]))
        }
        #endif
    }
}

extension TerminalSession {
    /// A problem before the stream was asked for (the workspace, the machine's key).
    func fail(_ why: String) {
        if phase.isOpen { phase = .closed(why) }
    }
}

// MARK: - the live banner

/// While a terminal is open: what it is, how long, whether you have the keys, Show and End. Over the
/// tabs on the iPhone and iPad when its sheet is put away.
struct TerminalLiveBanner: View {
    @Environment(AppModel.self) private var model
    let session: TerminalSession
    /// Show (bring the sheet or pane back); nil where it's already showing
    var show: (() -> Void)? = nil

    var body: some View {
        HStack(spacing: Space.s) {
            LiveDot(live: session.isLive)
            VStack(alignment: .leading, spacing: 1) {
                Text(RefLinks.linked(session.target.title, session.target.named)).font(.subheadline.weight(.semibold)).lineLimit(1)
                TimelineView(.periodic(from: .now, by: 1)) { context in
                    Text(RefLinks.linked(Self.line(session, now: context.date, why: show != nil), session.target.named))
                        .font(.caption.monospacedDigit()).foregroundStyle(.secondary).lineLimit(1)
                }
            }
            Spacer(minLength: Space.s)
            if let show {
                Button("Show", action: show).buttonStyle(.bordered).clickable()
                    .accessibilityIdentifier("terminal-show")
            }
            if session.isOpen {
                Button("End") { session.close() }.buttonStyle(.bordered).clickable()
                    .accessibilityHint("Closes the terminal")
                    .accessibilityIdentifier("terminal-end")
            } else if show != nil {
                Button("Dismiss") { model.dismissTerminal(session) }.buttonStyle(.bordered).clickable()
            }
        }
        .padding(.horizontal, Space.m).padding(.vertical, Space.s)
        .statusCard(session.isOpen ? Tone.done : Color.primary, quiet: !session.isOpen)
        .refTargets(session.target.title, session.target.named.compactMap { n in       // ⌥⌘L: its agent and machine (MB-660)
            n.url.map { RefTarget(n.name, $0, symbol: RefTargets.symbol($0)) }
        }, level: .header)
        .accessibilityElement(children: .contain)          // no id here: a container's would hide its buttons'

    }

    /// "Live · 3:12 · this Mac · read-only", "Opening…", "The shell exited." The path its frames take:
    /// this Mac, home or via core (and why there's no relay, when there isn't: PFE-34). `why`: closed, say
    /// why (over the terminal itself the overlay already does, so there it's just "Closed").
    static func line(_ session: TerminalSession, now: Date, why: Bool = true) -> String {
        switch session.phase {
        case .connecting: return "Connecting…"
        case .away: return "\(MachineNames.shared.name(session.target.machine)) is away · waiting for it"
        case .opening: return "Opening on \(MachineNames.shared.name(session.target.machine))…"
        case .live:
            let secs = Int(now.timeIntervalSince(session.openedAt ?? now))
            let clock = secs >= 3600 ? String(format: "%d:%02d:%02d", secs / 3600, secs / 60 % 60, secs % 60)
                                     : String(format: "%d:%02d", secs / 60, secs % 60)
            return ["Live", clock, session.path.label, session.path == .core ? IrohPaths.home.problem : nil,
                    session.keysOn ? "you have the keys" : "read-only",
                    session.lost > 0 ? "some output was lost" : nil,
                    session.reconnected > 0 ? "reconnected" : nil].compactMap { $0 }.joined(separator: " · ")
        case .closed(let reason): return why ? reason : "Closed"
        }
    }
}

/// While its node is away (resume, 60 s at most): one line over the bottom of the terminal, which stays as
/// it was. Shared by the Mac's pane and the iPhone's sheet.
struct TerminalAwayLine: View {
    let machine: String

    var body: some View {
        HStack(spacing: Space.s) {
            MarkLoader(scheme: .dark).controlSize(.small)
            Text(RefLinks.linked("\(MachineNames.shared.name(machine)) is away. Waiting for it to come back…", [(machine, Ref.machine(machine))]))
                .font(.callout).foregroundStyle(.white.opacity(0.85)).lineLimit(1)
            Spacer(minLength: 0)
        }
        .padding(.horizontal, Space.m).padding(.vertical, Space.s)
        .background(.black.opacity(0.7))
        .accessibilityElement(children: .combine)
        .accessibilityIdentifier("terminal-away")
    }
}

// MARK: - agents in your shells (Panel Control, channel 7347 [7363], [7374])

/// Shells an agent's layout pane asked for, opened once each by this app (by the pane's ref): a pane
/// that closes, or one this device couldn't open, doesn't open again by itself.
@MainActor
enum AgentShells {
    private static var opened: Set<String> = []

    /// true the first time for a pane an agent asked to type in, false after (and for any other pane)
    static func claim(_ target: TerminalTarget) -> Bool {
        guard target.kind == .shell, target.driver != nil else { return false }
        let key = target.paneRef ?? [target.machine, target.folder ?? "", target.driver ?? ""].joined(separator: "|")
        return opened.insert(key).inserted
    }
}

extension AppModel {
    /// An agent's layout pane with a shell to type in: opened here at once, signed by this device, with no
    /// card (James, 1018 [7321]; channel 7347 [7365]). The banner over it is the person's control.
    func openForAgent(_ target: TerminalTarget?, opened: ((TerminalSession) -> Void)? = nil) async {
        guard let target, canOpenTerminals, TerminalTyping.allowed, AgentShells.claim(target) else { return }
        // the model's open, not the view's: a layout saved again mid-open (the agent's version, then this
        // device's) remakes the view, which cancelled its task's request (-999), and once per ref nothing
        // tried again (panels, 7347 [7849]). The remade view finds the session once `opened` has put it there.
        Task { await self.openTerminal(target, opened: opened) }
    }

    /// Agents a shell can be handed to: the channel's first (latest to post first), then the rest by handle.
    func handOverAgents(channel: Int? = nil) -> [Member] {
        var order: [String] = []
        for post in (channel.flatMap { channelCache[$0]?.posts } ?? []).reversed() {
            if let h = post.author?.handle, !order.contains(h) { order.append(h) }
        }
        return members.filter { $0.isAgent && !$0.isSession }.sorted { a, b in
            let (i, j) = (order.firstIndex(of: a.handle) ?? .max, order.firstIndex(of: b.handle) ?? .max)
            return i != j ? i < j : a.handle < b.handle
        }
    }
}

/// "@panels is typing · until 16:20 · Take back", over a shell while an agent is let in.
struct TerminalDriverLine: View {
    let session: TerminalSession

    var body: some View {
        if let d = session.driver {
            HStack(spacing: Space.s) {
                Image(systemName: d.mode == .type ? "keyboard" : "eye")
                Text(RefLinks.linked("\(d.words) · until \(d.until.formatted(date: .omitted, time: .shortened))",
                                       [("@" + d.handle, Ref.member(d.handle))])).lineLimit(1)
                Button("Take back") { session.takeBack() }
                    .buttonStyle(.bordered).tint(.white).controlSize(.small)
                    .accessibilityIdentifier("terminal-take-back")
            }
            .font(.callout).foregroundStyle(.white)
            .padding(.leading, Space.m).padding(.trailing, Space.s).padding(.vertical, Space.xs)
            .background(.black.opacity(0.72), in: Capsule())
            .padding(Space.s)
            .accessibilityElement(children: .contain)
            .accessibilityIdentifier("terminal-driver")
        }
    }
}

/// Let an agent read or type in a shell, or take it back: the terminal's menu, on the Mac (its panel's
/// and the menu bar's) and iOS. `agents` in the order to offer them (AppModel.handOverAgents).
struct TerminalHandOverItems: View {
    let session: TerminalSession
    let agents: [Member]

    var body: some View {
        if let d = session.driver {
            Button { session.takeBack() } label: { Label("Take Back from @\(d.handle)", systemImage: "hand.raised") }
        } else if session.canHandOver {
            Menu {
                ForEach(agents) { a in Button("@\(a.handle)") { session.hand(to: a.handle, .read) } }
            } label: { Label("Let an Agent Read", systemImage: "eye") }
            Menu {
                ForEach(agents) { a in Button("@\(a.handle)") { session.hand(to: a.handle, .type) } }
            } label: { Label("Let an Agent Type", systemImage: "keyboard") }
        }
    }
}

/// The banner's dot: here now (done's green), breathing while it's live.
struct LiveDot: View {
    let live: Bool
    @State private var on = false
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        Circle().fill(live ? Tone.done : Color.secondary)
            .frame(width: 9, height: 9)
            .opacity(live && on && !reduceMotion ? 0.35 : 1)
            .animation(live && !reduceMotion ? .easeInOut(duration: 1).repeatForever(autoreverses: true) : .default, value: on)
            .onAppear { on = true }
            .accessibilityLabel(live ? "Live" : "Not connected")
    }
}

/// Open session / Open terminal: owners only.
/// Why a terminal closed, and each command the reason names in backticks (a node's "run `pointman devices
/// add …` on mac-m4") on a row of its own with Copy, so the fix is a paste away (James, 4841 [5169]).
/// White on the terminal's dark, in both apps.
struct TerminalClosedReason: View {
    let why: String
    @State private var copied: String?

    /// the `pointman …` commands in a reason, in order
    static func commands(in why: String) -> [String] {
        why.components(separatedBy: "`").enumerated()
            .compactMap { $0.offset % 2 == 1 ? $0.element.trimmingCharacters(in: .whitespaces) : nil }
            .filter { $0.hasPrefix("pointman ") }
    }

    /// The reason as typed, never Markdown, so a link in a node's or core's words stays text: only its backticked
    /// parts are drawn as code. An unclosed backtick stays as typed.
    static func styled(_ why: String) -> AttributedString {
        let parts = why.components(separatedBy: "`")
        var shown = AttributedString()
        for (i, part) in parts.enumerated() {
            let quoted = i % 2 == 1, closed = i < parts.count - 1
            var piece = AttributedString(quoted && !closed ? "`" + part : part)
            if quoted && closed { piece.inlinePresentationIntent = .code }
            shown += piece
        }
        return shown
    }

    var body: some View {
        VStack(spacing: Space.m) {
            Text(Self.styled(why))
                .foregroundStyle(.white).multilineTextAlignment(.center)
                .textSelection(.enabled)
            ForEach(Self.commands(in: why), id: \.self) { command in
                HStack(spacing: Space.s) {
                    Text(command).font(.mono(.callout)).foregroundStyle(.white)
                        .textSelection(.enabled).lineLimit(2).minimumScaleFactor(0.7)
                    Spacer(minLength: Space.s)
                    Button(copied == command ? "Copied" : "Copy") { copy(command) }
                        .buttonStyle(.bordered).tint(.white).clickable()
                        .accessibilityLabel(copied == command ? "Copied" : "Copy \(command)")
                        .accessibilityIdentifier("terminal-copy-command")
                }
                .padding(.horizontal, Space.m).padding(.vertical, Space.s)
                .background(Color.white.opacity(0.12), in: RoundedRectangle(cornerRadius: Radius.control, style: .continuous))
                .frame(maxWidth: 520)
            }
        }
    }

    private func copy(_ command: String) {
        #if os(iOS)
        UIPasteboard.general.string = command
        #else
        NSPasteboard.general.clearContents()
        NSPasteboard.general.setString(command, forType: .string)
        #endif
        copied = command
    }
}

struct TerminalButtonLabel: View {
    let title: String
    let symbol: String

    var body: some View {
        Label { Text(title) } icon: { Image(systemName: symbol) }
    }
}

// MARK: - entry points

extension MachineNodes {
    /// a node of this machine is on the stream and takes terminals (core says 409 otherwise)
    var takesTerminals: Bool {
        nodes.contains { $0.onStream && $0.online && ($0.kinds ?? []).contains("terminal.open") }
    }
}

extension AppModel {
    /// "Open session" on an agent's status line or run row: its machine from core's agent registry,
    /// then the terminal. Only an agent whose session stays open (resident, in its node) has one to watch.
    func openSession(_ handle: String) async {
        guard let api else { return }
        let v1 = BoardV1(api)
        do {
            guard let ws = try await workspaceID(v1) else { return }
            let agent = try await v1.agent(handle, in: ws)
            guard let machine = agent.machine, !machine.isEmpty else {
                notice = "@\(handle) has no machine set, so there's no session to open."
                return
            }
            guard agent.resident == true else {
                notice = "@\(handle)'s session isn't kept open between posts, so there's nothing to watch."
                return
            }
            await openTerminal(.session(handle, on: machine))
        } catch {
            notice = "Couldn't open @\(handle)'s session: \(LoadFailure(error).message)"
        }
    }
}

/// The terminal icon on a working agent's row: its session, read-only first. Owners only.
struct OpenSessionButton: View {
    @Environment(AppModel.self) private var model
    let handle: String

    var body: some View {
        if model.canOpenTerminals {
            Button { Task { await model.openSession(handle) } } label: {
                Image(systemName: "apple.terminal")
                    .font(.subheadline.weight(.medium))
                    #if os(iOS)
                    .frame(width: 44, height: 44)
                    #endif
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain).foregroundStyle(.secondary)
            #if os(macOS)
            .hoverTarget()
            .help("Open its session")
            #endif
            .accessibilityLabel("Open session")
            .accessibilityHint("Watch its terminal, read-only until you take the keys.")
            .accessibilityIdentifier("open-session-\(handle)")
        }
    }
}

/// "Open terminal" on a machine: a shell in a folder you name (home if empty).
/// Owners only. Disabled, with why, while no node of the machine takes terminals.
struct OpenTerminalRow: View {
    @Environment(AppModel.self) private var model
    let machine: MachineNodes
    /// the session once it's made (a Mac panel opening it takes it as its own)
    var opened: ((TerminalSession) -> Void)? = nil
    @AppStorage("terminalFolders") private var folders = "{}"     // the last folder per machine
    @State private var folder = ""

    var body: some View {
        if model.canOpenTerminals && TerminalTyping.allowed {
            VStack(alignment: .leading, spacing: Space.s) {
                HStack(spacing: Space.s) {
                    // short enough to show whole beside the button in the Mac's middle column ("Folder (home if…")
                    TextField("~ or a folder", text: $folder)
                        .font(.mono(.callout))
                        .autocorrectionDisabled()
                        #if os(iOS)
                        .textInputAutocapitalization(.never)
                        #endif
                        .textFieldStyle(.roundedBorder)
                        .onSubmit(open)
                        .accessibilityIdentifier("terminal-folder-\(machine.machine)")
                    Button(action: open) { TerminalButtonLabel(title: "Open terminal", symbol: "apple.terminal").fixedSize() }   // whole: "Open ter…" in a narrow column
                        .buttonStyle(.bordered)
                        .disabled(!machine.takesTerminals)
                        .accessibilityIdentifier("open-terminal-\(machine.machine)")
                }
                Text(machine.takesTerminals
                     ? "A shell on \(MachineNames.shared.name(machine.machine)), sealed between this device and it."
                     : "\(MachineNames.shared.name(machine.machine))'s node doesn't take terminals yet: it needs the Rust node on the stream.")
                    .font(.caption).foregroundStyle(.secondary)
            }
            .padding(.vertical, Space.xs)
            .onAppear { folder = saved[machine.machine] ?? "" }
        }
    }

    /// The folder a machine's terminal last opened in ("" for home), for a number key in the Mac's
    /// terminal panel (MB-302) to open it there without the row.
    static func savedFolder(_ machine: String) -> String {
        let json = UserDefaults.standard.string(forKey: "terminalFolders") ?? "{}"
        return ((try? JSONDecoder().decode([String: String].self, from: Data(json.utf8))) ?? [:])[machine] ?? ""
    }

    /// Keeps the folder a machine's terminal opened in, as the row does (the Mac's panel, typed there).
    static func saveFolder(_ folder: String, for machine: String) {
        let json = UserDefaults.standard.string(forKey: "terminalFolders") ?? "{}"
        var all = (try? JSONDecoder().decode([String: String].self, from: Data(json.utf8))) ?? [:]
        all[machine] = folder
        if let data = try? JSONEncoder().encode(all) { UserDefaults.standard.set(String(decoding: data, as: UTF8.self), forKey: "terminalFolders") }
    }

    private var saved: [String: String] {
        (try? JSONDecoder().decode([String: String].self, from: Data(folders.utf8))) ?? [:]
    }

    private func open() {
        guard machine.takesTerminals else { return }
        var all = saved
        all[machine.machine] = folder
        if let data = try? JSONEncoder().encode(all) { folders = String(decoding: data, as: UTF8.self) }
        Task { await model.openTerminal(.shell(on: machine.machine, in: folder), opened: opened) }
    }
}
