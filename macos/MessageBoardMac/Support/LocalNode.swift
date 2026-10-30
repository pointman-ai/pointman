import Foundation
import OSLog

// This Mac's node, asked without core (MB-730; docs/dev/node-local.md). The node's listener on 127.0.0.1 is up
// whenever the node is; `/local` on it is a WebSocket the app attaches to with its device key, no core in the
// path, and then asks for the node's state (`node.state`) and hears each change (`node.watch`). The state is what
// This Mac's row shows (AppModel.localNode), so it is right at once and when core can't be reached.
//
// Attach: the node says `hello` with a challenge; the app signs a payload that names this machine, its workspace
// and both challenges with its device key (DeviceKey.sign: `pointman-sig-v1\n` + payload) and says
// `local_attach`. The payload is never JSON, so a request signed for anything else can't attach, and a recorded
// attach is useless: the node's challenge is new each time. The connection is the session: it ends when the node
// says `local_closed` (8 h, the device no longer trusted there, the node's key changed) or drops, and the app
// attaches again after a wait that doubles to 15 s.

/// What the node says of itself, as `node.state` gives it.
struct LocalNodeState: Equatable {
    struct Session: Equatable { let agent: String; let state: String }
    struct Extension: Equatable { let id: String; let version: String?; let state: String? }
    let machine: String
    let version: String
    /// whether the node's stream to core is up (false: the node is fine and core isn't reachable from it)
    let coreUp: Bool
    let sessions: [Session]
    let extensions: [Extension]

    /// A `state` object as the node sends it; nil for one that lacks its machine.
    static func parse(_ json: [String: Any]) -> LocalNodeState? {
        guard let machine = json["machine"] as? String else { return nil }
        let core = (json["core"] as? [String: Any])?["up"] as? Bool ?? false
        let sessions = (json["sessions"] as? [[String: Any]] ?? []).compactMap { s -> Session? in
            guard let agent = s["agent"] as? String else { return nil }
            return Session(agent: agent, state: s["state"] as? String ?? "")
        }
        let extensions = (json["extensions"] as? [[String: Any]] ?? []).compactMap { e -> Extension? in
            guard let id = (e["id"] as? String) ?? (e["name"] as? String) else { return nil }
            return Extension(id: id, version: e["version"] as? String, state: e["state"] as? String)
        }
        return LocalNodeState(machine: machine, version: json["version"] as? String ?? "", coreUp: core,
                              sessions: sessions, extensions: extensions)
    }
}

/// The wire of `/local`: what is signed, and what each line looks like. Pure, so it is tested without a socket.
enum LocalNodeWire {
    static let domain = "pointman-local-attach-v1"

    /// What the app signs to attach (both challenges as the base64 they were sent in).
    static func payload(machine: String, workspace: String, node: String, app: String) -> String {
        "\(domain)\n\(machine)\n\(workspace)\n\(node)\n\(app)"
    }

    static func attach(device: String, challenge: String, signature: String) -> String {
        line(["t": "local_attach", "device": device, "challenge": challenge, "signature": signature])
    }

    static func request(id: Int, op: String) -> String { line(["t": "req", "id": id, "op": op]) }

    static func line(_ object: [String: Any]) -> String {
        let data = (try? JSONSerialization.data(withJSONObject: object, options: [.sortedKeys])) ?? Data("{}".utf8)
        return String(decoding: data, as: UTF8.self)
    }

    static func parse(_ text: String) -> [String: Any]? {
        (try? JSONSerialization.jsonObject(with: Data(text.utf8))) as? [String: Any]
    }
}

/// One WebSocket, as a session needs it (a fake in tests).
protocol LocalSocket: Sendable {
    func send(_ text: String) async throws
    func receive() async throws -> String
    func close()
}

struct LocalNodeError: Error, Equatable, CustomStringConvertible {
    let description: String
}

/// One attached session with the node: the hello, the attach, then requests.
final class LocalNodeSession: @unchecked Sendable {
    let socket: LocalSocket
    private(set) var machine = ""
    private var next = 0

    init(socket: LocalSocket) { self.socket = socket }

    /// Attaches: `sign` makes the device's fingerprint and signature over the payload. Throws with the node's word
    /// when it refuses (`untrusted`, `bad_signature`, `busy`).
    func attach(workspace: String, sign: (String) throws -> (device: String, signature: String),
                challenge: [UInt8] = (0..<16).map { _ in UInt8.random(in: 0...255) }) async throws {
        guard let hello = LocalNodeWire.parse(try await socket.receive()), hello["t"] as? String == "hello",
              let node = hello["challenge"] as? String, let name = hello["machine"] as? String
        else { throw LocalNodeError(description: "the node didn't say hello") }
        let app = Data(challenge).base64EncodedString()
        let signed = try sign(LocalNodeWire.payload(machine: name, workspace: workspace, node: node, app: app))
        try await socket.send(LocalNodeWire.attach(device: signed.device, challenge: app, signature: signed.signature))
        guard let answer = LocalNodeWire.parse(try await socket.receive()) else {
            throw LocalNodeError(description: "the node closed")
        }
        switch answer["t"] as? String {
        case "local_attached": machine = name
        case "local_refused": throw LocalNodeError(description: answer["why"] as? String ?? "refused")
        default: throw LocalNodeError(description: "the node answered \(answer["t"] as? String ?? "nothing")")
        }
    }

    /// Asks for an op and returns its `res`, skipping the events that come between.
    func ask(_ op: String, events: (LocalNodeState) -> Void = { _ in }) async throws -> [String: Any] {
        next += 1
        let id = next
        try await socket.send(LocalNodeWire.request(id: id, op: op))
        while true {
            guard let got = LocalNodeWire.parse(try await socket.receive()) else { continue }
            switch got["t"] as? String {
            case "res" where (got["id"] as? Int) == id:
                guard got["ok"] as? Bool == true else {
                    throw LocalNodeError(description: (got["error"] as? [String: Any])?["code"] as? String ?? "failed")
                }
                return got
            case "event":
                if let s = (got["state"] as? [String: Any]).flatMap(LocalNodeState.parse) { events(s) }
            case "local_closed":
                throw LocalNodeError(description: got["why"] as? String ?? "closed")
            default: continue
            }
        }
    }

    /// Hears pushed states until the node closes the session or the connection drops.
    func listen(_ events: (LocalNodeState) -> Void) async throws {
        while true {
            guard let got = LocalNodeWire.parse(try await socket.receive()) else { continue }
            switch got["t"] as? String {
            case "event":
                if let s = (got["state"] as? [String: Any]).flatMap(LocalNodeState.parse) { events(s) }
            case "local_closed":
                throw LocalNodeError(description: got["why"] as? String ?? "closed")
            default: continue
            }
        }
    }
}

/// URLSession's WebSocket as a [`LocalSocket`].
final class URLSessionLocalSocket: LocalSocket, @unchecked Sendable {
    private let task: URLSessionWebSocketTask
    private let session: URLSession

    init(url: URL) {
        session = URLSession(configuration: .ephemeral)
        task = session.webSocketTask(with: url)
        task.maximumMessageSize = 1 << 20
        task.resume()
    }

    func send(_ text: String) async throws { try await task.send(.string(text)) }

    func receive() async throws -> String {
        switch try await task.receive() {
        case .string(let s): return s
        case .data(let d): return String(decoding: d, as: UTF8.self)
        @unknown default: throw LocalNodeError(description: "an unknown message")
        }
    }

    func close() {
        task.cancel(with: .goingAway, reason: nil)
        session.invalidateAndCancel()
    }
}

/// This Mac's node, as the app keeps it: attached while the app runs and the node is there, its state kept current.
@MainActor @Observable
final class LocalNode {
    static let shared = LocalNode()
    nonisolated static let log = Logger(subsystem: "ai.aurelio.messageboard", category: "local-node")
    nonisolated static let defaultPort = 7744

    /// the node's state, nil while the app isn't attached (never attached, or the node is away)
    private(set) var state: LocalNodeState?
    /// why the last attach failed, for Settings
    private(set) var lastError: String?
    /// told on each change of `state`, for the model to show it
    @ObservationIgnored var onChange: ((LocalNodeState?) -> Void)?

    @ObservationIgnored private var task: Task<Void, Never>?
    @ObservationIgnored private var attachedWorkspace: String?
    @ObservationIgnored var connect: @Sendable (URL) -> LocalSocket = { URLSessionLocalSocket(url: $0) }
    /// the device's fingerprint and its signature over a payload
    @ObservationIgnored var sign: @Sendable (String) throws -> (device: String, signature: String) = { payload in
        (try DeviceKey.fingerprint(), try DeviceKey.sign(payload))
    }
    /// shortest and longest wait before attaching again
    @ObservationIgnored var waits: (min: Duration, max: Duration) = (.seconds(1), .seconds(15))

    /// Attaches to the node on this Mac and keeps its state, until `stop()`. `workspace` is the id the node pins its
    /// devices with. Calling it again with the same workspace does nothing; a different one ends the session and
    /// attaches again as that workspace.
    func start(workspace: String, port: Int = LocalNode.defaultPort) {
        if task != nil {
            guard workspace != attachedWorkspace else { return }
            stop()
        }
        attachedWorkspace = workspace
        let (connect, sign, waits) = (connect, sign, waits)
        task = Task { [weak self] in
            var wait = waits.min
            while !Task.isCancelled {
                guard let url = URL(string: "ws://127.0.0.1:\(port)/local") else { return }
                let socket = connect(url)
                let session = LocalNodeSession(socket: socket)
                do {
                    try await session.attach(workspace: workspace, sign: sign)
                    wait = waits.min
                    let first = try await session.ask("node.watch") { s in Task { @MainActor in self?.take(s) } }
                    if let s = (first["state"] as? [String: Any]).flatMap(LocalNodeState.parse) { self?.take(s) }
                    self?.failed(nil)
                    try await session.listen { s in Task { @MainActor in self?.take(s) } }
                } catch {
                    if !Task.isCancelled { self?.failed(String(describing: error)) }   // error-words: kept for the debug log only, never shown
                }
                socket.close()
                if Task.isCancelled { return }      // stopped or replaced: the next session owns the state now
                self?.take(nil)
                try? await Task.sleep(for: wait)
                wait = min(wait * 2, waits.max)
            }
        }
    }

    func stop() {
        task?.cancel()
        task = nil
        attachedWorkspace = nil
        take(nil)
    }

    private func take(_ new: LocalNodeState?) {
        guard new != state else { return }
        state = new
        onChange?(new)
    }

    private func failed(_ why: String?) {
        if why != lastError { lastError = why }
        if let why { Self.log.debug("not attached to this Mac's node: \(why, privacy: .public)") }
    }
}
