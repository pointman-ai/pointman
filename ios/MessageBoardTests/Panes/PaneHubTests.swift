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
    /// panes closed on core over HTTP (`DELETE …/panes/{id}`)
    var deleted: [String] = []

    override func setUp() { PaneHub.parkFor = .milliseconds(30) }
    override func tearDown() {
        PaneHub.parkFor = .seconds(2)
        // a hub's reader keeps it alive while its socket is open, and its retry kept opening rota every 15 s
        // after the test (configurate, thread 5827 [6974])
        sockets.forEach { $0.close() }
        sockets = []
    }

    func hub(early: [String: Any]? = nil, slow: Duration = .milliseconds(20)) -> PaneHub {
        PaneHub(connect: { [unowned self] in
            let s = FakeSocket()
            sockets.append(s)
            return s
        }, open: { [unowned self] r in
            opens += 1
            let n = opens
            try? await Task.sleep(for: slow)                            // the stream connects meanwhile
            if let early { sockets.last?.push(early) }                  // the node is quicker than core's answer
            try? await Task.sleep(for: .milliseconds(20))
            return PaneOpened(id: "pane_\(n)", extension: r.ext, machine: "mac-m4", state: "opening", format: .blocks,
                              snapshot: .init(format: .blocks, blocks: .array([])))
        }, close: { [unowned self] id in deleted.append(id) })
    }

    static let request = PaneRequest(ext: "github", open: "view", target: .object(["url": .string("https://github.com/x/y/pull/1")]))
    static let other = PaneRequest(ext: "rota", open: "accounts", target: .object([:]))

    func testOneStreamManyPanes() async throws {
        let hub = hub()
        let a = try await hub.open(Self.request)
        let b = try await hub.open(Self.other)
        XCTAssertEqual(sockets.count, 1)
        sockets[0].push(["t": "pane_ctl", "id": "pane_2", "op": "opened", "format": "blocks", "title": "Two"])
        try await Task.sleep(for: .milliseconds(50))
        XCTAssertEqual(hub.session(b)?.title, "Two")
        XCTAssertNil(hub.session(a)?.title)
        hub.close(a)
        try await Task.sleep(for: .milliseconds(80))
        XCTAssertEqual(sockets[0].sent.last?["op"] as? String, "close")
        XCTAssertEqual(deleted, ["pane_1"], "and over HTTP, so it reaches core even if the stream is down")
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

    // MARK: one open pane per view (shipwright, 5179 [6157]: rota's and GitHub's piled up on core)

    /// The same view in two slots is one pane on core; it closes when the last slot goes.
    func testTheSameViewInTwoSlotsIsOnePane() async throws {
        let hub = hub()
        let a = try await hub.open(Self.request)
        let b = try await hub.open(Self.request)
        XCTAssertEqual(opens, 1)
        XCTAssertTrue(hub.session(a) === hub.session(b))
        _ = try await hub.open(Self.request, in: a)                     // asked again in its own slot: kept
        XCTAssertEqual(opens, 1)
        hub.close(a)
        try await Task.sleep(for: .milliseconds(20))
        XCTAssertEqual(deleted, [], "the other slot still shows it")
        XCTAssertFalse(sockets[0].sent.contains { $0["op"] as? String == "close" })
        hub.close(b)
        try await Task.sleep(for: .milliseconds(80))
        XCTAssertEqual(deleted, ["pane_1"])
    }

    /// A view drawn anew (a new slot, the old one closed first): it gets the same pane back, nothing
    /// opened or closed on core.
    func testAViewDrawnAnewKeepsItsPane() async throws {
        let hub = hub()
        let old = try await hub.open(Self.request)
        hub.close(old)
        let new = try await hub.open(Self.request)
        try await Task.sleep(for: .milliseconds(80))
        XCTAssertEqual(opens, 1)
        XCTAssertEqual(deleted, [])
        XCTAssertEqual(hub.session(new)?.id, "pane_1")
    }

    /// A view that appears twice at once (two in the same second, in core's records) opens once.
    func testOpensAtOnceForOneViewAreOne() async throws {
        let hub = hub()
        let slot = UUID()
        async let one = hub.open(Self.request, in: slot)
        async let two = hub.open(Self.request, in: slot)
        async let elsewhere = hub.open(Self.request)
        _ = try await (one, two, elsewhere)
        XCTAssertEqual(opens, 1)
        XCTAssertEqual(deleted, [])
    }

    /// The same view asked for twice in one slot, its opens waking in either order: the pane is one open and
    /// is never closed. When the older ask woke first it found its slot taken by the newer one and closed the
    /// pane on core, which the newer then put in the slot, closed (flaky under load; iobugs, thread 7376).
    func testTwoAsksForOneViewInASlotNeverCloseIt() async throws {
        for round in 0..<12 {
            opens = 0
            deleted = []
            let hub = hub(slow: .milliseconds(Int.random(in: 1...10)))
            let slot = UUID()
            let first = Task { try await hub.open(Self.request, in: slot) }
            for _ in 0..<Int.random(in: 0...3) { await Task.yield() }
            if round.isMultiple(of: 2) { try await Task.sleep(for: .milliseconds(Int.random(in: 5...40))) }
            let second = Task { try await hub.open(Self.request, in: slot) }
            _ = try await (first.value, second.value)
            try await Task.sleep(for: .milliseconds(60))
            XCTAssertEqual(opens, 1, "round \(round)")
            XCTAssertEqual(deleted, [], "round \(round): the pane in the slot was closed")
            XCTAssertNotNil(hub.session(slot), "round \(round)")
            sockets.forEach { $0.close() }
            sockets = []
        }
    }

    /// A view that goes while core is still answering its open: the pane is closed on core when the
    /// answer comes, not left there with nobody knowing of it.
    func testAnOpenAnsweredAfterItsViewWentIsClosed() async throws {
        let hub = hub(slow: .milliseconds(150))
        let slot = UUID()
        let asking = Task { try await hub.open(Self.request, in: slot) }
        try await Task.sleep(for: .milliseconds(40))
        asking.cancel()                                                  // the view's task, cancelled as it goes
        hub.close(slot)
        _ = try? await asking.value
        try await Task.sleep(for: .milliseconds(250))
        XCTAssertEqual(opens, 1)
        XCTAssertNil(hub.session(slot))
        XCTAssertEqual(deleted, ["pane_1"], "closed on core when its answer came")
    }

    /// A pane replaced by its own reopening (its node back) isn't closed twice, and an away one isn't
    /// closed on core at all: core closed it when its node went.
    func testAReopenedPaneLeavesNothingOpen() async throws {
        let hub = hub()
        let slot = try await hub.open(Self.request)
        sockets[0].push(["t": "pane_ctl", "id": "pane_1", "op": "opened", "format": "blocks"])
        sockets[0].push(["t": "pane", "id": "pane_1", "seq": 0, "op": "set", "blocks": [["type": "text", "id": "t", "text": "hi"]]])
        sockets[0].push(["t": "pane_ctl", "id": "pane_1", "op": "closed", "reason": "node_gone"])
        try await Task.sleep(for: .milliseconds(50))
        if case .away = hub.session(slot)?.phase {} else { XCTFail("away while its node is gone") }
        await hub.reopenAll()
        XCTAssertEqual(hub.session(slot)?.id, "pane_2")
        try await Task.sleep(for: .milliseconds(20))
        XCTAssertEqual(deleted, [], "core closed the away one itself")
    }

    /// Once per stream, when no open is under way, core hears which panes this app holds, so it can
    /// close what a crashed run left (shipwright, 5179 [6169]).
    func testCoreHearsWhichPanesAreHeld() async throws {
        let hub = hub()
        let a = try await hub.open(Self.request)
        _ = try await hub.open(Self.other)
        let held = sockets[0].sent.filter { $0["t"] as? String == "panes_held" }
        XCTAssertEqual(held.count, 1, "once per stream")
        XCTAssertEqual(held.first?["ids"] as? [String], ["pane_1"], "told after the first open answered, not before")
        hub.close(a)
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
