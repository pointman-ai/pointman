import HTTPTypes
import OpenAPIRuntime
import XCTest
@testable import MessageBoard

/// A channel row's menu (MB-623; James, channel 649 [19295]: right-clicking "Bug reports" with its @2 gave only Copy Link):
/// which items show when, Mark as Read clearing the row and its channel's badge at once with Undo, then its call, and
/// Mark Complete and Dismiss on all of a thread's Needs-you posts with one Undo. Mark Channel Read, and the Mac's keys.
@MainActor
final class ChannelMenuTests: XCTestCase {
    private func decode<T: Decodable>(_ type: T.Type, _ json: [String: Any]) throws -> T {
        try API.decoder.decode(T.self, from: JSONSerialization.data(withJSONObject: json))
    }

    private func oldChannel(_ id: Int, unread: Int, mentions: Int) throws -> oldChannel {
        try decode(oldChannel.self, ["id": id, "name": "c\(id)", "kind": "channel", "created_at": 1, "unread": unread,
                                  "last_read": 0, "mentions": mentions, "title": "c\(id)"])
    }

    private func channel(_ id: Int, in ch: Int = 3, unread: Int, mentions: Int, at: Double = 100) throws -> Channel {
        try decode(Channel.self, ["id": id, "channel_id": ch, "title": "Bug reports", "created_at": 1, "kind": "message",
                                      "last_post_at": at, "reply_count": 9, "unread": unread, "mentions": mentions,
                                      "preview": "", "attachments": [], "attachment_count": 0])
    }

    private func message(_ id: Int, channel: Int, thread: Int? = nil, at: Double = 100) -> [String: Any] {
        var m: [String: Any] = ["id": id, "channel_id": 3, "thread_id": channel, "body": "@james which one?",
                                "author": ["id": 4, "handle": "boardsmith", "name": "Boardsmith", "kind": "agent"],
                                "kind": "message", "meta": [:], "created_at": at, "deleted": false, "reply_count": 0,
                                "attachments": [], "attachment_count": 0, "reactions": [], "mentions": ["james"]]
        if let thread { m["side_of"] = thread }
        return m
    }

    private func needs(_ id: Int, channel: Int, thread: Int? = nil) throws -> NeedsYouItem {
        try decode(NeedsYouItem.self, ["kind": "question", "message": message(id, channel: channel, thread: thread),
                                       "thread": ["id": channel, "title": "Bug reports"],
                                       "channel": ["id": 3, "name": "board-eng", "kind": "channel"]])
    }

    /// A model on a stand-in core: #3 with two channels unread (1018 with @2, 7945 with @1), and three Needs-you posts
    /// of yours, two in 1018 (one in a thread off post 20) and one in 7945.
    private func makeModel(_ core: ReadCore, wait: Duration = .milliseconds(150)) async throws -> AppModel {
        let api = API(baseURL: URL(string: "https://menu-\(UUID().uuidString).example")!, token: "mb_\(UUID().uuidString)")
        BoardV1.answer(api, with: core)
        let model = AppModel(api: api)
        model.needsUndoFor = wait
        model.oldChannels = [try oldChannel(3, unread: 2, mentions: 3), try oldChannel(4, unread: 1, mentions: 0)]
        model.oldChannelCache[3] = [try channel(1018, unread: 4, mentions: 2), try channel(7945, unread: 1, mentions: 1)]
        model.keepNeedsYou([try needs(31, channel: 1018), try needs(32, channel: 1018, thread: 20), try needs(33, channel: 7945)])
        XCTAssertEqual(model.needsYou, 3)
        return model
    }

    private func until(_ what: String, _ done: () -> Bool) async throws {
        for _ in 0..<60 where !done() { try await Task.sleep(for: .milliseconds(50)) }
        XCTAssertTrue(done(), "waited for \(what)")
    }

    private func badge(_ model: AppModel, _ id: Int) -> [Int] {
        model.oldChannels.first { $0.id == id }.map { [$0.unread, $0.mentions] } ?? []
    }

    // MARK: which items show

    /// Mark as Read only while the row shows something unread; Mark Complete and Dismiss only while the channel holds
    /// Needs-you posts of yours: a channel's are all of them in it, a thread's its own, an inbox row's its post.
    func testWhichItemsShowWhen() async throws {
        let model = try await makeModel(ReadCore())
        let bug = try channel(1018, unread: 4, mentions: 2)
        XCTAssertTrue(ChannelMenuRow(bug).unread)
        XCTAssertTrue(ChannelMenuRow(try channel(5, unread: 0, mentions: 1)).unread, "an @N alone is unread")
        XCTAssertFalse(ChannelMenuRow(try channel(6, unread: 0, mentions: 0)).unread, "nothing to mark read")
        XCTAssertEqual(model.needsItems(ChannelMenuRow(bug)), [.post(31), .post(32)], "every one in the thread")
        XCTAssertEqual(model.needsItems(ChannelMenuRow(try channel(6, unread: 0, mentions: 0))), [], "none of yours: no acts")

        let item = try decode(InboxItem.self, ["why": "needs", "message": message(32, channel: 1018, thread: 20), "unread": true,
                                               "thread_id": 1018])
        XCTAssertEqual(model.needsItems(ChannelMenuRow(item)), [.post(32)], "an inbox row's own post, as MB-616 had it")
        XCTAssertEqual(ChannelMenuRow(item).read, .channel(1018, oldChannel: 3), "its thread is what's read")

        let hit = SearchHit(channel: 1018, title: "Bug reports", oldChannelId: 3, post: nil, matches: 1)
        XCTAssertTrue(ChannelMenuRow(hit, known: model.known(hit)).unread, "a search result: as its channel's list had it")
        XCTAssertFalse(ChannelMenuRow(SearchHit(channel: 9, title: "x", oldChannelId: 3, post: nil, matches: 1), known: nil).unread)

        model.needs(.dismissed, .post(31))
        XCTAssertEqual(model.needsItems(ChannelMenuRow(bug)), [.post(32)], "less one dismissed here")
    }

    // MARK: Mark as Read

    /// The row's unread and @N and its channel's badge go at once; nothing's sent while Undo is offered; then the
    /// channel's read, whole. It stays read after, until a post newer than the act.
    func testMarkAsReadClearsAtOnceThenCalls() async throws {
        let core = ReadCore()
        let model = try await makeModel(core)
        model.markRead(.channel(1018, oldChannel: 3))
        let shown = model.shown(try channel(1018, unread: 4, mentions: 2))
        XCTAssertEqual([shown.unread, shown.mentions], [0, 0], "the row at once")
        XCTAssertEqual(badge(model, 3), [1, 1], "a thread and its @2 off the channel's badge")
        XCTAssertFalse(ChannelMenuRow(shown).unread, "no Mark as Read now")
        XCTAssertEqual(model.shown(try channel(7945, unread: 1, mentions: 1)).unread, 1, "the other thread's still unread")
        XCTAssertTrue(core.reads.isEmpty, "nothing yet: Undo is offered")

        try await until("the read") { !core.reads.isEmpty && model.readPending.isEmpty }
        XCTAssertEqual(core.reads.map(\.path), [Typed.path("/threads/thr_1018/readState")])
        XCTAssertEqual(try json(core.reads.first), ["thread": ["id": "thr_1018"]], "all of it: no post it's read up to")
        XCTAssertEqual(model.shown(try channel(1018, unread: 4, mentions: 2)).unread, 0, "a list core sent before it took it")
        let newer = model.shown(try channel(1018, unread: 1, mentions: 0, at: Date().timeIntervalSince1970 + 60))
        XCTAssertEqual(newer.unread, 1, "a post since: unread again")
        XCTAssertNil(model.notice)
    }

    /// Undo in the window: unread again, the badge back, and nothing goes.
    func testUndoPutsItBack() async throws {
        let core = ReadCore()
        let model = try await makeModel(core, wait: .milliseconds(300))
        model.markRead(.channel(1018, oldChannel: 3))
        let pending = try XCTUnwrap(model.readPending.first)
        XCTAssertEqual(pending.said, "Marked read")
        model.undoRead(pending)
        XCTAssertEqual(model.shown(try channel(1018, unread: 4, mentions: 2)).mentions, 2)
        XCTAssertEqual(badge(model, 3), [2, 3])
        try await Task.sleep(for: .milliseconds(500))
        XCTAssertTrue(core.reads.isEmpty, "nothing sent")
    }

    /// Core's counts that come while it waits (an event's, the channel list's) stay less it.
    func testCoresCountsMeanwhileStayLessIt() async throws {
        let model = try await makeModel(ReadCore(), wait: .seconds(5))
        model.markRead(.channel(1018, oldChannel: 3))
        let fromCore = try oldChannel(3, unread: 2, mentions: 4)          // one more @ since, elsewhere
        XCTAssertEqual([model.lessReading(fromCore).unread, model.lessReading(fromCore).mentions], [1, 2])
        XCTAssertEqual(model.lessReading([try oldChannel(4, unread: 1, mentions: 0)]).map(\.unread), [1], "another channel's as they are")
    }

    /// Core doesn't take it: unread again, the badge back, saying why.
    func testAFailurePutsItBack() async throws {
        let model = try await makeModel(ReadCore(status: 500))
        model.markRead(.channel(1018, oldChannel: 3))
        XCTAssertEqual(badge(model, 3), [1, 1])
        try await until("the answer") { model.readPending.isEmpty }
        XCTAssertEqual(badge(model, 3), [2, 3])
        XCTAssertEqual(model.shown(try channel(1018, unread: 4, mentions: 2)).mentions, 2)
        XCTAssertTrue(model.notice?.hasPrefix("Couldn't mark it read") == true, model.notice ?? "no notice")
    }

    /// An inbox row's dot and a followed thread's count go with it; a thread is read up to its newest post.
    func testInboxAndSideChannels() async throws {
        let core = ReadCore()
        let model = try await makeModel(core)
        let item = try decode(InboxItem.self, ["why": "mention", "message": message(40, channel: 1018), "unread": true,
                                               "thread_id": 1018])
        model.markRead(ChannelMenuRow(model.shown(item)).read!)
        XCTAssertFalse(model.shown(item).unread, "its dot at once")
        XCTAssertEqual(badge(model, 3), [1, 1])

        model.markRead(.thread(root: 20, channel: 7945, through: 44))
        try await until("both reads") { core.reads.count == 2 && model.readPending.isEmpty }
        let thread = try XCTUnwrap(core.reads.first { $0.path.contains("thr_7945") })
        XCTAssertEqual(try json(thread), ["thread": ["id": "thr_7945"], "through": ["id": "post_44"]])
        XCTAssertEqual(badge(model, 3), [1, 1], "a side thread's replies aren't in the channel's badge")
    }

    /// Mark Channel Read: every row in it and its badge at once, then the channel's read.
    func oldTestMarkChannelRead() async throws {
        let core = ReadCore()
        let model = try await makeModel(core)
        model.markRead(.oldChannel(3))
        XCTAssertEqual(badge(model, 3), [0, 0])
        XCTAssertEqual(badge(model, 4), [1, 0], "only that channel")
        XCTAssertEqual(model.shown(try channel(7945, unread: 1, mentions: 1)).unread, 0)
        XCTAssertEqual(model.readPending.first?.said, "Marked channel read")
        try await until("the read") { !core.reads.isEmpty && model.readPending.isEmpty }
        XCTAssertEqual(core.reads.map(\.path), [Typed.path("/channels/ch_3/readState")])
        XCTAssertEqual(model.shown(try channel(1018, unread: 4, mentions: 2)).unread, 0, "still read after")
    }

    // MARK: Mark Complete and Dismiss on a channel

    /// All of a channel's Needs-you posts at once: off the badge together, one Undo takes them all back, and once the
    /// window's over each post's done goes.
    func testActingOnAllOfAChannelsNeedsItemsWithOneUndo() async throws {
        let core = ReadCore()
        let model = try await makeModel(core, wait: .milliseconds(300))
        let row = ChannelMenuRow(try channel(1018, unread: 4, mentions: 2))
        model.needs(.complete, model.needsItems(row))
        XCTAssertEqual(model.needsYou, 1, "both off at once")
        XCTAssertEqual(Set(model.needsPending.map(\.batch)).count, 1, "done together")
        XCTAssertEqual(NeedsAct.complete.said(2), "Marked 2 complete")
        XCTAssertEqual(NeedsAct.dismissed.said(2), "Dismissed 2")
        XCTAssertEqual(NeedsAct.dismissed.said(1), "Dismissed")

        model.undoNeeds(try XCTUnwrap(model.needsPending.last))
        XCTAssertEqual(model.needsYou, 3, "one Undo: both back")
        XCTAssertEqual(model.needsItems(row), [.post(31), .post(32)])

        model.needs(.dismissed, model.needsItems(row))
        try await until("two dones") { core.dones.count == 2 && model.needsPending.isEmpty }
        XCTAssertEqual(Set(core.dones.map(\.path)), [Typed.path("/needsYou:clear")])
        XCTAssertEqual(Set(try core.dones.map { try json($0) }), [["post": ["id": "post_31"], "reason": "REASON_DISMISSED"],
                                                                 ["post": ["id": "post_32"], "reason": "REASON_DISMISSED"]])
        XCTAssertEqual(model.needsYou, 1)
        XCTAssertEqual(model.needsItems(row), [])
    }

    /// A record whose button opens the channel (a blocked run in it, core's `channel`) is the channel's too: its act goes
    /// with the posts', a blocked one's as a dismiss and a done one's as a seen, each at its version. A thread's and
    /// an inbox row's acts leave records out; a record elsewhere isn't the channel's.
    func testRecordsInTheChannelAreItsToo() async throws {
        let core = ReadCore()
        let model = try await makeModel(core)
        let blocked = NeedRecord(id: "mac-m4/sessions/scene/permission", state: "blocked", kind: "permission", app: "claude-code",
                                 title: "Bash", msg: "rm -rf build?", version: 6, updatedAt: 90, channel: 1018)
        let built = NeedRecord(id: "agents/shipwright/deploy", state: "done", title: "Deploy", version: 4, updatedAt: 80, channel: 1018)
        let elsewhere = NeedRecord(id: "mac-m4/health/build", state: "error", title: "cargo build", version: 2, updatedAt: 70, channel: 7945)
        model.keepNeedsRecords([blocked, built, elsewhere])
        XCTAssertEqual(model.needsYou, 6)
        let row = ChannelMenuRow(try channel(1018, unread: 4, mentions: 2))
        XCTAssertEqual(model.needsItems(row), [.post(31), .post(32), .record(blocked), .record(built)])
        XCTAssertEqual(model.needsItems(ChannelMenuRow(try channel(7945, unread: 1, mentions: 1))), [.post(33), .record(elsewhere)])

        model.needs(.dismissed, model.needsItems(row))
        XCTAssertEqual(model.needsYou, 2, "all four off at once")
        try await until("four calls") { core.dones.count == 4 && model.needsPending.isEmpty }
        let sent = Set(try core.dones.map { done -> [String: AnyHashable] in
            var said = try json(done)
            said["path"] = done.path
            said["reason"] = nil
            said["version"] = nil
            return said
        })
        XCTAssertEqual(sent, [["path": Typed.path("/needsYou:clear"), "post": ["id": "post_31"]],
                              ["path": Typed.path("/needsYou:clear"), "post": ["id": "post_32"]],
                              ["path": Typed.path("/needRecords:dismiss"), "record": ["id": "mac-m4/sessions/scene/permission"]],
                              ["path": Typed.path("/needRecords:acknowledge"), "record": ["id": "agents/shipwright/deploy"]]])
        XCTAssertEqual(try json(core.dones.first { $0.path.hasSuffix(":dismiss") }),
                       ["record": ["id": "mac-m4/sessions/scene/permission"], "version": "6"])
        XCTAssertEqual(model.needsItems(row), [])
        XCTAssertEqual(model.shownNeeds(model.needsRecords).map(\.id), [elsewhere.id])
    }

    /// Core's `channel` on a record (`{"id": "thr_1018"}`) is the app's channel number.
    func testARecordsChannelFromCore() throws {
        let r = try BoardV1.decode(Components.Schemas.NeedRecord.self, from: Typed.json([
            "id": "agents/loupe/ship", "state": "STATE_BLOCKED", "version": "3", "updatedAt": "2026-10-24T04:50:00Z",
            "thread": Typed.id("thr", 1018)]))
        XCTAssertEqual(V1Models.needRecord(r, linked: .none)?.channel, 1018)
        XCTAssertEqual(V1Models.needRecord(r, linked: .none)?.version, 3)
    }

    /// An act on one alone (MB-616's) is a batch of its own: undoing it leaves another waiting.
    func testOneUndoLeavesAnothersAct() async throws {
        let model = try await makeModel(ReadCore(), wait: .seconds(5))
        model.needs(.complete, .post(33))
        model.needs(.dismissed, [.post(31), .post(32)])
        model.undoNeeds(try XCTUnwrap(model.needsPending.first { $0.target == .post(33) }))
        XCTAssertEqual(model.needsPending.map(\.target), [.post(31), .post(32)])
    }

    // MARK: the Mac's keys

    /// ⇧⌘U on the channel list's selected row, as Mail's Mark as Read; ⌘↩ and ⌘⌫ are needs.*, which the lists take too.
    func testTheKeys() {
        let read = Keys.shared.action("list.mark_read")
        XCTAssertEqual(read?.place, "list")
        XCTAssertEqual(read?.name, "Mark as Read")
        XCTAssertEqual(Keys.shared.keys("list.mark_read").map(\.description), ["shift+cmd+u"])
        XCTAssertEqual(Keys.shared.keys("needs.complete").map(\.description), ["cmd+enter"])
        XCTAssertEqual(Keys.shared.keys("needs.dismiss").map(\.description), ["cmd+delete"])
        let others = Keys.shared.actions.filter { $0.id != "list.mark_read" }.flatMap { a in a.defaults.map(\.description) }
        XCTAssertFalse(others.contains("shift+cmd+u"), "no other action has ⇧⌘U")
    }

    private func json(_ sent: ReadCore.Sent?) throws -> [String: AnyHashable] {
        guard let data = sent?.body, !data.isEmpty else { return [:] }
        return try XCTUnwrap(JSONSerialization.jsonObject(with: data) as? [String: AnyHashable])
    }
}

/// A core that answers who you are, takes reads (200, or `status`) and Needs-you acts as the typed calls send them, and
/// keeps what was sent.
final class ReadCore: ClientTransport, @unchecked Sendable {
    struct Sent { let method: String; let path: String; let body: Data }
    private let lock = NSLock()
    private var log: [Sent] = []
    private let status: Int

    init(status: Int = 204) { self.status = status }

    var reads: [Sent] { lock.withLock { log.filter { $0.path.hasSuffix("/readState") } } }
    /// the Needs-you acts: a post's clear, a record's dismiss or acknowledge (seen)
    var dones: [Sent] { lock.withLock { log.filter { sent in Self.acts.contains { sent.path.hasSuffix($0) } } } }
    private static let acts = ["/needsYou:clear", "/needRecords:dismiss", "/needRecords:acknowledge"]

    func send(_ request: HTTPRequest, body: HTTPBody?, baseURL: URL, operationID: String) async throws -> (HTTPResponse, HTTPBody?) {
        let data = body == nil ? Data() : try await Data(collecting: body!, upTo: 1 << 20)
        let path = baseURL.path + (request.path ?? "")
        lock.withLock { log.append(Sent(method: request.method.rawValue, path: path, body: data)) }
        let (code, answer): (Int, String) = switch path {
        case Typed.mePath: (200, #"{"me": {"id": "mem_9", "handle": "james", "name": "James", "kind": "KIND_PERSON", "workspaces": [{"id": "ws_1", "slug": "aurelio", "name": "Aurelio", "role": "ROLE_OWNER"}]}}"#)
        case let p where p.hasSuffix("/readState") && status == 204: (200, "{}")
        case let p where p.hasSuffix("/readState"): (status, #"{"error": {"code": "internal", "message": "the database is busy"}}"#)
        case let p where Self.acts.contains(where: { p.hasSuffix($0) }): (200, "{}")
        default: (404, #"{"error": {"code": "not_found", "message": "no such route"}}"#)
        }
        return (HTTPResponse(status: .init(code: code), headerFields: [.contentType: "application/json"]), HTTPBody(Data(answer.utf8)))
    }
}
