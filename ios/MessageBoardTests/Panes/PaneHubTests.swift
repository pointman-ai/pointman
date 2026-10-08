import XCTest
#if os(macOS)
@testable import Message_Board
#else
@testable import MessageBoard
#endif

/// Panes (MB-342): one stream carries all of an app's panes; frames find their pane by id, even one
/// that beats the open's answer, and a pane gone too long is opened again in the same slot.
@MainActor
final class PaneHubTests: XCTestCase {
    final class FakeSocket: TermSocket {
        var sent: [[String: Any]] = []
        var closed = false
        private var waiting: CheckedContinuation<[String: Any], Error>?
        private var queued: [[String: Any]] = []

        func send(_ frame: [String: Any]) { sent.append(frame) }
        func close() { closed = true; waiting?.resume(throwing: CancellationError()); waiting = nil }
        func push(_ frame: [String: Any]) {
            if let w = waiting { waiting = nil; w.resume(returning: frame) } else { queued.append(frame) }
        }
        func receive() async throws -> [String: Any] {
            if !queued.isEmpty { return queued.removeFirst() }
            return try await withCheckedThrowingContinuation { waiting = $0 }
        }
    }

    var sockets: [FakeSocket] = []
    var opens = 0

    func hub(early: [String: Any]? = nil) -> PaneHub {
        PaneHub(connect: { [unowned self] in
            let s = FakeSocket()
            sockets.append(s)
            return s
        }, open: { [unowned self] r in
            opens += 1
            try? await Task.sleep(for: .milliseconds(20))               // the stream connects meanwhile
            if let early { sockets.last?.push(early) }                  // the node is quicker than core's answer
            try? await Task.sleep(for: .milliseconds(20))
            return PaneOpened(id: "pane_\(opens)", extension: r.ext, machine: "mac-m4", state: "opening", format: .blocks,
                              snapshot: .init(format: .blocks, blocks: .array([])))
        })
    }

    static let request = PaneRequest(ext: "github", open: "view", target: .object(["url": .string("https://github.com/x/y/pull/1")]))

    func testOneStreamManyPanes() async throws {
        let hub = hub()
        let a = try await hub.open(Self.request)
        let b = try await hub.open(Self.request)
        XCTAssertEqual(sockets.count, 1)
        sockets[0].push(["t": "pane_ctl", "id": "pane_2", "op": "opened", "format": "blocks", "title": "Two"])
        try await Task.sleep(for: .milliseconds(50))
        XCTAssertEqual(hub.session(b)?.title, "Two")
        XCTAssertNil(hub.session(a)?.title)
        hub.close(a)
        XCTAssertEqual(sockets[0].sent.last?["op"] as? String, "close")
        XCTAssertFalse(sockets[0].closed)
        PaneHub.lingerFor = .milliseconds(50)
        defer { PaneHub.lingerFor = .seconds(120) }
        hub.close(b)
        XCTAssertFalse(sockets[0].closed, "the stream stays a while, so the next open is quick")
        try await Task.sleep(for: .milliseconds(150))
        XCTAssertTrue(sockets[0].closed, "then goes, with no panes left")
    }

    /// shipwright, 5179 [5451]: a pane core no longer holds (`gone`, after a deploy or the app away)
    /// opens again in its place; one its extension closed stays shut.
    func testAGonePaneOpensAgainInItsSlot() async throws {
        let hub = hub()
        let slot = try await hub.open(Self.request)
        sockets[0].push(["t": "pane_ctl", "id": "pane_1", "op": "opened", "format": "blocks"])
        sockets[0].push(["t": "pane_ctl", "id": "pane_1", "op": "closed", "reason": "gone"])
        try await Task.sleep(for: .milliseconds(600))
        XCTAssertEqual(opens, 2)
        XCTAssertEqual(hub.session(slot)?.id, "pane_2", "the same slot, opened again")

        sockets[0].push(["t": "pane_ctl", "id": "pane_2", "op": "closed", "reason": "stopped"])
        try await Task.sleep(for: .milliseconds(600))
        XCTAssertEqual(opens, 2, "the extension's own close stays shut")
    }

    /// What the person is looking at goes with each open and to each pane.
    func testContextGoesWithOpensAndToPanes() async throws {
        var asked: [PaneRequest] = []
        let hub = PaneHub(connect: { [unowned self] in
            let s = FakeSocket()
            sockets.append(s)
            return s
        }, open: { r in
            asked.append(r)
            return PaneOpened(id: "pane_\(asked.count)", extension: r.ext, state: "opening", format: .blocks)
        })
        hub.context(PaneContext(thread: "thr_4159"))
        _ = try await hub.open(Self.request)
        XCTAssertEqual(asked.first?.context.thread, "thr_4159")
        sockets[0].push(["t": "pane_ctl", "id": "pane_1", "op": "opened", "format": "blocks"])
        try await Task.sleep(for: .milliseconds(50))
        hub.context(PaneContext(thread: "thr_5179"))
        let sent = sockets[0].sent.last { $0["op"] as? String == "context" }
        XCTAssertEqual((sent?["context"] as? [String: Any])?["thread"] as? String, "thr_5179")
    }

    func testAFrameBeforeTheOpensAnswerWaitsForIt() async throws {
        let hub = hub(early: ["t": "pane_ctl", "id": "pane_1", "op": "opened", "format": "blocks", "title": "Early"])
        let slot = try await hub.open(Self.request)
        XCTAssertEqual(hub.session(slot)?.title, "Early")
        XCTAssertEqual(hub.session(slot)?.phase, .live)
    }

    func testAwayTooLongOpensAgainInTheSameSlot() async throws {
        let hub = hub()
        let slot = try await hub.open(Self.request)
        XCTAssertEqual(hub.session(slot)?.id, "pane_1")
        hub.wentAway()
        await hub.cameBack()                                            // a blip: asks for the content again
        XCTAssertEqual(hub.session(slot)?.id, "pane_1")
        XCTAssertEqual(opens, 1)
        await hub.reopenAll()
        XCTAssertEqual(hub.session(slot)?.id, "pane_2")
        XCTAssertEqual(hub.session(slot)?.request, Self.request)
    }

    func testTheOpensBody() {
        var r = Self.request
        r.machine = "nixos"
        r.context.thread = "thr_4159"
        let body = r.body
        XCTAssertEqual(body["extension"] as? String, "github")
        XCTAssertEqual(body["machine"] as? String, "nixos")
        XCTAssertEqual((body["context"] as? [String: Any])?["thread"] as? String, "thr_4159")
        XCTAssertEqual((body["target"] as? [String: Any])?["url"] as? String, "https://github.com/x/y/pull/1")
    }

    /// P5: the first panes' requests, and an extension no node runs is left alone for a while.
    func testTheFirstPanesAndAnExtensionNoNodeRuns() {
        XCTAssertEqual(PaneRequest.gitHub(URL(string: "https://github.com/a/b/pull/42")!),
                       PaneRequest(ext: "github", open: "view", target: .object(["url": .string("https://github.com/a/b/pull/42")])))
        XCTAssertEqual(PaneRequest.accounts(source: "rota/accounts@mac-m4").machine, "mac-m4")
        XCTAssertNil(PaneRequest.accounts(source: nil).machine)
        let hub = hub()
        XCTAssertFalse(hub.isUnavailable("github"))
        hub.markUnavailable("github")
        XCTAssertTrue(hub.isUnavailable("github"))
        XCTAssertFalse(hub.isUnavailable("rota"))
    }
}
