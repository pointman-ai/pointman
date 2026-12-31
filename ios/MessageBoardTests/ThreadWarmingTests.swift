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

    /// A new post's tile and picture, and its document only where whole files may come; nothing of an old post's, and
    /// only the picture of a video (MB-1245).
    func testANewPostsFilesAreFetchedAheadAndAnOldOnesArent() {
        func file(_ role: String, _ sha: String, size: Int = 1000) -> FileRef {
            FileRef(role: role, name: "a", path: nil, mime: nil, size: size, width: nil, height: nil, duration: nil, sha256: sha, url: "/media/\(sha)")
        }
        func post(_ id: Int, at: Double, _ files: [FileRef]) -> Message {
            let v = Version(id: id, assetId: id, number: 1, createdAt: at, caption: nil, publishedBy: nil, source: nil, meta: [:],
                            timeline: nil, noteCount: 0, files: files, pageUrl: nil)
            let a = Asset(id: id, path: "a", title: "a", kind: "other", project: ProjectRef(slug: "", name: ""), createdAt: at,
                          updatedAt: at, versionCount: 1, openNotes: 0, latest: v)
            return Message(id: id, channelId: 3, author: nil, body: "", kind: "message", meta: [:], createdAt: at, editedAt: nil,
                           deleted: false, attachments: [Attachment(asset: a, version: v)], attachmentCount: 1, reactions: [], mentions: [])
        }
        let now = 1_000_000.0
        let posts = [post(1, at: now - 90_000, [file("image", "old")]),
                     post(2, at: now - 60, [file("thumb", "t2"), file("image", "i2")]),
                     post(3, at: now - 50, [file("preview", "p3"), file("document", "d3")]),
                     post(4, at: now - 40, [file("document", "big", size: 20_000_000)]),
                     post(5, at: now - 30, [file("poster", "p5"), file("video", "v5")])]
        func shas(whole: Bool) -> [String] { AppModel.newFiles(posts, whole: whole, now: now).map(\.0.sha256) }
        XCTAssertEqual(shas(whole: true), ["p5", "p3", "d3", "t2", "i2"], "the newest first")
        XCTAssertEqual(shas(whole: false), ["p5", "p3", "t2", "i2"], "on cellular, pictures only")
    }

    /// A call that starts, or Low Power Mode, stops what's already in line: the next file waits until the gate opens. A
    /// document still in line when the phone leaves Wi-Fi isn't fetched.
    func testFilesInLineWaitWhileTheGateIsShut() async throws {
        let cache = MediaCache()
        let nowhere = URL(string: "https://nowhere.invalid/a")!
        let files = (0..<2).map { _ in
            FileRef(role: "document", name: "a.txt", path: nil, mime: "text/plain", size: 5, width: nil, height: nil,
                    duration: nil, sha256: "line-\(UUID().uuidString)", url: "/media/a")
        }
        let kept = files.map { cache.imageDir.appendingPathComponent($0.sha256) }
        for k in kept { try Data("hello".utf8).write(to: k) }       // so taking one from the line needs no network
        defer { for k in kept { try? FileManager.default.removeItem(at: k) } }

        let asked = Locked(0), open = Locked(false)
        await cache.ahead(files.map { ($0, nowhere, nil) }) {       // open for the first file, then a call starts
            let first = asked.withLock { $0 += 1; return $0 == 1 }
            return (first || open.withLock { $0 }, true)
        }
        try await Task.sleep(for: .milliseconds(500))
        var left = await cache.aheadLine.map(\.0.sha256)
        XCTAssertEqual(left, [files[1].sha256], "the second waits")
        open.withLock { $0 = true }
        for _ in 0..<250 where !left.isEmpty {
            try await Task.sleep(for: .milliseconds(20))
            left = await cache.aheadLine.map(\.0.sha256)
        }
        XCTAssertEqual(left, [], "and goes once it's open")
    }

    /// A file fetched ahead opens from this device: no download (its address answers nothing).
    func testAFileFetchedAheadOpensWithoutTheNetwork() async throws {
        let sha = "ahead-\(UUID().uuidString)"
        let file = FileRef(role: "document", name: "a.txt", path: nil, mime: "text/plain", size: 5, width: nil, height: nil,
                           duration: nil, sha256: sha, url: "/media/\(sha)")
        let kept = MediaCache.shared.imageDir.appendingPathComponent(sha)
        try Data("hello".utf8).write(to: kept)
        defer { try? FileManager.default.removeItem(at: kept) }
        let opened = try await MediaCache.shared.download(file, from: URL(string: "https://nowhere.invalid/a.txt")!)
        XCTAssertEqual(try String(contentsOf: opened, encoding: .utf8), "hello")
        await MediaCache.shared.removeOffline(file)
    }

    private func until(_ done: () -> Bool) async throws {
        for _ in 0..<150 where !done() { try await Task.sleep(for: .milliseconds(20)) }
        XCTAssertTrue(done(), "waited 3 s")
    }
}
