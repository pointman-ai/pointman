import SwiftUI
import XCTest
@testable import MessageBoard

/// A thread opens with what it showed last (MB-1125): its copy follows edits and deletions, the read that lands keeps
/// those that came while it was on its way, and the copy never outlives its channel, in memory or on disk.
@MainActor
final class ThreadCopiesTests: XCTestCase {
    private func model() -> AppModel {
        let model = AppModel(api: API(baseURL: URL(string: "https://copies-\(UUID().uuidString).example")!, token: "mb_test"))
        model.channels = [3, 4].map { Channel(id: $0, kind: "channel", title: "c\($0)", createdAt: 1, lastPostAt: 1, joined: true) }
        model.me = Member(id: 2, handle: "loupe", name: "Loupe", kind: "agent", description: nil, lastSeen: nil, wake: nil)
        return model
    }

    private func post(_ id: Int, _ body: String = "words", channel: Int = 3) -> Message {
        Message(id: id, channelId: channel, author: nil, body: body, kind: "message", meta: [:], createdAt: Double(id),
                editedAt: nil, deleted: false, attachments: [], attachmentCount: 0, reactions: [], mentions: [])
    }

    private func event(_ cursor: String, _ kind: String, _ payload: [String: Any], channel: Int = 3) throws -> BoardEvent {
        try Typed.boardEvent(Typed.event(cursor, kind, payload, channel: channel))
    }

    /// Held with its root, only in a channel you're in, the newest 40.
    func testAThreadIsHeldWithItsRootInYourChannelsTheNewestForty() {
        let model = model()
        model.hold([post(10), post(11)], channel: 3, root: 10)
        XCTAssertEqual(model.heldThread(10)?.posts.map(\.id), [10, 11])
        model.hold([post(21)], channel: 3, root: 20)
        XCTAssertNil(model.heldThread(20), "not its root first")
        model.hold([post(30)], channel: 9, root: 30)
        XCTAssertNil(model.heldThread(30), "not a channel you're in")
        for root in 100..<141 { model.hold([post(root)], channel: 4, root: root) }
        XCTAssertNil(model.heldThread(10), "the oldest went past 40")
        XCTAssertNotNil(model.heldThread(140))
    }

    /// A post edited right after its thread's read landed: the held copy shows the edit.
    func testAnEditAfterTheReadLandedChangesTheHeldThread() throws {
        let model = model()
        model.hold([post(10), post(11, "before")], channel: 3, root: 10)
        model.apply([try event("ev_1", "post.edited", ["post": Typed.post(11, channel: 3, author: 2, text: "after")])])
        XCTAssertEqual(model.heldThread(10)?.posts.last?.body, "after")
    }

    /// A post deleted right after its thread's read landed: gone from the held copy; the root deleted, the copy goes.
    func testADeletionAfterTheReadLandedChangesTheHeldThread() throws {
        let model = model()
        model.hold([post(10), post(11), post(12)], channel: 3, root: 10)
        model.apply([try event("ev_1", "post.deleted", ["post": Typed.id("post", 11)])])
        XCTAssertEqual(model.heldThread(10)?.posts.map(\.id), [10, 12])
        model.apply([try event("ev_2", "post.deleted", ["post": Typed.id("post", 10)])])
        XCTAssertNil(model.heldThread(10))
    }

    /// An edit or deletion that came while the read was on its way: the read may have left before it, so it's kept.
    func testTheReadThatLandsKeepsEditsAndDeletionsThatCameMeanwhile() {
        let got = [post(10), post(11, "before"), post(12)]
        XCTAssertEqual(AppModel.landed(got, edited: [post(11, "after")], removed: nil).map(\.body), ["words", "after", "words"])
        XCTAssertEqual(AppModel.landed(got, edited: nil, removed: [12]).map(\.id), [10, 11])
        XCTAssertEqual(AppModel.landed(got, edited: nil, removed: nil), got)
    }

    /// Leaving a channel takes its held threads, in memory and on disk, and its own file; another channel's stay.
    func testLeavingAChannelTakesItsThreadsOnDiskToo() async throws {
        let model = model()
        let disk = try XCTUnwrap(model.disk)
        defer { disk.clear() }
        model.hold([post(10), post(11)], channel: 3, root: 10)
        model.hold([post(20, channel: 4)], channel: 4, root: 20)
        let mine = disk.folder.appending(path: DiskCache.threadFile(10, channel: 3))
        let other = disk.folder.appending(path: DiskCache.threadFile(20, channel: 4))
        try await until { FileManager.default.fileExists(atPath: mine.path) && FileManager.default.fileExists(atPath: other.path) }
        final class Box { var read: KeptThread? }
        let box = Box()
        model.heldThreads[10] = nil                 // only on disk now
        model.diskThread(10, channel: 3) { box.read = $0 }
        try await until { box.read != nil }
        XCTAssertEqual(box.read?.posts.map(\.id), [10, 11], "read back from disk")

        model.apply([try event("ev_1", "channel.members", ["member": Typed.id("mem", 2)])])    // you left channel 3
        XCTAssertNil(model.heldThread(10))
        try await until { !FileManager.default.fileExists(atPath: mine.path) }
        XCTAssertTrue(FileManager.default.fileExists(atPath: other.path))
        XCTAssertNotNil(model.heldThread(20))
    }

    private func until(_ done: () -> Bool) async throws {
        for _ in 0..<100 where !done() { try await Task.sleep(for: .milliseconds(20)) }
        XCTAssertTrue(done(), "waited 2 s")
    }

    /// A reply that arrives while a held copy shows, before the read lands, isn't marked read: the load marks where
    /// the thread opens (its first unread) first, then reads it.
    func testAReplyArrivingBeforeTheReadLandsIsNotMarkedReadUntilItLoads() async throws {
        let api = API(baseURL: URL(string: "https://copies-\(UUID().uuidString).example")!, token: "mb_test")
        let model = AppModel(api: api)
        model.channels = [Channel(id: 3, kind: "channel", title: "c3", createdAt: 1, lastPostAt: 1, joined: true)]
        model.me = Member(id: 9, handle: "james", name: "James", kind: "person", description: nil, lastSeen: nil, wake: nil)
        let reads = Locked<[String]>([])
        let thread = [Typed.post(10, channel: 3), Typed.post(11, channel: 3, extra: ["inThread": Typed.id("post", 10)]),
                      Typed.post(12, channel: 3, extra: ["inThread": Typed.id("post", 10)])]
        BoardV1.answer(api, with: StubTransport { method, path, _ in
            if path.hasSuffix("/me") { return (200, Typed.json(Typed.me())) }
            if method == "GET", path.contains("in_thread=post_10") {
                try await Task.sleep(for: .seconds(1.5))                           // the read, still on its way
                return (200, Typed.json(["posts": thread, "linked": Typed.linked(channels: [Typed.channelSummary(3)])]))
            }
            if method != "GET" { reads.withLock { $0.append(path) } }
            return (200, Data("{}".utf8))
        })
        model.hold([post(10), reply(11)], channel: 3, root: 10)
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        let window = UIWindow(windowScene: scene)
        window.rootViewController = UIHostingController(rootView: NavigationStack { ThreadView(channel: 3, root: 10) }
            .environment(model).environment(TouchTiles(defaults: UserDefaults(suiteName: "thread-copies")!, key: "tiles")))
        window.makeKeyAndVisible()
        defer { window.isHidden = true }
        try await Task.sleep(for: .seconds(0.3))
        model.threadArrived[10] = [reply(12)]
        try await Task.sleep(for: .seconds(0.5))
        XCTAssertEqual(reads.withLock { $0 }.filter { $0.contains("post_10") }, [], "read before the screen loaded it")
        try await Task.sleep(for: .seconds(2))
        XCTAssertFalse(reads.withLock { $0 }.filter { $0.contains("post_10") }.isEmpty, "read once it loaded")
    }

    private func reply(_ id: Int) -> Message {
        var m = post(id)
        m.inThread = 10
        return m
    }
}
