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
    final class FakeSocket: CoreSocket {
        var sent: [Frame] = []
        var closed = false
        private var waiting: CheckedContinuation<Frame, Error>?
        private var queued: [Frame] = []

        func send(_ frame: Frame) { sent.append(frame) }
        func close() { closed = true; waiting?.resume(throwing: CancellationError()); waiting = nil }
        func push(_ frame: Frame) {
            if let w = waiting { waiting = nil; w.resume(returning: frame) } else { queued.append(frame) }
        }
        func receive() async throws -> Frame {
            if !queued.isEmpty { return queued.removeFirst() }
            return try await withCheckedThrowingContinuation { waiting = $0 }
        }
    }

    var sockets: [FakeSocket] = []
    var opens = 0
    /// panes closed on core over HTTP (`DELETE …/panes/{id}`)
    var deleted: [String] = []
    /// core turns the stream down at hello with these words (StreamRefused)
    var refusing: String?
    var connects = 0

    override func setUp() { PaneHub.parkFor = .milliseconds(30) }
    override func tearDown() {
        PaneHub.parkFor = .seconds(2)
        // a hub's reader keeps it alive while its socket is open, and its retry kept opening rota every 15 s
        // after the test (configurate, channel 5827 [6974])
        sockets.forEach { $0.close() }
        sockets = []
    }

    func hub(early: Frame? = nil, slow: Duration = .milliseconds(20)) -> PaneHub {
        PaneHub(connect: { [unowned self] in
            connects += 1
            if let refusing { throw StreamRefused(message: refusing) }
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
        sockets[0].push(PaneFrames.opened("pane_2", "blocks", ["title": "Two"]))
        try await Task.sleep(for: .milliseconds(50))
        XCTAssertEqual(hub.session(b)?.title, "Two")
        XCTAssertNil(hub.session(a)?.title)
        hub.close(a)
        try await Task.sleep(for: .milliseconds(80))
        XCTAssertEqual(sockets[0].sent.last?.paneCtl?.close?.reason, "closed")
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
        sockets[0].push(PaneFrames.opened("pane_1", "blocks"))
        sockets[0].push(PaneFrames.ctl("pane_1", "closed", ["reason": "gone"]))
        try await Task.sleep(for: .milliseconds(600))
        XCTAssertEqual(opens, 2)
        XCTAssertEqual(hub.session(slot)?.id, "pane_2", "the same slot, opened again")

        sockets[0].push(PaneFrames.ctl("pane_2", "closed", ["reason": "stopped"]))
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
        hub.context(PaneContext(channel: "thr_4159"))
        _ = try await hub.open(Self.request)
        XCTAssertEqual(asked.first?.context.channel, "thr_4159")
        sockets[0].push(PaneFrames.opened("pane_1", "blocks"))
        try await Task.sleep(for: .milliseconds(50))
        hub.context(PaneContext(channel: "thr_5179"))
        let sent = sockets[0].sent.last { $0.paneCtl?.context != nil }
        XCTAssertEqual(sent?.paneCtl?.context?.context?.channel?.id, "thr_5179")
    }

    func testAFrameBeforeTheOpensAnswerWaitsForIt() async throws {
        let hub = hub(early: PaneFrames.opened("pane_1", "blocks", ["title": "Early"]))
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
        XCTAssertFalse(sockets[0].sent.contains { $0.paneCtl?.close != nil })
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
    /// pane on core, which the newer then put in the slot, closed (flaky under load; iobugs, channel 7376).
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
        sockets[0].push(PaneFrames.opened("pane_1", "blocks"))
        sockets[0].push(PaneFrames.set("pane_1", seq: 0, blocks: [PaneFrames.text("t", "hi")]))
        sockets[0].push(PaneFrames.ctl("pane_1", "closed", ["reason": "node_gone"]))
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
        let held = sockets[0].sent.compactMap(\.panesHeld)
        XCTAssertEqual(held.count, 1, "once per stream")
        XCTAssertEqual(held.first?.ids?.map(\.id), ["pane_1"], "told after the first open answered, not before")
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

    /// What the person is looking at, as CreatePane and the stream's `context` carry it: ids as messages, the agent
    /// and the item by name, nothing for what isn't in front.
    func testTheContextAsCoreTakesIt() throws {
        let c = PaneContext(channel: "thr_4159", item: "MB-321", agent: "scene", post: "post_7", file: "file_3")
        let json = try JSONSerialization.jsonObject(with: BoardV1.protoEncoder.encode(c.typed)) as? NSDictionary
        XCTAssertEqual(json, ["thread": ["id": "thr_4159"], "item": ["name": "MB-321"], "agent": ["name": "scene"], "post": ["id": "post_7"],
                              "file": ["id": "file_3"]] as NSDictionary)
        XCTAssertEqual(try BoardV1.protoEncoder.encode(PaneContext(item: "MB-321").typed), Data(#"{"item":{"name":"MB-321"}}"#.utf8))
    }

    // MARK: a refused stream (TYPES-12): core can't talk to this app, which needs an update

    /// Turned down at the first open: the pane opened on core is closed again, the open fails with core's words, and
    /// nothing asks again: no stream, no open.
    func testARefusedStreamStopsTrying() async throws {
        refusing = "Pointman needs an update to talk to this server."
        let hub = hub()
        do {
            try await hub.open(Self.request)
            XCTFail("opened on a stream core turned down")
        } catch let no as StreamRefused {
            XCTAssertEqual(no.message, "Pointman needs an update to talk to this server.")
        }
        XCTAssertEqual(hub.refused, "Pointman needs an update to talk to this server.")
        try await Task.sleep(for: .milliseconds(50))
        XCTAssertEqual(deleted, ["pane_1"], "not left open on core")
        let asked = (opens, connects)
        await XCTAssertThrowsErrorAsync(try await hub.open(Self.other))
        await hub.cameBack()
        try await Task.sleep(for: .milliseconds(1200))
        XCTAssertEqual(opens, asked.0, "no open asked of core")
        XCTAssertEqual(connects, asked.1, "no stream tried again (no 15 s loop)")
    }

    /// Turned down on the way back after a drop (core updated meanwhile): every pane closes with the words, and the
    /// reconnects stop.
    func testRefusedOnTheWayBackClosesEveryPane() async throws {
        let hub = hub()
        let a = try await hub.open(Self.request)
        let b = try await hub.open(Self.other)
        sockets[0].push(PaneFrames.opened("pane_1", "blocks"))
        try await Task.sleep(for: .milliseconds(30))
        refusing = "Pointman needs an update to talk to this server."
        sockets[0].close()                                               // the stream drops; the first try is 1 s on
        try await Task.sleep(for: .milliseconds(1300))
        XCTAssertEqual(hub.session(a)?.phase, .closed("Pointman needs an update to talk to this server."))
        XCTAssertEqual(hub.session(b)?.phase, .closed("Pointman needs an update to talk to this server."))
        XCTAssertEqual(hub.session(a)?.reopens, false)
        let tried = connects
        try await Task.sleep(for: .milliseconds(2500))
        XCTAssertEqual(connects, tried, "no more tries")
        XCTAssertEqual(opens, 2)
    }

    /// P5: the first pane's request, and an extension no node runs is left alone for a while.
    func testTheFirstPaneAndAnExtensionNoNodeRuns() {
        XCTAssertEqual(PaneRequest.accounts(source: "rota/accounts@mac-m4").machine, "mac-m4")
        XCTAssertNil(PaneRequest.accounts(source: nil).machine)
        let hub = hub()
        XCTAssertFalse(hub.isUnavailable("github"))
        hub.markUnavailable("github")
        XCTAssertTrue(hub.isUnavailable("github"))
        XCTAssertFalse(hub.isUnavailable("rota"))
    }
}

/// XCTAssertThrowsError for an async expression.
@MainActor func XCTAssertThrowsErrorAsync<T>(_ expression: @autoclosure () async throws -> T, file: StaticString = #filePath, line: UInt = #line) async {
    do { _ = try await expression(); XCTFail("didn't throw", file: file, line: line) } catch {}
}
