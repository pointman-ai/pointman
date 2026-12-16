import XCTest
@testable import MessageBoard

/// Threads read ahead (MB-1125): the inbox's and Needs you's first, then a reply in a channel you had on screen; within
/// their caps, only when the gate allows, and never marking anything read.
@MainActor
final class ThreadWarmingTests: XCTestCase {
    private var gate: (() -> Bool)!

    override func setUp() { gate = WarmGate.allows; WarmGate.allows = { true } }
    override func tearDown() { WarmGate.allows = gate }

    /// A model on a stub core that answers every thread with its root and one reply, recording what's asked.
    private func model(_ asked: Locked<[String]>) -> AppModel {
        let api = API(baseURL: URL(string: "https://warm-\(UUID().uuidString).example")!, token: "mb_test")
        BoardV1.answer(api, with: Recorder { method, path, _ in
            asked.withLock { $0.append("\(method) \(path)") }
            switch (method, path) {
            case ("GET", Typed.mePath): return (200, Typed.string(Typed.me()))
            case ("GET", Typed.path("/posts")):
                return (200, Typed.string(["posts": [Typed.post(10, channel: 3), Typed.post(11, channel: 3)], "linked": Typed.linked()]))
            default: return (404, #"{"error": {"code": "not_found", "message": "Not Found"}}"#)
            }
        })
        let model = AppModel(api: api)
        model.channels = [3].map { Channel(id: $0, kind: "channel", title: "c\($0)", createdAt: 1, lastPostAt: 1, joined: true) }
        return model
    }

    private func post(_ id: Int, inThread: Int? = nil) -> Message {
        var m = Message(id: id, channelId: 3, author: nil, body: "words", kind: "message", meta: [:], createdAt: Double(id),
                        editedAt: nil, deleted: false, attachments: [], attachmentCount: 0, reactions: [], mentions: [])
        m.inThread = inThread
        return m
    }

    /// Your inbox points into thread 10: it's read ahead, held, opens as "warmed", and nothing is marked read.
    func testAnInboxThreadIsReadAheadAndNothingIsMarkedRead() async throws {
        let asked = Locked<[String]>([])
        let model = model(asked)
        model.inboxCache = InboxPage(items: [InboxItem(why: "mention", message: post(11, inThread: 10), unread: true)], cursor: 0, unread: 1)
        model.warmThreads()
        try await until { model.heldThread(10) != nil && !model.warming }
        XCTAssertEqual(model.heldThread(10)?.posts.map(\.id), [10, 11])
        XCTAssertEqual(model.warmedRoots, [10])
        XCTAssertEqual(asked.withLock { $0 }.filter { !$0.hasPrefix("GET ") }, [], "only reads: no read mark")
        defer { model.disk?.clear() }
    }

    /// At most 6 reads a minute: the rest wait in line.
    func testAtMostSixReadsAMinute() async throws {
        let asked = Locked<[String]>([])
        let model = model(asked)
        model.channelShownAt[3] = Date()
        WarmGate.allows = { false }
        for root in 100..<108 { model.warmReply(post(root * 10, inThread: root), root: root, channel: 3) }
        XCTAssertEqual(model.warmLine.count, 8, "the gate shut: nothing read")
        XCTAssertEqual(asked.withLock { $0 }, [])
        WarmGate.allows = { true }
        model.pumpWarm()
        try await until { model.warmReads.count == 6 && !model.warming }
        XCTAssertEqual(model.warmLine.count, 2)
        XCTAssertEqual(asked.withLock { $0 }.filter { $0.hasPrefix("GET /v1/workspaces/ws_1/posts") || $0.contains("/posts") }.count, 6)
        defer { model.disk?.clear() }
    }

    /// The inbox's threads go before replies' (A before B); a reply in a thread already held goes into it, unread.
    func testInboxThreadsGoFirstAndAReplyJoinsItsHeldCopy() {
        let model = model(Locked([]))
        WarmGate.allows = { false }
        model.channelShownAt[3] = Date()
        model.warmReply(post(21, inThread: 20), root: 20, channel: 3)
        model.inboxCache = InboxPage(items: [InboxItem(why: "mention", message: post(31, inThread: 30), unread: true)], cursor: 0, unread: 1)
        model.warmThreads()
        XCTAssertEqual(model.warmLine.map(\.why), ["A", "B"])
        XCTAssertEqual(model.warmLine.map(\.root), [30, 20])

        model.hold([post(40), post(41, inThread: 40)], channel: 3, root: 40)
        model.warmReply(post(42, inThread: 40), root: 40, channel: 3)
        XCTAssertEqual(model.heldThread(40)?.posts.map(\.id), [40, 41, 42])
        XCTAssertFalse(model.warmLine.contains { $0.root == 40 }, "no read for it")
        model.warmReply(post(51, inThread: 50), root: 50, channel: 4)
        XCTAssertFalse(model.warmLine.contains { $0.root == 50 }, "a channel not on screen in the last day")
        model.disk?.clear()
    }

    private func until(_ done: () -> Bool) async throws {
        for _ in 0..<150 where !done() { try await Task.sleep(for: .milliseconds(20)) }
        XCTAssertTrue(done(), "waited 3 s")
    }
}
