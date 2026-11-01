import CryptoKit
import Foundation
import IrohLib
import OSLog

// Direct paths (docs/dev/terminals.md, "Direct paths"; James, thread 6216 [6650]; shipwright, thread 6653):
// once core has opened a terminal, its frames take the fastest path this app can reach, the node's own
// listener on this Mac (127.0.0.1) or on one of the machine's addresses on the same network. Core still
// opens and closes every terminal, and carries its frames while no path is attached. Each end proves it
// holds the terminal's key before anything flows, so a stranger on the network can't attach, and the
// frames are the same sealed ones whichever way they go. Away from home it's iroh (phase 2): a QUIC
// stream to the node by its iroh ID, direct when the two networks allow and through our relay when they
// don't (docs/dev/relays.md). Shared with the Mac; TerminalSession uses it, and so does a video pane
// (Panes/PaneVideo.swift; docs/dev/video.md), whose frames go on the same paths under names of its own
// (DirectKind).

/// What tells a terminal's paths from a video pane's (docs/dev/video.md, "Frames: direct only"): the
/// listener's route, iroh's ALPN, the attach's message names and its key's HKDF info. The handshake is one.
struct DirectKind: Sendable {
    /// `/term` or `/video` on the node's listener
    let route: String
    let alpn: Data
    /// the app's message and the node's answer
    let attach: String
    let attached: String
    /// the attach key's HKDF info
    let info: Data

    static let terminal = DirectKind(route: "term", alpn: Data("pointman/term/1".utf8), attach: "term_attach",
                                     attached: "term_attached", info: Data("pointman-term-attach-v1".utf8))
    static let video = DirectKind(route: "video", alpn: Data("pointman/video/1".utf8), attach: "video_attach",
                                  attached: "video_attached", info: Data("pointman-video-attach-v1".utf8))
    /// a call pane's (docs/dev/call.md, "On the direct paths"): after its attach, sealed frames both ways
    static let call = DirectKind(route: "call", alpn: Data("pointman/call/1".utf8), attach: "call_attach",
                                 attached: "call_attached", info: Data("pointman-call-attach-v1".utf8))
}

/// Which way a terminal's frames go, for its header.
enum TermPath: Equatable {
    case core, thisMac, home
    /// iroh, straight to the node (it punched through), or through its relay
    case peer, relayed

    var label: String {
        switch self {
        case .core: return "via core"
        case .thisMac: return "this Mac"
        case .home: return "home"
        case .peer: return "direct"
        case .relayed: return "via relay"
        }
    }
}

/// Where the node said it can be reached, with `opened`: its listener's port, up to 8 of the machine's
/// own addresses, and its iroh node ID and relay.
struct DirectInfo: Equatable {
    /// the node's listener, when it's on: with the listener off, or its port taken, `direct` carries only
    /// iroh (shipwright, thread 6653 [7003]), and 127.0.0.1 and the home addresses aren't tried
    let port: Int?
    let addrs: [String]
    var iroh: String? = nil
    var relay: String? = nil

    init(port: Int?, addrs: [String], iroh: String? = nil, relay: String? = nil) {
        self.port = port
        self.addrs = port == nil ? [] : addrs
        self.iroh = iroh
        self.relay = relay
    }

    /// Where an `opened` or `direct` control says the node is (stream.proto's DirectPath): the listener's port and
    /// addresses, iroh's ID and relay, or both. nil when it has none, a port that isn't one, or neither a port nor iroh.
    init?(_ d: Components.Schemas.DirectPath?) {
        guard let d else { return nil }
        let port = d.port.map(Int.init)
        if let port, !(1...65535).contains(port) { return nil }
        let iroh = d.iroh.flatMap { $0.isEmpty ? nil : $0 }
        guard port != nil || iroh != nil else { return nil }
        self.init(port: port, addrs: (d.addrs ?? []).filter { $0.count <= 64 }.prefix(8).map { $0 }, iroh: iroh, relay: d.relay)
    }

    /// The listener on this machine: the Mac only, since no node listens on a phone, and only when the
    /// terminal's machine is this one (one of its addresses is ours, or it named none), so a terminal on
    /// another machine doesn't knock on this Mac's own node first (loupe, 6653 [6737]).
    func loopback(mine: Set<String>, _ kind: DirectKind = .terminal) -> URL? {
        #if os(macOS)
        guard port != nil, addrs.isEmpty || addrs.contains(where: { mine.contains($0.lowercased()) }) else { return nil }
        return url("127.0.0.1", kind)
        #else
        return nil
        #endif
    }

    /// The machine's own addresses, tried together.
    var lan: [URL] { lan(.terminal) }

    func lan(_ kind: DirectKind) -> [URL] { addrs.compactMap { url($0, kind) } }

    /// The machine's addresses that are this Mac's own loopback (127.x, ::1): the only ones a harness dials.
    static func isLoopback(_ host: String) -> Bool {
        let h = host.lowercased().trimmingCharacters(in: CharacterSet(charactersIn: "[]"))
        return h == "::1" || h == "localhost" || h.hasPrefix("127.")
    }

    /// `ws://192.168.1.20:7744/term`, `ws://[fd7a::1]:7744/video`: only what an address is made of (no
    /// zone, no host names), since core checks the shape and not what's in it.
    func url(_ host: String, _ kind: DirectKind = .terminal) -> URL? {
        guard let port, !host.isEmpty, host.allSatisfy({ $0.isHexDigit || $0 == "." || $0 == ":" }) else { return nil }
        return URL(string: "ws://\(host.contains(":") ? "[\(host)]" : host):\(port)/\(kind.route)")
    }
}

struct DirectRefused: Error {}

/// A terminal's frames as a direct path carries them (docs/dev/terminals.md, "Direct paths"): the path's own JSON lines,
/// `{"t": "term", "id", "seq", "data"}`, `{"t": "term_ctl", "id", "op", …}` and `term_ack`, which aren't stream.proto's
/// and stay as they are. A terminal keeps its frames as Frames; they're written as lines only to go on a path.
enum DirectLine {
    /// A frame as its path's line: a terminal's bytes, or a control the app sends (resize, keys, close). nil for any
    /// other, which only core takes.
    static func line(_ frame: Frame) -> [String: Any]? {
        if let t = frame.term, let id = t.terminal?.id, let seq = StreamFrames.number(t.seq) {
            return ["t": "term", "id": id, "seq": seq, "data": t.data ?? ""]
        }
        guard let c = frame.termCtl, let id = c.terminal?.id else { return nil }
        var line: [String: Any] = ["t": "term_ctl", "id": id]
        if let r = c.resize {
            line["op"] = "resize"
            line["cols"] = Int(r.cols ?? 0)
            line["rows"] = Int(r.rows ?? 0)
        } else if let k = c.keys {
            line["op"] = "keys"
            line["on"] = k.on ?? false
        } else if let x = c.close {
            line["op"] = "close"
            line["reason"] = x.reason ?? ""
        } else {
            return nil
        }
        return line
    }

    /// A path's `seq` as JSON gives it: an Int, or a Double from JSONSerialization.
    static func seq(_ line: [String: Any]) -> UInt64? {
        if let n = line["seq"] as? UInt64 { return n }
        if let n = line["seq"] as? Int, n >= 0 { return UInt64(n) }
        if let n = line["seq"] as? Double { return UInt64(exactly: n) }     // 1e20 trapped as UInt64(n) (iobugs)
        return nil
    }
}

/// Attaching on a path: the node's hello with its challenge, this app's challenge and proof, then the
/// node's proof, which is checked before anything is trusted to the path.
enum TermAttach {
    /// HKDF-SHA256 of the terminal's (or video pane's) key, no salt, the kind's info: never the key the
    /// frames are sealed with.
    static func key(_ terminal: SymmetricKey, _ kind: DirectKind = .terminal) -> SymmetricKey {
        HKDF<SHA256>.deriveKey(inputKeyMaterial: terminal, info: kind.info, outputByteCount: 32)
    }

    static func challenge() -> Data {
        SymmetricKey(size: .bits128).withUnsafeBytes { Data($0) }
    }

    /// what's proved: who ("app" or "node") ‖ the other side's challenge ‖ the terminal's id
    private static func message(_ who: String, _ challenge: Data, _ id: String) -> Data {
        Data(who.utf8) + challenge + Data(id.utf8)
    }

    static func proof(_ who: String, challenge: Data, id: String, key: SymmetricKey) -> Data {
        Data(HMAC<SHA256>.authenticationCode(for: message(who, challenge, id), using: key))
    }

    static func verify(_ proof: Data, _ who: String, challenge: Data, id: String, key: SymmetricKey) -> Bool {
        HMAC<SHA256>.isValidAuthenticationCode(proof, authenticating: message(who, challenge, id), using: key)
    }

    /// The attach on a socket just connected to a listener; throws on anything but the node's good proof.
    static func attach(_ socket: TermSocket, id: String, key: SymmetricKey, _ kind: DirectKind = .terminal) async throws {
        let hello = try await socket.receive()
        guard hello["t"] as? String == "hello", (hello["v"] as? NSNumber)?.intValue == 1,
              let theirs = (hello["challenge"] as? String).flatMap({ Data(base64Encoded: $0) }), theirs.count == 16
        else { throw DirectRefused() }
        let mine = challenge()
        socket.send(["t": kind.attach, "id": id, "challenge": mine.base64EncodedString(),
                     "proof": proof("app", challenge: theirs, id: id, key: key).base64EncodedString()])
        let reply = try await socket.receive()
        guard reply["t"] as? String == kind.attached, reply["id"] as? String == id,
              let proof = (reply["proof"] as? String).flatMap({ Data(base64Encoded: $0) }),
              verify(proof, "node", challenge: mine, id: id, key: key)
        else { throw DirectRefused() }
    }

    /// Somewhere to try: how it's reached, how long it gets to open and attach, what it is (an address, `iroh`: for
    /// why it failed), and how to open it.
    struct Place {
        let path: TermPath
        let timeout: Duration
        var label = ""
        let open: @Sendable () async throws -> TermSocket
    }

    /// Why a place didn't attach, in a few words, as `first` hears it: `192.168.1.20: no answer in 3 s`.
    typealias Why = @Sendable (String) -> Void

    /// WebSocket places, each opened with `dial`, all with the one timeout.
    static func first(_ places: [(url: URL, path: TermPath)], id: String, key: SymmetricKey, _ kind: DirectKind = .terminal,
                      timeout: Duration, dial: @escaping (URL) -> TermSocket, why: Why? = nil) async -> (socket: TermSocket, path: TermPath)? {
        await first(places.map { place in Place(path: place.path, timeout: timeout, label: place.url.host ?? place.url.absoluteString) {
            dial(place.url)
        } }, id: id, key: key, kind, why: why)
    }

    /// The order every path is tried in (docs/dev/terminals.md, "Direct paths"): the listener on this Mac first
    /// (1 s: it fails at once when no node listens there), then the machine's addresses (3 s each) and iroh
    /// (8 s: a relay takes a moment) together. `key` is the attach key. nil when none attached; `why` hears each place
    /// that didn't, and why.
    static func race(_ direct: DirectInfo, id: String, key: SymmetricKey, _ kind: DirectKind = .terminal, mine: Set<String>,
                     dial: @escaping (URL) -> TermSocket,
                     iroh: @escaping @Sendable (String, String?) async throws -> TermSocket, why: Why? = nil,
                     network: Bool = DirectNetwork.listsEveryPlace) async -> (socket: TermSocket, path: TermPath)? {
        if let here = direct.loopback(mine: mine, kind),
           let won = await first([Place(path: .thisMac, timeout: .seconds(1), label: "this Mac") { dial(here) }], id: id, key: key, kind,
                                 why: why) {
            return won
        }
        // A harness (keys-smoke, the bench, tests) dials 127.0.0.1 and core only: any other address, and iroh's
        // endpoint, make macOS ask James to let that build "find devices on local networks" (MB-788).
        var places = direct.lan(kind).filter { network || DirectInfo.isLoopback($0.host ?? "") }
            .map { url in Place(path: .home, timeout: .seconds(3), label: url.host ?? url.absoluteString) { dial(url) } }
        if network, let node = direct.iroh {
            let relay = direct.relay
            places.append(Place(path: .relayed, timeout: .seconds(8), label: "iroh") { try await iroh(node, relay) })
        }
        guard !places.isEmpty, !Task.isCancelled else { return nil }
        return await first(places, id: id, key: key, kind, why: why)
    }

    /// Tries each place together and keeps the first that attaches; the rest are closed. nil when none did
    /// within its time. Each ends by its deadline however its open goes (an iroh connect may not hear a
    /// cancel), and one that opens late is closed.
    static func first(_ places: [Place], id: String, key: SymmetricKey, _ kind: DirectKind = .terminal,
                      why: Why? = nil) async -> (socket: TermSocket, path: TermPath)? {
        await withTaskGroup(of: (socket: TermSocket, path: TermPath)?.self) { group in
            for place in places {
                group.addTask {
                    let held = Held()
                    let late = Flag()
                    let timer = Task { try? await Task.sleep(for: place.timeout); if !Task.isCancelled { late.set(); held.end() } }
                    defer { timer.cancel() }
                    var opened = false
                    do {
                        let socket = try await held.open(place.open)
                        opened = true
                        try await withTaskCancellationHandler {
                            try await attach(socket, id: id, key: key, kind)
                        } onCancel: { socket.close() }
                        guard !Task.isCancelled else { socket.close(); return nil }
                        return (socket, place.path)
                    } catch {
                        held.end()
                        if !Task.isCancelled, let why {             // another place won: nothing to say
                            why("\(place.label): " + Self.failed(error, opened: opened, late: late.on, after: place.timeout))
                        }
                        return nil
                    }
                }
            }
            while let result = await group.next() {
                guard let won = result else { continue }
                group.cancelAll()
                for await other in group { other?.socket.close() }      // attached too, a moment later
                return won
            }
            return nil
        }
    }
}

extension TermAttach {
    /// Why a place didn't attach, in words: no answer by its deadline, its node turning the attach away (a key or a pane
    /// it doesn't know), the path closing at the attach, or not opening at all and why.
    static func failed(_ error: Error, opened: Bool, late: Bool, after timeout: Duration) -> String {
        if late {
            let ms = timeout.components.seconds * 1000 + timeout.components.attoseconds / 1_000_000_000_000_000
            return "no answer in " + (ms % 1000 == 0 ? "\(ms / 1000) s" : "\(ms) ms")
        }
        // the error's own words: LoadFailure's for a connection are the board's ("The board isn't answering")
        if opened { return error is DirectRefused ? "turned away at the attach" : "closed at the attach: \(LoadFailure.words(error))" }
        return "couldn't connect: \(LoadFailure.words(error))"
    }
}

/// A place's deadline passed: what it failed with is the deadline's.
private final class Flag: @unchecked Sendable {
    private let lock = NSLock()
    private var value = false
    func set() { lock.withLock { value = true } }
    var on: Bool { lock.withLock { value } }
}

/// One place's socket while it's tried: its open waited for until the deadline, then given up on (closed
/// when it comes, if it ever does), and the socket closed at the deadline once it's open.
private final class Held: @unchecked Sendable {
    private let lock = NSLock()
    private var socket: TermSocket?
    private var ended = false
    private var waiting: CheckedContinuation<TermSocket, Error>?

    func open(_ open: @escaping @Sendable () async throws -> TermSocket) async throws -> TermSocket {
        try await withCheckedThrowingContinuation { (cont: CheckedContinuation<TermSocket, Error>) in
            let gone = lock.withLock { () -> Bool in
                if ended { return true }
                waiting = cont
                return false
            }
            if gone { cont.resume(throwing: DirectRefused()); return }
            Task {
                let result: Result<TermSocket, Error>
                do { result = .success(try await open()) } catch { result = .failure(error) }
                let cont = self.lock.withLock { () -> CheckedContinuation<TermSocket, Error>? in
                    defer { self.waiting = nil }
                    if case .success(let s) = result, !self.ended { self.socket = s }
                    return self.waiting
                }
                if case .success(let s) = result, cont == nil { s.close() }      // too late: given up on
                cont?.resume(with: result)
            }
        }
    }

    /// the deadline, or a failure: what's open closes, and a wait still going ends
    func end() {
        let (socket, cont) = lock.withLock { () -> (TermSocket?, CheckedContinuation<TermSocket, Error>?) in
            ended = true
            defer { waiting = nil }
            return (self.socket, waiting)
        }
        socket?.close()
        cont?.resume(throwing: DirectRefused())
    }
}

/// A path that knows whether it's relayed (iroh's): the header follows it.
protocol RelayAware: AnyObject {
    var relayed: Bool { get }
}

/// iroh (docs/dev/terminals.md, "iroh"): one endpoint for the app, made the first time a terminal's node
/// names its iroh ID, on our relays only (docs/dev/relays.md; PFE-34: n0's are gone, with no fallback to
/// them, and no address lookup); a stream per terminal to the node by that ID, ALPN `pointman/term/1` (a
/// video pane's `pointman/video/1`).
/// Whether this process may reach past 127.0.0.1 on a direct path: the machine's addresses on the network, and an
/// iroh endpoint (MB-788). Same shape as `Keychain.usesTheKeychain`: the iPhone app and the team-signed Pointman
/// app on the Mac, never under XCTest or a harness. Keys-smoke and the bench are ad hoc signed, a new app to macOS
/// with every build, so each one's first LAN dial or UDP bind raised its own "find devices on local networks?"
/// alert on James's screen; loopback needs no permission.
enum DirectNetwork {
    static func usesTheNetwork(bundle: String?, underTests: Bool, team: @autoclosure () -> String?) -> Bool {
        guard let bundle, [PairedBoard.macApp, PairedBoard.macDev].contains(bundle) else { return false }
        return !underTests && !(team() ?? "").isEmpty
    }

    private static var underTests: Bool {
        NSClassFromString("XCTestCase") != nil || ProcessInfo.processInfo.environment["XCTestConfigurationFilePath"] != nil
    }

    /// Whether a real socket may go past 127.0.0.1: what the iroh endpoint's bind asks.
    static var reachesBeyondThisMac: Bool {
        #if os(macOS)
        usesTheNetwork(bundle: Bundle.main.bundleIdentifier, underTests: underTests, team: Keychain.signingTeam)
        #else
        true
        #endif
    }

    /// Whether `TermAttach.race` lists the machine's addresses and iroh. A test lists them all: its dial and iroh
    /// are fakes, and the real iroh bind still refuses (`reachesBeyondThisMac`).
    static var listsEveryPlace: Bool {
        #if os(macOS)
        underTests || reachesBeyondThisMac
        #else
        true
        #endif
    }
}

enum IrohPaths {
    static var alpn: Data { DirectKind.terminal.alpn }

    /// The endpoint and its registration: iroh's Minimal preset, with the relays core listed (none: no relay).
    @MainActor static let home = IrohHome<Endpoint>(bind: { key, relays in
        guard DirectNetwork.reachesBeyondThisMac else { throw TerminalProblem("No iroh endpoint outside the Pointman app (MB-788).") }
        let builder = EndpointBuilder()
        builder.applyMinimal()
        builder.relayMode(mode: try IrohPaths.mode(relays))
        try builder.secretKey(bytes: key)
        return try await builder.bind()
    }, close: { try? await $0.close() }, closed: { $0.isClosed() })

    /// How this device registers the endpoint and hears the relays: the app's v1 client, as this device
    /// (AppModel sets it as it opens a terminal or a video pane).
    @MainActor static func registering(_ v1: BoardV1, ws: String) {
        home.register = { try await v1.relays(endpoint: $0, in: ws) }
    }

    /// iroh's relay mode for core's URLs: theirs only, or none at all.
    static func mode(_ relays: [String]) throws -> RelayMode {
        try relays.isEmpty ? RelayMode.disabled() : RelayMode.customFromUrls(urls: relays)
    }

    /// A fresh iroh key and its endpoint ID as core takes it, 64 lowercase hex: made before the endpoint, so
    /// core has the ID before any relay sees it.
    static func newKey() -> (bytes: Data, id: String) {
        let key = SecretKey.generate()
        return (key.toBytes(), key.public().toBytes().map { String(format: "%02x", $0) }.joined())
    }

    /// A stream to the node by its iroh ID (and relay), ready for the attach: once this endpoint is registered.
    @MainActor static func dial(node: String, relay: String?, _ kind: DirectKind = .terminal) async throws -> IrohLink {
        try await home.dial { endpoint in
            try await IrohLink.open(endpoint, to: EndpointAddr(id: try EndpointId.fromString(s: node), relayUrl: relay, addresses: []),
                                    alpn: kind.alpn)
        }
    }
}

/// A relay from core's list (docs/dev/relays.md, "The list").
struct IrohRelay: Equatable, Sendable {
    let url: String
    /// its QUIC address discovery's UDP port; nil when it has none
    var quicPort: Int? = nil

    /// iroh's default QUIC address discovery port: IrohLib takes a relay as a URL alone, so it's the one asked
    static let irohQuicPort = 7842
    static let log = Logger(subsystem: "ai.aurelio.messageboard", category: "relays")

    /// The URLs to bind with, from core's list: https ones, each once. One whose QUIC port isn't iroh's own
    /// still relays, but its address discovery won't answer this app, so that's logged.
    static func urls(_ list: [IrohRelay], warn: (String) -> Void = { IrohRelay.log.warning("\($0, privacy: .public)") }) -> [String] {
        var out: [String] = []
        for relay in list {
            guard URL(string: relay.url)?.scheme == "https" else { warn("relay \(relay.url) isn't https: left out"); continue }
            if let port = relay.quicPort, port != irohQuicPort {
                warn("relay \(relay.url) runs QUIC address discovery on \(port); the app can only ask on \(irohQuicPort)")
            }
            if !out.contains(relay.url) { out.append(relay.url) }
        }
        return out
    }
}

/// What's on an endpoint: a terminal's or video pane's stream, until it closes.
protocol IrohUser: AnyObject {
    var isOpen: Bool { get }
}

/// The app's iroh endpoint over its life (docs/dev/relays.md, "Who may relay"). Its key is made first and
/// its ID registered as this device, and only then is it bound, on the relays core answered with: a relay
/// refuses an ID core doesn't have, so nothing dials before that. Registered again every 6 h while it's
/// bound. A list that changed is taken up at the next bind, once no stream is on the endpoint (never
/// mid-terminal). An empty list: no relay, so iroh isn't tried and the node's own network is the only
/// direct path. Generic over the endpoint so a test stands one in.
@MainActor final class IrohHome<Bound: AnyObject> {
    typealias Register = @Sendable (_ endpointID: String) async throws -> [IrohRelay]

    /// how often the ID is registered again (core lets it through for 7 days after)
    static var every: Duration { .seconds(6 * 3600) }
    /// after a registration that failed, the next try
    static var retry: Duration { .seconds(300) }

    var register: Register?
    /// why the last dial had no endpoint, in a few words (a terminal's line, a video pane's): nil once one does
    private(set) var problem: String?
    /// the relays core answered with last, and when
    private(set) var relays: [String]?
    private(set) var registeredAt: ContinuousClock.Instant?

    private let bind: @Sendable (_ key: Data, _ relays: [String]) async throws -> Bound
    private let close: @Sendable (Bound) async -> Void
    private let closed: (Bound) -> Bool
    private let newKey: () -> (bytes: Data, id: String)
    private let now: () -> ContinuousClock.Instant
    private let sleep: @Sendable (Duration) async throws -> Void
    private var key: (bytes: Data, id: String)?
    private var bound: (endpoint: Bound, relays: [String])?
    private var readying: Task<Bound?, Error>?
    private var refresher: Task<Void, Never>?
    /// streams opened on it (gone when they are), and dials between their endpoint and their stream
    private let users = NSHashTable<AnyObject>.weakObjects()
    private var opening = 0

    init(bind: @escaping @Sendable (Data, [String]) async throws -> Bound, close: @escaping @Sendable (Bound) async -> Void,
         closed: @escaping (Bound) -> Bool = { _ in false }, newKey: @escaping () -> (bytes: Data, id: String) = IrohPaths.newKey,
         now: @escaping () -> ContinuousClock.Instant = { .now },
         sleep: @escaping @Sendable (Duration) async throws -> Void = { try await Task.sleep(for: $0) }) {
        self.bind = bind
        self.close = close
        self.closed = closed
        self.newKey = newKey
        self.now = now
        self.sleep = sleep
    }

    /// A stream opened on the endpoint, once it's registered and bound.
    func dial<User: IrohUser>(_ open: (Bound) async throws -> User) async throws -> User {
        guard let endpoint = try await ready() else {
            throw TerminalProblem("This board lists no relays, so a machine is reached only on its own network.")
        }
        opening += 1
        defer { opening -= 1 }
        let user = try await open(endpoint)
        users.add(user)
        return user
    }

    /// The endpoint, registered (again when it's due) and bound; nil with no relays listed. One at a time.
    func ready() async throws -> Bound? {
        let task = readying ?? Task { try await prepare() }
        readying = task
        defer { if readying == task { readying = nil } }
        do {
            let endpoint = try await task.value
            problem = endpoint == nil ? "no relays on this board" : nil
            return endpoint
        } catch {
            problem = "no relay: \(LoadFailure(error).message)"
            throw error
        }
    }

    private func prepare() async throws -> Bound? {
        let key = self.key ?? newKey()
        self.key = key
        if due { try await registerNow(key.id) }
        let relays = self.relays ?? []
        if let bound, !closed(bound.endpoint), bound.relays == relays || busy { return bound.endpoint }
        if let old = bound {
            self.bound = nil
            await close(old.endpoint)
        }
        guard !relays.isEmpty else { return nil }
        let endpoint = try await bind(key.bytes, relays)
        bound = (endpoint, relays)
        refreshing()
        return endpoint
    }

    /// a stream is open on the endpoint, or about to be
    private var busy: Bool { opening > 0 || users.allObjects.contains { ($0 as? IrohUser)?.isOpen ?? false } }

    private var due: Bool { registeredAt.map { now() >= $0 + IrohHome.every } ?? true }

    private func registerNow(_ id: String) async throws {
        guard let register else { throw TerminalProblem("Sign in to a board to use its relays.") }
        let listed = try await register(id)
        relays = IrohRelay.urls(listed)
        registeredAt = now()
    }

    /// Every 6 h while it's bound, and again 5 min after one that failed.
    private func refreshing() {
        guard refresher == nil else { return }
        let sleep = self.sleep
        refresher = Task { [weak self] in
            var wait = IrohHome.every
            while !Task.isCancelled {
                try? await sleep(wait)
                guard let self, !Task.isCancelled, self.bound != nil, let id = self.key?.id else { break }
                if let at = self.registeredAt, self.now() < at + IrohHome.every {
                    wait = self.now().duration(to: at + IrohHome.every)       // a dial registered it since
                    continue
                }
                do { try await self.registerNow(id); wait = IrohHome.every } catch { wait = IrohHome.retry }
            }
            self?.refresher = nil
        }
    }
}

/// A path that carries a video pane's frames once it's attached (docs/dev/video.md, "A frame"): each one the
/// sealed bytes, a binary WebSocket message on the listener and a 4-byte big-endian length then the bytes on
/// iroh. An empty one is iroh's answer to the app's ping (vidnode, thread 11576 [11664]).
protocol FrameSocket: TermSocket {
    func receiveFrame() async throws -> Data
    /// it pings and finds a silent path itself (a WebSocket); else the app sends `{"t": "ping"}` on it
    var pingsItself: Bool { get }
}

/// One terminal's bidirectional stream to its node over iroh: the listener's messages, one JSON per line.
/// The app opens it and writes an empty line first, since the node only sees a stream once something's
/// written on it, then the node says hello as on the listener. A video pane's stream carries the node's
/// frames after its attach (FrameSocket); a call pane's, sealed frames both ways (CallSocket).
final class IrohLink: CallSocket, RelayAware, IrohUser, @unchecked Sendable {
    private let connection: Connection
    private let sending: SendStream
    private let receiving: RecvStream
    /// what's read and not yet a whole line (receive has one caller at a time)
    private var buffer = Data()
    /// what's to be written, in order, each with what to call once it's gone (a call's share picture waits on it)
    private let outbox: AsyncStream<(data: Data, sent: (@Sendable () -> Void)?)>.Continuation
    private var writer: Task<Void, Never>?

    static func open(_ endpoint: Endpoint, to addr: EndpointAddr, alpn: Data = IrohPaths.alpn) async throws -> IrohLink {
        let connection = try await endpoint.connect(addr: addr, alpn: alpn)
        let stream = try await connection.openBi()
        let link = IrohLink(connection, stream)
        link.write(Data("\n".utf8))
        return link
    }

    private init(_ connection: Connection, _ stream: BiStream) {
        self.connection = connection
        sending = stream.send()
        receiving = stream.recv()
        let (lines, outbox) = AsyncStream<(data: Data, sent: (@Sendable () -> Void)?)>.makeStream()
        self.outbox = outbox
        writer = Task { [sending, connection] in
            for await chunk in lines {                    // in order, one at a time
                do { try await sending.writeAll(buf: chunk.data) } catch {
                    chunk.sent?()
                    try? connection.close(errorCode: 0, reason: Data())
                    return
                }
                chunk.sent?()
            }
        }
    }

    private func write(_ data: Data, sent: (@Sendable () -> Void)? = nil) { outbox.yield((data, sent)) }

    func send(_ frame: [String: Any]) {
        guard let data = try? JSONSerialization.data(withJSONObject: frame) else { return }
        write(data + Data("\n".utf8))
    }

    func receive() async throws -> [String: Any] {
        while true {
            if let end = buffer.firstIndex(of: 0x0A) {
                let line = buffer[buffer.startIndex..<end]
                buffer.removeSubrange(buffer.startIndex...end)
                if line.isEmpty { continue }
                return (try? JSONSerialization.jsonObject(with: line)) as? [String: Any] ?? [:]
            }
            try await read(upTo: 2 << 20)                     // no line in 2 MiB: refused
        }
    }

    /// A frame after the attach's lines: its length, then that many bytes (at most VideoFrame.most).
    func receiveFrame() async throws -> Data {
        while buffer.count < 4 { try await read(upTo: VideoFrame.most + 4) }
        let length = buffer.prefix(4).reduce(0) { $0 << 8 | Int($1) }
        guard length <= VideoFrame.most else { throw DirectRefused() }
        while buffer.count < 4 + length { try await read(upTo: VideoFrame.most + 4) }
        let frame = Data(buffer[buffer.startIndex + 4..<buffer.startIndex + 4 + length])
        buffer.removeSubrange(buffer.startIndex..<buffer.startIndex + 4 + length)
        return frame
    }

    var pingsItself: Bool { false }

    /// A call's frame up: its length (4 bytes, big-endian), then its bytes; an empty one is the ping.
    func sendFrame(_ wire: Data) { frame(wire, sent: nil) }

    /// The same, then `sent` once the stream has taken it.
    func sendFrame(_ wire: Data, sent: @escaping @Sendable () -> Void) { frame(wire, sent: sent) }

    private func frame(_ wire: Data, sent: (@Sendable () -> Void)?) {
        var framed = Data(capacity: 4 + wire.count)
        withUnsafeBytes(of: UInt32(wire.count).bigEndian) { framed.append(contentsOf: $0) }
        framed.append(wire)
        write(framed, sent: sent)
    }

    /// A call's frame down, as receiveFrame reads one, but none over a call's 256 KiB (a share frame; place() ends
    /// the path for any other over 128 KiB).
    func receiveCallFrame() async throws -> Data {
        let most = CallFrame.mostShare
        while buffer.count < 4 { try await read(upTo: most + 4) }
        let length = buffer.prefix(4).reduce(0) { $0 << 8 | Int($1) }
        guard length <= most else { throw DirectRefused() }
        while buffer.count < 4 + length { try await read(upTo: most + 4) }
        let frame = Data(buffer[buffer.startIndex + 4..<buffer.startIndex + 4 + length])
        buffer.removeSubrange(buffer.startIndex..<buffer.startIndex + 4 + length)
        return frame
    }

    /// more of the stream into the buffer; throws when it ended, or past `most` held
    private func read(upTo most: Int) async throws {
        let chunk = try await receiving.read(sizeLimit: 64 << 10)
        guard !chunk.isEmpty, buffer.count + chunk.count <= most else { throw DirectRefused() }
        buffer.append(chunk)
    }

    func close() {
        outbox.finish()
        writer?.cancel()
        try? connection.close(errorCode: 0, reason: Data())
    }

    /// iroh's selected path is a relay's (or it hasn't picked one yet)
    var relayed: Bool { connection.paths().first(where: \.isSelected)?.isRelay ?? true }

    /// neither end has closed it
    var isOpen: Bool { connection.closeReason() == nil }
}

/// A WebSocket to a node's direct listener: JSON text both ways, the node speaking first. A ping every
/// 5 s, and a path that hears nothing at all for 15 s (no frame, ack or pong) ends: Wi-Fi can go silent
/// without a word. A video pane's frames come on it as binary messages (FrameSocket); a call pane's go both ways
/// as binary messages (CallSocket).
final class DirectSocket: CallSocket {
    static var pingEvery: Duration = .seconds(5)
    static var silence: TimeInterval = 15

    private let task: URLSessionWebSocketTask
    private let heard = Heard()
    private var ping: Task<Void, Never>?

    /// `most`: the biggest message it takes (a terminal's 1 MiB; a video frame's 4 MiB)
    init(url: URL, most: Int = 1 << 20) {
        var req = URLRequest(url: url)
        req.timeoutInterval = 5
        task = URLSession.shared.webSocketTask(with: req)
        task.maximumMessageSize = most
        task.resume()
        let every = Self.pingEvery, silence = Self.silence
        ping = Task { [task, heard] in
            while !Task.isCancelled {
                try? await Task.sleep(for: every)
                guard !Task.isCancelled else { return }
                if heard.since > silence {
                    task.cancel(with: .goingAway, reason: nil)
                    return
                }
                task.sendPing { error in
                    if error != nil { task.cancel(with: .goingAway, reason: nil) } else { heard.now() }
                }
            }
        }
    }

    func send(_ frame: [String: Any]) {
        guard let data = try? JSONSerialization.data(withJSONObject: frame) else { return }
        task.send(.string(String(decoding: data, as: UTF8.self))) { [task] error in
            if error != nil { task.cancel(with: .goingAway, reason: nil) }
        }
    }

    func receive() async throws -> [String: Any] {
        let message = try await task.receive()
        heard.now()
        switch message {
        case .string(let text): return (try? JSONSerialization.jsonObject(with: Data(text.utf8))) as? [String: Any] ?? [:]
        case .data(let data): return (try? JSONSerialization.jsonObject(with: data)) as? [String: Any] ?? [:]
        @unknown default: return [:]
        }
    }

    /// The next binary message; text ones (nothing the node sends after attaching) are passed over.
    func receiveFrame() async throws -> Data {
        while true {
            let message = try await task.receive()
            heard.now()
            if case .data(let data) = message { return data }
        }
    }

    var pingsItself: Bool { true }

    /// A call's frame up: one binary message.
    func sendFrame(_ wire: Data) {
        task.send(.data(wire)) { [task] error in
            if error != nil { task.cancel(with: .goingAway, reason: nil) }
        }
    }

    /// The same, then `sent` once it has gone (or failed).
    func sendFrame(_ wire: Data, sent: @escaping @Sendable () -> Void) {
        task.send(.data(wire)) { [task] error in
            if error != nil { task.cancel(with: .goingAway, reason: nil) }
            sent()
        }
    }

    /// A call's frame down; text after the attach is nothing a call's node sends, so the path ends.
    func receiveCallFrame() async throws -> Data {
        let message = try await task.receive()
        heard.now()
        guard case .data(let data) = message else { throw DirectRefused() }
        return data
    }

    func close() {
        ping?.cancel()
        task.cancel(with: .normalClosure, reason: nil)
    }

    deinit { ping?.cancel() }

    /// when it last heard anything, from any thread
    private final class Heard: @unchecked Sendable {
        private let lock = NSLock()
        private var at = Date()
        func now() { lock.withLock { at = Date() } }
        var since: TimeInterval { lock.withLock { Date().timeIntervalSince(at) } }
    }
}

/// A receiver's frames in seq order, whichever path each came by: the next one is taken at once, one
/// above it is held until the gap fills (from the other path) or for 2 s (TerminalSession.gapHold), and
/// one at or below the last is dropped, as a copy.
struct SeqOrder<Frame> {
    /// held past this many, the gap is skipped at once
    static var most: Int { 4096 }

    /// the highest seq taken; nil before the first (which is 0)
    private(set) var last: UInt64?
    private var held: [UInt64: Frame] = [:]
    /// gaps carried on past
    private(set) var skipped = 0

    var holding: Bool { !held.isEmpty }

    /// What to take now, in order: this frame and any held after it, or nothing while it's held or a copy.
    mutating func offer(_ seq: UInt64, _ frame: Frame) -> [Frame] {
        let next = last.map { $0 &+ 1 } ?? 0
        if let last, seq <= last { return [] }
        guard seq == next else {
            held[seq] = frame
            return held.count > Self.most ? skipGap() : []
        }
        last = seq
        return [frame] + drain()
    }

    /// The gap didn't fill: go on from the lowest held.
    mutating func skipGap() -> [Frame] {
        guard let lowest = held.keys.min(), let first = held.removeValue(forKey: lowest) else { return [] }
        skipped += 1
        last = lowest
        return [first] + drain()
    }

    private mutating func drain() -> [Frame] {
        var out: [Frame] = []
        while let last, let frame = held.removeValue(forKey: last &+ 1) {
            out.append(frame)
            self.last = last &+ 1
        }
        return out
    }
}

/// What this app sent on a direct path that the node hasn't acked: sent again on the next path when that
/// one drops, so nothing in flight is lost however long the path stalled first. Sends wait while half the
/// window is used; past 1,024 frames or 1 MiB the path counts as dead.
struct Unacked {
    static let mostFrames = 1024
    static let mostBytes = 1 << 20

    private(set) var frames: [(seq: UInt64, frame: Frame, size: Int, at: Date)] = []
    private(set) var bytes = 0

    mutating func add(_ seq: UInt64, _ frame: Frame, at now: Date = Date()) {
        let size = frame.term?.data?.utf8.count ?? 0
        frames.append((seq, frame, size, now))
        bytes += size
    }

    /// the node took everything up to `seq`
    mutating func acked(through seq: UInt64) {
        let done = frames.prefix { $0.seq <= seq }
        bytes -= done.reduce(0) { $0 + $1.size }
        frames.removeFirst(done.count)
    }

    var full: Bool { frames.count > Self.mostFrames || bytes > Self.mostBytes }

    /// half the window used: what's sent next waits for acks, so fast sending can't push a healthy path past it
    var half: Bool { frames.count >= Self.mostFrames / 2 || bytes >= Self.mostBytes / 2 }

    /// the oldest not acked, when it went
    var oldest: Date? { frames.first?.at }

    /// all of them, in order, to send again; none kept
    mutating func takeAll() -> [Frame] {
        defer { frames = []; bytes = 0 }
        return frames.map(\.frame)
    }
}

/// This device's own addresses (IPv4 and IPv6, as text, lowercase), to tell whether a node is on it.
enum LocalAddresses {
    static func mine() -> Set<String> {
        var out = Set<String>()
        var list: UnsafeMutablePointer<ifaddrs>?
        guard getifaddrs(&list) == 0, let first = list else { return out }
        defer { freeifaddrs(list) }
        for item in sequence(first: first, next: { $0.pointee.ifa_next }) {
            guard let addr = item.pointee.ifa_addr else { continue }
            var host = [CChar](repeating: 0, count: Int(NI_MAXHOST))
            let family = Int32(addr.pointee.sa_family)
            guard family == AF_INET || family == AF_INET6,
                  getnameinfo(addr, socklen_t(addr.pointee.sa_len), &host, socklen_t(host.count), nil, 0, NI_NUMERICHOST) == 0
            else { continue }
            out.insert(String(cString: host).split(separator: "%").first.map(String.init)?.lowercased() ?? "")
        }
        out.remove("")
        return out
    }
}
