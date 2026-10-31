import XCTest
@testable import Message_Board

/// This Mac's node over its local API (MB-730; docs/dev/node-local.md): what the app signs to attach, the attach, the
/// state, and This Mac's row following it. A scripted node stands in for the socket; nothing here touches the Keychain.
final class LocalNodeTests: XCTestCase {
    /// A node's side of the socket: what it says is queued; what the app sent is kept.
    final class Scripted: LocalSocket, @unchecked Sendable {
        private let lock = NSLock()
        private var sent: [String] = []
        private let lines: AsyncStream<String>
        private let said: AsyncStream<String>.Continuation
        private(set) var closed = false

        init() {
            var c: AsyncStream<String>.Continuation!
            lines = AsyncStream { c = $0 }
            said = c
        }

        func say(_ object: [String: Any]) { said.yield(LocalNodeWire.line(object)) }
        func hangUp() { said.finish() }
        func send(_ text: String) async throws { lock.withLock { sent.append(text) } }
        func receive() async throws -> String {
            var it = lines.makeAsyncIterator()
            guard let next = await it.next() else { throw LocalNodeError(description: "dropped") }
            return next
        }
        func close() { lock.withLock { closed = true }; said.finish() }
        var heard: [[String: Any]] { lock.withLock { sent.compactMap(LocalNodeWire.parse) } }
    }

    static let state: [String: Any] = [
        "machine": "studio", "version": "0.4.4", "core": ["up": true],
        "sessions": [["agent": "loupe", "state": "working"]],
        "extensions": [["id": "github", "version": "0.10.0", "state": "running"]],
    ]

    func testWhatIsSignedNamesEverythingItCovers() {
        // the node's own test has the same string (node/src/local.rs: the_attach_payload_names_everything_it_covers)
        let p = LocalNodeWire.payload(machine: "studio", workspace: "ws_1", node: "Tm9kZQ==", app: "QXBw")
        XCTAssertEqual(p, "pointman-local-attach-v1\nstudio\nws_1\nTm9kZQ==\nQXBw")
        XCTAssertFalse(p.hasPrefix("{"), "never JSON, so no signed request is one")
    }

    func testItAttachesBySigningWhatTheNodeSaid() async throws {
        let node = Scripted()
        node.say(["t": "hello", "v": 1, "machine": "studio", "challenge": "Tm9kZQ=="])
        node.say(["t": "local_attached", "machine": "studio", "version": "0.4.4", "device": "the Mac"])
        let session = LocalNodeSession(socket: node)
        var signed: [String] = []
        try await session.attach(workspace: "ws_1", sign: { payload in
            signed.append(payload)
            return ("AAAA-BBBB-CCCC-DDDD", "c2ln")
        }, challenge: Array(repeating: 7, count: 16))
        let app = Data(Array(repeating: UInt8(7), count: 16)).base64EncodedString()
        XCTAssertEqual(signed, ["pointman-local-attach-v1\nstudio\nws_1\nTm9kZQ==\n\(app)"])
        let line = try XCTUnwrap(node.heard.first)
        XCTAssertEqual(line["t"] as? String, "local_attach")
        XCTAssertEqual(line["device"] as? String, "AAAA-BBBB-CCCC-DDDD")
        XCTAssertEqual(line["challenge"] as? String, app)
        XCTAssertEqual(line["signature"] as? String, "c2ln")
        XCTAssertEqual(session.machine, "studio")
    }

    func testARefusalIsTheNodesWord() async {
        let node = Scripted()
        node.say(["t": "hello", "v": 1, "machine": "studio", "challenge": "Tm9kZQ=="])
        node.say(["t": "local_refused", "why": "untrusted"])
        let session = LocalNodeSession(socket: node)
        do {
            try await session.attach(workspace: "ws_1", sign: { _ in ("x", "y") })
            XCTFail("attached")
        } catch {
            XCTAssertEqual(error as? LocalNodeError, LocalNodeError(description: "untrusted"))
        }
    }

    func testTheStateIsRead() throws {
        let s = try XCTUnwrap(LocalNodeState.parse(Self.state))
        XCTAssertEqual(s.machine, "studio")
        XCTAssertEqual(s.version, "0.4.4")
        XCTAssertTrue(s.coreUp)
        XCTAssertEqual(s.sessions, [.init(agent: "loupe", state: "working")])
        XCTAssertEqual(s.extensions, [.init(id: "github", version: "0.10.0", state: "running")])
        XCTAssertNil(LocalNodeState.parse(["version": "1"]), "no machine, no state")
        var down = Self.state
        down["core"] = ["up": false]
        XCTAssertEqual(LocalNodeState.parse(down)?.coreUp, false)
    }

    @MainActor
    func testItKeepsTheStateAndGoesBackWhenTheNodeDrops() async throws {
        var sockets: [Scripted] = []
        let node = LocalNode()
        node.waits = (.milliseconds(20), .milliseconds(40))
        node.sign = { _ in ("AAAA-BBBB-CCCC-DDDD", "c2ln") }
        node.connect = { _ in
            let s = Scripted()
            s.say(["t": "hello", "v": 1, "machine": "studio", "challenge": "Tm9kZQ=="])
            s.say(["t": "local_attached", "machine": "studio", "version": "0.4.4", "device": "the Mac"])
            s.say(["t": "res", "id": 1, "ok": true, "state": Self.state])
            sockets.append(s)
            return s
        }
        var seen: [LocalNodeState?] = []
        node.onChange = { seen.append($0) }
        node.start(workspace: "ws_1")
        try await until { node.state != nil }
        XCTAssertEqual(node.state?.coreUp, true)
        // a change is pushed
        var changed = Self.state
        changed["core"] = ["up": false]
        sockets[0].say(["t": "event", "op": "node.state", "state": changed])
        try await until { node.state?.coreUp == false }
        // the node drops: nil, then attached again
        sockets[0].hangUp()
        try await until { sockets.count > 1 && node.state != nil }
        XCTAssertEqual(node.state?.coreUp, true, "the new session's state")
        XCTAssertTrue(seen.contains { $0 == nil }, "the drop was shown")
        node.stop()
        XCTAssertNil(node.state)
    }

    @MainActor
    func testAWorkspaceChangeAttachesAgainAndTheSameOneDoesNot() async throws {
        var signed: [String] = []
        var sockets: [Scripted] = []
        let node = LocalNode()
        node.waits = (.milliseconds(20), .milliseconds(40))
        node.sign = { payload in signed.append(payload); return ("AAAA-BBBB-CCCC-DDDD", "c2ln") }
        node.connect = { _ in
            let s = Scripted()
            s.say(["t": "hello", "v": 1, "machine": "studio", "challenge": "Tm9kZQ=="])
            s.say(["t": "local_attached", "machine": "studio", "version": "0.4.4", "device": "the Mac"])
            s.say(["t": "res", "id": 1, "ok": true, "state": Self.state])
            sockets.append(s)
            return s
        }
        node.start(workspace: "ws_1")
        try await until { node.state != nil }
        node.start(workspace: "ws_1")
        XCTAssertEqual(sockets.count, 1, "the same workspace does nothing")
        node.start(workspace: "ws_2")
        try await until { sockets.count == 2 && node.state != nil }
        try await until { sockets[0].closed }
        XCTAssertTrue(signed.last?.contains("\nws_2\n") == true, "attached as the new workspace")
        node.stop()
        XCTAssertNil(node.state, "signing out detaches")
        try await until { sockets[1].closed }
    }

    @MainActor
    func testTheNodesWordThatItClosedEndsTheSession() async throws {
        let node = LocalNode()
        node.waits = (.milliseconds(500), .milliseconds(500))
        node.sign = { _ in ("x", "y") }
        let s = Scripted()
        node.connect = { _ in
            s.say(["t": "hello", "v": 1, "machine": "studio", "challenge": "Tm9kZQ=="])
            s.say(["t": "local_attached", "machine": "studio", "version": "0.4.4", "device": "the Mac"])
            s.say(["t": "res", "id": 1, "ok": true, "state": Self.state])
            s.say(["t": "local_closed", "why": "this device is no longer trusted here"])
            return s
        }
        node.start(workspace: "ws_1")
        try await until { node.lastError != nil }
        XCTAssertEqual(node.lastError, "this device is no longer trusted here")
        XCTAssertNil(node.state)
        node.stop()
    }

    func testThisMacsRowFollowsItsNode() {
        func info(_ machine: String, online: Bool, version: String? = "0.4.0", via: String = "stream") -> NodeInfo {
            NodeInfo(node: "node-\(machine)", machine: machine, version: version, via: via, online: online)
        }
        let list: [NodeInfo]? = [info("studio", online: true), info("nixos", online: true)]
        // its link to core is down: the node says so before core does
        let down = list.with(local: LocalNodeFacts(machine: "studio", version: "0.4.4", coreUp: false))
        XCTAssertEqual(down?.map(\.online), [false, true])
        XCTAssertEqual(down?.first?.version, "0.4.4")
        // core thinks it's away; the node, here, knows better
        let away: [NodeInfo]? = [info("studio", online: false)]
        XCTAssertEqual(away.with(local: LocalNodeFacts(machine: "studio", version: "", coreUp: true))?.first?.online, true)
        XCTAssertEqual(away.with(local: LocalNodeFacts(machine: "studio", version: "", coreUp: true))?.first?.version, "0.4.0",
                       "no version from the node leaves core's")
        // no local node, or another machine's: untouched
        XCTAssertEqual(list.with(local: nil), list)
        XCTAssertEqual(list.with(local: LocalNodeFacts(machine: "elsewhere", version: "9", coreUp: false)), list)
        // the Python node (via http) isn't the stream node's row
        let python: [NodeInfo]? = [info("studio", online: true, via: "http")]
        XCTAssertEqual(python.with(local: LocalNodeFacts(machine: "studio", version: "9", coreUp: false)), python)
        XCTAssertNil(([NodeInfo]?).none.with(local: LocalNodeFacts(machine: "studio", version: "9", coreUp: false)))
    }

    @MainActor
    private func until(_ done: @MainActor () -> Bool, seconds: Double = 5) async throws {
        let end = Date().addingTimeInterval(seconds)
        while !done() {
            if Date() > end { return XCTFail("timed out") }
            try await Task.sleep(for: .milliseconds(10))
        }
    }
}
