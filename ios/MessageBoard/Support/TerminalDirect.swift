import CryptoKit
import Foundation
import IrohLib

// Direct paths (docs/dev/terminals.md, "Direct paths"; James, thread 6216 [6650]; shipwright, thread 6653):
// once core has opened a terminal, its frames take the fastest path this app can reach, the node's own
// listener on this Mac (127.0.0.1) or on one of the machine's addresses on the same network. Core still
// opens and closes every terminal, and carries its frames while no path is attached. Each end proves it
// holds the terminal's key before anything flows, so a stranger on the network can't attach, and the
// frames are the same sealed ones whichever way they go. Away from home it's iroh (phase 2): a QUIC
// stream to the node by its iroh ID, direct when the two networks allow and through n0's relay when they
// don't. Shared with the Mac; TerminalSession uses it.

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

    /// `direct` on an `opened` frame, beside its op or under it: the listener's port and addresses, iroh's ID
    /// and relay, or both. nil when it has none, a port that isn't one, or neither a port nor iroh.
    init?(opened frame: [String: Any]) {
        guard let d: [String: Any] = TermFrame.field(frame, "direct") else { return nil }
        let port = (d["port"] as? NSNumber)?.intValue
        if d["port"] != nil, !(1...65535).contains(port ?? 0) { return nil }
        let iroh = (d["iroh"] as? String).flatMap { $0.isEmpty ? nil : $0 }
        guard port != nil || iroh != nil else { return nil }
        self.init(port: port,
                  addrs: ((d["addrs"] as? [Any]) ?? []).compactMap { $0 as? String }.filter { $0.count <= 64 }.prefix(8).map { $0 },
                  iroh: iroh, relay: d["relay"] as? String)
    }

    /// The listener on this machine: the Mac only, since no node listens on a phone, and only when the
    /// terminal's machine is this one (one of its addresses is ours, or it named none), so a terminal on
    /// another machine doesn't knock on this Mac's own node first (loupe, 6653 [6737]).
    func loopback(mine: Set<String>) -> URL? {
        #if os(macOS)
        guard port != nil, addrs.isEmpty || addrs.contains(where: { mine.contains($0.lowercased()) }) else { return nil }
        return url("127.0.0.1")
        #else
        return nil
        #endif
    }

    /// The machine's own addresses, tried together.
    var lan: [URL] { addrs.compactMap(url) }

    /// `ws://192.168.1.20:7744/term`, `ws://[fd7a::1]:7744/term`: only what an address is made of (no
    /// zone, no host names), since core checks the shape and not what's in it.
    func url(_ host: String) -> URL? {
        guard let port, !host.isEmpty, host.allSatisfy({ $0.isHexDigit || $0 == "." || $0 == ":" }) else { return nil }
        return URL(string: "ws://\(host.contains(":") ? "[\(host)]" : host):\(port)/term")
    }
}

struct DirectRefused: Error {}

/// Attaching on a path: the node's hello with its challenge, this app's challenge and proof, then the
/// node's proof, which is checked before anything is trusted to the path.
enum TermAttach {
    static let info = Data("pointman-term-attach-v1".utf8)

    /// HKDF-SHA256 of the terminal's key, no salt: never the key the frames are sealed with.
    static func key(_ terminal: SymmetricKey) -> SymmetricKey {
        HKDF<SHA256>.deriveKey(inputKeyMaterial: terminal, info: info, outputByteCount: 32)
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
    static func attach(_ socket: TermSocket, id: String, key: SymmetricKey) async throws {
        let hello = try await socket.receive()
        guard hello["t"] as? String == "hello", (hello["v"] as? NSNumber)?.intValue == 1,
              let theirs = (hello["challenge"] as? String).flatMap({ Data(base64Encoded: $0) }), theirs.count == 16
        else { throw DirectRefused() }
        let mine = challenge()
        socket.send(["t": "term_attach", "id": id, "challenge": mine.base64EncodedString(),
                     "proof": proof("app", challenge: theirs, id: id, key: key).base64EncodedString()])
        let reply = try await socket.receive()
        guard reply["t"] as? String == "term_attached", reply["id"] as? String == id,
              let proof = (reply["proof"] as? String).flatMap({ Data(base64Encoded: $0) }),
              verify(proof, "node", challenge: mine, id: id, key: key)
        else { throw DirectRefused() }
    }

    /// Somewhere to try: how it's reached, how long it gets to open and attach, and how to open it.
    struct Place {
        let path: TermPath
        let timeout: Duration
        let open: @Sendable () async throws -> TermSocket
    }

    /// WebSocket places, each opened with `dial`, all with the one timeout.
    static func first(_ places: [(url: URL, path: TermPath)], id: String, key: SymmetricKey, timeout: Duration,
                      dial: @escaping (URL) -> TermSocket) async -> (socket: TermSocket, path: TermPath)? {
        await first(places.map { place in Place(path: place.path, timeout: timeout) { dial(place.url) } }, id: id, key: key)
    }

    /// Tries each place together and keeps the first that attaches; the rest are closed. nil when none did
    /// within its time. Each ends by its deadline however its open goes (an iroh connect may not hear a
    /// cancel), and one that opens late is closed.
    static func first(_ places: [Place], id: String, key: SymmetricKey) async -> (socket: TermSocket, path: TermPath)? {
        await withTaskGroup(of: (socket: TermSocket, path: TermPath)?.self) { group in
            for place in places {
                group.addTask {
                    let held = Held()
                    let timer = Task { try? await Task.sleep(for: place.timeout); if !Task.isCancelled { held.end() } }
                    defer { timer.cancel() }
                    do {
                        let socket = try await held.open(place.open)
                        try await withTaskCancellationHandler {
                            try await attach(socket, id: id, key: key)
                        } onCancel: { socket.close() }
                        guard !Task.isCancelled else { socket.close(); return nil }
                        return (socket, place.path)
                    } catch {
                        held.end()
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
/// names its iroh ID, on n0's relays; a stream per terminal to the node by that ID, ALPN `pointman/term/1`.
enum IrohPaths {
    static let alpn = Data("pointman/term/1".utf8)

    @MainActor private static var bound: Task<Endpoint, Error>?

    /// this app's endpoint, bound once (again after a failed bind)
    @MainActor static func endpoint() async throws -> Endpoint {
        let task = bound ?? Task {
            let builder = EndpointBuilder()
            builder.applyN0()
            return try await builder.bind()
        }
        bound = task
        do { return try await task.value } catch { bound = nil; throw error }
    }

    /// A stream to the node by its iroh ID (and relay), ready for the attach.
    static func dial(node: String, relay: String?) async throws -> TermSocket {
        let endpoint = try await endpoint()
        return try await IrohLink.open(endpoint, to: EndpointAddr(id: try EndpointId.fromString(s: node), relayUrl: relay, addresses: []))
    }
}

/// One terminal's bidirectional stream to its node over iroh: the listener's messages, one JSON per line.
/// The app opens it and writes an empty line first, since the node only sees a stream once something's
/// written on it, then the node says hello as on the listener.
final class IrohLink: TermSocket, RelayAware, @unchecked Sendable {
    private let connection: Connection
    private let sending: SendStream
    private let receiving: RecvStream
    /// what's read and not yet a whole line (receive has one caller at a time)
    private var buffer = Data()
    private let outbox: AsyncStream<Data>.Continuation
    private var writer: Task<Void, Never>?

    static func open(_ endpoint: Endpoint, to addr: EndpointAddr) async throws -> IrohLink {
        let connection = try await endpoint.connect(addr: addr, alpn: IrohPaths.alpn)
        let stream = try await connection.openBi()
        let link = IrohLink(connection, stream)
        link.write(Data("\n".utf8))
        return link
    }

    private init(_ connection: Connection, _ stream: BiStream) {
        self.connection = connection
        sending = stream.send()
        receiving = stream.recv()
        let (lines, outbox) = AsyncStream<Data>.makeStream()
        self.outbox = outbox
        writer = Task { [sending, connection] in
            for await chunk in lines {                    // in order, one at a time
                do { try await sending.writeAll(buf: chunk) } catch {
                    try? connection.close(errorCode: 0, reason: Data())
                    return
                }
            }
        }
    }

    private func write(_ data: Data) { outbox.yield(data) }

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
            let chunk = try await receiving.read(sizeLimit: 64 << 10)
            guard !chunk.isEmpty, buffer.count + chunk.count <= 2 << 20 else { throw DirectRefused() }   // ended, or no line in 2 MiB
            buffer.append(chunk)
        }
    }

    func close() {
        outbox.finish()
        writer?.cancel()
        try? connection.close(errorCode: 0, reason: Data())
    }

    /// iroh's selected path is a relay's (or it hasn't picked one yet)
    var relayed: Bool { connection.paths().first(where: \.isSelected)?.isRelay ?? true }
}

/// A WebSocket to a node's direct listener: JSON text both ways, the node speaking first. A ping every
/// 5 s, and a path that hears nothing at all for 15 s (no frame, ack or pong) ends: Wi-Fi can go silent
/// without a word.
final class DirectSocket: TermSocket {
    static var pingEvery: Duration = .seconds(5)
    static var silence: TimeInterval = 15

    private let task: URLSessionWebSocketTask
    private let heard = Heard()
    private var ping: Task<Void, Never>?

    init(url: URL) {
        var req = URLRequest(url: url)
        req.timeoutInterval = 5
        task = URLSession.shared.webSocketTask(with: req)
        task.maximumMessageSize = 1 << 20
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

    private(set) var frames: [(seq: UInt64, frame: [String: Any], size: Int, at: Date)] = []
    private(set) var bytes = 0

    mutating func add(_ seq: UInt64, _ frame: [String: Any], at now: Date = Date()) {
        let size = (frame["data"] as? String)?.utf8.count ?? 0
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
    mutating func takeAll() -> [[String: Any]] {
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
