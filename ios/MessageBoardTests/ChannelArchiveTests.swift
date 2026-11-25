import HTTPTypes
import OpenAPIRuntime
import SwiftUI
import XCTest
#if os(macOS)
@testable import Message_Board
#else
@testable import MessageBoard
#endif

/// Archived channels (MB-638; James, channel 649 [21265]: "when a channel is archived it cannot be posted in unless
/// unarchived. An archived channel can still be read however"): a typed channel's archived_at and archived_by, the lists'
/// asks (open above the fold, archived in it), Archive and Unarchive at once with core's answer after (and back if core
/// says no), channel.archived and channel.restored, and a post core refused for it.
@MainActor
final class ChannelArchiveTests: XCTestCase {
    private func decode<T: Decodable>(_ type: T.Type, _ json: [String: Any]) throws -> T {
        try API.decoder.decode(T.self, from: JSONSerialization.data(withJSONObject: json))
    }

    private func channel(_ id: Int, in ch: Int = 3, at: Double = 100) throws -> Channel {
        try decode(Channel.self, ["id": id, "channel_id": ch, "title": "Bug reports \(id)", "created_at": 1, "kind": "message",
                                      "last_post_at": at, "reply_count": 9, "unread": 0, "mentions": 0,
                                      "preview": "", "attachments": [], "attachment_count": 0])
    }

    private func archived(_ id: Int, in ch: Int = 3, at: Double = 100) throws -> Channel {
        var t = try channel(id, in: ch, at: at)
        t.archived = ChannelArchive(at: 50, by: nil)
        return t
    }

    private func makeModel(_ core: ChannelArchiveCore) -> AppModel {
        let api = API(baseURL: URL(string: "https://archive-\(UUID().uuidString).example")!, token: "mb_\(UUID().uuidString)")
        BoardV1.answer(api, with: core)
        let model = AppModel(api: api)
        model.me = Member(id: 9, handle: "james", name: "James", kind: "person", description: nil, lastSeen: nil, wake: nil)
        return model
    }

    private func until(_ what: String, _ done: () -> Bool) async throws {
        for _ in 0..<60 where !done() { try await Task.sleep(for: .milliseconds(50)) }
        XCTAssertTrue(done(), "waited for \(what)")
    }

    // MARK: the typed channel

    /// archived_at and archived_by as the apps keep them: when, and who (from Linked); open channels have none.
    func testATypedChannelSaysWhenAndWhoArchivedIt() throws {
        let typed = try BoardV1.decode(Components.Schemas.Thread.self, from: Typed.json(
            Typed.channel(1018, extra: ["archivedAt": "2026-10-25T08:30:00Z", "archivedBy": Typed.id("mem", 1)])))
        let t = try XCTUnwrap(V1Models.channel(typed, linked: Linked(try BoardV1.decode(Components.Schemas.Linked.self,
                                                                                        from: Typed.json(Typed.linked())))))
        let archive = try XCTUnwrap(t.archived)
        XCTAssertEqual(archive.at, ISO8601DateFormatter().date(from: "2026-10-25T08:30:00Z")?.timeIntervalSince1970)
        XCTAssertEqual(archive.by?.handle, "james")
        let name = try XCTUnwrap(archive.by?.name)                // the Directory's James, if another test taught it one
        XCTAssertTrue(name.hasPrefix("James"), name)
        XCTAssertEqual(archive.line(me: 7), "Archived by \(name)")
        XCTAssertEqual(archive.line(me: 1), "Archived by you", "your own")
        XCTAssertEqual(ChannelArchive(at: 1, by: nil).line(me: 1), "Archived by someone", "who isn't known yet")

        let open = try BoardV1.decode(Components.Schemas.Thread.self, from: Typed.json(Typed.channel(1019)))
        XCTAssertNil(V1Models.channel(open, linked: Linked(nil))?.archived)
    }

    // MARK: the lists

    /// Beside the fold the list asks for open channels only and the fold for archived ones, each paged on its own; with
    /// archived channels dimmed in place the list asks for both (no `archived`).
    func testTheListsAskForOpenOrArchivedChannels() async throws {
        let core = ChannelArchiveCore()
        let model = makeModel(core)
        let api = try XCTUnwrap(model.api)
        XCTAssertEqual(ArchivedLook.current, .fold, "the fold, until James picks otherwise ([21272])")
        XCTAssertEqual(ArchivedLook.fold.listed, false)
        XCTAssertNil(ArchivedLook.dimmed.listed)

        _ = try await api.channels(in: 3, archived: false)
        let fold = ArchivedFold(oldChannel: 3)
        await fold.load(api)
        _ = try await api.channels(in: 3)
        let asks = core.sent.filter { $0.method == "GET" }.map(\.path)
        XCTAssertEqual(asks.count, 3)
        XCTAssertTrue(asks[0].contains("channel=ch_3") && asks[0].contains("archived=false"), asks[0])
        XCTAssertTrue(asks[1].contains("archived=true"), asks[1])
        XCTAssertFalse(asks[2].contains("archived"), "both: " + asks[2])

        XCTAssertEqual(fold.channels.map(\.id), [7001], "the fold's own page")
        XCTAssertEqual(fold.channels.first?.archived?.by?.handle, "james")
        XCTAssertTrue(fold.hasMore, "core said there's more")
        await fold.loadMore(api)
        XCTAssertEqual(fold.channels.map(\.id), [7001, 7002])
        XCTAssertFalse(fold.hasMore)
    }

    /// A channel archived since the lists loaded leaves the open ones for the fold at once, and one unarchived comes back
    /// up in its place; the fold is newest first.
    func testRowsMoveBetweenTheListAndTheFoldAtOnce() async throws {
        let model = makeModel(ChannelArchiveCore())
        let api = try XCTUnwrap(model.api)
        let fold = ArchivedFold(oldChannel: 3)
        await fold.load(api)                                     // 7001, archived, at 300
        let list = [try channel(1018, at: 500), try channel(1019, at: 400), try channel(1020, at: 200)]
        XCTAssertEqual(ChannelArchiveRows.open(list, fold: fold, model).map(\.id), [1018, 1019, 1020])
        XCTAssertEqual(fold.shown(list, model).map(\.id), [7001])

        model.archives.hear(1019, ChannelArchive(at: 1, by: model.me), oldChannel: 3)
        XCTAssertEqual(ChannelArchiveRows.open(list, fold: fold, model).map(\.id), [1018, 1020], "gone from the open ones")
        XCTAssertEqual(fold.shown(list, model).map(\.id), [1019, 7001], "into the fold, newest first")
        XCTAssertNotNil(model.shown(list[1]).archived, "and its row says so")

        model.archives.hear(7001, nil, oldChannel: 3)
        XCTAssertEqual(ChannelArchiveRows.open(list, fold: fold, model).map(\.id), [1018, 7001, 1020], "back in its place")
        XCTAssertEqual(fold.shown(list, model).map(\.id), [1019])

        // the other look ([21272]): one list, every channel where it is, the archived ones marked (and dimmed by the rows)
        let dimmed = ChannelArchiveRows.open(list, fold: fold, model, look: .dimmed)
        XCTAssertEqual(dimmed.map(\.id), [1018, 1019, 1020])
        XCTAssertEqual(dimmed.map { $0.archived != nil }, [false, true, false])
    }

    // MARK: Archive and Unarchive

    /// Archive shows at once, as yours, then core's answer says when and by whom; its list and fold load again.
    func testArchiveShowsAtOnceThenCoresAnswer() async throws {
        let core = ChannelArchiveCore()
        let model = makeModel(core)
        let t = try channel(1018)
        let before = model.archives.revs[3] ?? 0
        model.archive(1018, oldChannel: 3)
        XCTAssertEqual(model.shown(t).archived?.by?.id, 9, "at once, by you")
        XCTAssertTrue(model.archives.isGoing(1018))
        XCTAssertEqual(model.archives.revs[3], before + 1, "the fold loads again")
        model.archive(1018, oldChannel: 3)                          // a second press while it goes: nothing more

        try await until("core's answer") { !model.archives.isGoing(1018) }
        let posts = core.sent.filter { $0.method == "POST" }
        XCTAssertEqual(posts.map(\.path), [Typed.path("/channels/ch_1018:archive")])
        XCTAssertEqual(try JSONSerialization.jsonObject(with: posts[0].body) as? [String: [String: String]],
                       ["channel": ["id": "ch_1018"]])
        XCTAssertEqual(model.shown(t).archived?.by?.handle, "james", "core's: archived by mem_1, James")
        XCTAssertEqual(model.shown(t).archived?.at, ISO8601DateFormatter().date(from: "2026-10-25T08:30:00Z")?.timeIntervalSince1970)
        XCTAssertNotNil(model.oldChannelRevs[3], "its list loads again")
        XCTAssertNil(model.notice)
        XCTAssertEqual(ChannelMenuRow(model.shown(t)).archived, true, "its menu has Unarchive now")
    }

    /// Unarchive: open at once, then core's answer.
    func testUnarchiveOpensItAgain() async throws {
        let core = ChannelArchiveCore()
        let model = makeModel(core)
        let t = try archived(7001)
        model.archive(7001, oldChannel: 3, false)
        XCTAssertNil(model.shown(t).archived, "open at once")
        try await until("core's answer") { !model.archives.isGoing(7001) }
        XCTAssertEqual(core.sent.filter { $0.method == "POST" }.map(\.path), [Typed.path("/channels/ch_7001:restore")])
        XCTAssertNil(model.shown(t).archived)
        XCTAssertEqual(ChannelMenuRow(model.shown(t)).archived, false)
    }

    /// Core doesn't take it (a guest, say): back as it was, with core's words.
    func testArchiveCoreRefusesPutsItBack() async throws {
        let core = ChannelArchiveCore(refuse: true)
        let model = makeModel(core)
        let t = try channel(1018)
        model.archive(1018, oldChannel: 3)
        XCTAssertNotNil(model.shown(t).archived)
        try await until("core's answer") { !model.archives.isGoing(1018) }
        XCTAssertNil(model.shown(t).archived, "open again")
        XCTAssertEqual(model.notice, "Couldn't archive it: Guests can't archive channels.")
    }

    // MARK: live

    /// channel.archived and channel.restored, from anywhere: the channel as it is now, at once on every list and screen, and
    /// its channel's list loads again.
    func testEventsArchiveAndRestoreAtOnce() async throws {
        let model = makeModel(ChannelArchiveCore())
        let t = try channel(1018)
        let gone = Typed.channel(1018, extra: ["archivedAt": "2026-10-25T08:30:00Z", "archivedBy": Typed.id("mem", 2)])
        model.apply([try Typed.boardEvent(Typed.event("evt_10", "channel.archived", ["channel": gone], oldChannel: 3, channel: 1018))])
        XCTAssertEqual(model.shown(t).archived?.by?.handle, "loupe")
        XCTAssertEqual(model.archives.state(of: 1018)?.line(me: 9), "Archived by Loupe", "the channel's bar, by its number")
        XCTAssertEqual(model.oldChannelRevs[3], "evt_10")

        let back = try Typed.boardEvent(Typed.event("evt_11", "channel.restored", ["channel": Typed.channel(1018)]))
        XCTAssertEqual(back.oldChannel, 3, "where, from the channel itself")
        XCTAssertEqual(back.channel, 1018)
        model.apply([back])
        XCTAssertNil(model.shown(t).archived)
        XCTAssertEqual(model.oldChannelRevs[3], "evt_11")
    }

    // MARK: a post refused

    /// A post core refused because the channel was archived meanwhile (409 on `channel`): not sent, with core's words, the
    /// channel archived at once; once it loads, who did it.
    func testAPostRefusedForAnArchivedChannel() async throws {
        let core = ChannelArchiveCore()
        let model = makeModel(core)
        let id = model.queue("one more thing", files: [], in: 1018)
        let sent = await model.deliver(id, in: 1018)
        XCTAssertNil(sent)
        let post = try XCTUnwrap(model.outbox[1018]?.first)
        XCTAssertTrue(post.archived, "the channel's view puts it back in the reply box")
        XCTAssertEqual(post.failed, "Archived by James on 25 Oct: nothing more can be posted in it until it's unarchived.")
        XCTAssertEqual(model.notice, post.failed, "core's words")
        XCTAssertEqual(model.archives.state(of: 1018)?.line(me: 9), "Archived by someone", "archived at once")

        var loaded = try channel(1018)
        loaded.archived = ChannelArchive(at: 50, by: Member(id: 1, handle: "james", name: "James", kind: "person",
                                                           description: nil, lastSeen: nil, wake: nil))
        model.archives.saw([loaded])
        XCTAssertEqual(model.archives.state(of: 1018)?.line(me: 9), "Archived by James", "what core said, once it loaded")

        let failure = BoardV1.Failure(status: 409, code: "conflict", message: "changed since revision 3", field: nil)
        XCTAssertFalse(failure.archivedChannel, "another 409 isn't")
    }

    /// A thread's menu: Archive or Unarchive where the row knows which, with its channel.
    func testTheMenuKnowsWhichWhereItCan() throws {
        let open = ChannelMenuRow(try channel(1018, in: 4))
        XCTAssertEqual(open.archived, false)
        XCTAssertEqual(open.oldChannel, 4)
        XCTAssertEqual(ChannelMenuRow(try archived(7001)).archived, true)
        let hit = SearchHit(channel: 9, title: "x", oldChannelId: 3, post: nil, matches: 1)
        XCTAssertNil(ChannelMenuRow(hit, known: nil).archived, "a search result its list hasn't had: neither")
        XCTAssertEqual(ChannelMenuRow(hit, known: try archived(9)).archived, true)
    }
}

/// A stand-in core for archiving: GetMe; ListThreads (archived=true: 7001, then 7002 on its next page); ArchiveThread and
/// RestoreThread (archived by James at 08:30, or a guest's refusal); and CreatePost refused, its channel archived.
final class ChannelArchiveCore: ClientTransport, @unchecked Sendable {
    struct Sent { let method: String; let path: String; let body: Data }
    private let lock = NSLock()
    private var log: [Sent] = []
    private let refuse: Bool

    init(refuse: Bool = false) { self.refuse = refuse }

    var sent: [Sent] { lock.withLock { log.filter { $0.path != Typed.mePath } } }

    private static let archivedBy: [String: Any] = ["archivedAt": "2026-10-25T08:30:00Z", "archivedBy": Typed.id("mem", 1)]

    func send(_ request: HTTPRequest, body: HTTPBody?, baseURL: URL, operationID: String) async throws -> (HTTPResponse, HTTPBody?) {
        let data = body == nil ? Data() : try await Data(collecting: body!, upTo: 1 << 20)
        let path = baseURL.path + (request.path ?? "")
        lock.withLock { log.append(Sent(method: request.method.rawValue, path: path, body: data)) }
        let channels = Typed.path("/threads")
        let (code, answer): (Int, Any) = switch path {
        case Typed.mePath: (200, Typed.me(9))
        case let p where p.hasPrefix(channels + "?") && p.contains("archived=true") && p.contains("after=next"):
            (200, ["channels": [Typed.channel(7002, extra: Self.archivedBy.merging(["lastPostAt": "2026-10-01T00:00:00Z"]) { _, b in b })],
                   "linked": Typed.linked()])
        case let p where p.hasPrefix(channels + "?") && p.contains("archived=true"):
            (200, ["channels": [Typed.channel(7001, extra: Self.archivedBy.merging(["lastPostAt": "1970-01-01T00:05:00Z"]) { _, b in b })],
                   "linked": Typed.linked(), "page": ["next": "next"]])
        case let p where p.hasPrefix(channels + "?"): (200, ["channels": [Typed.channel(1018)], "linked": Typed.linked()])
        case let p where p.hasSuffix(":archive") && refuse:
            (403, ["error": ["code": "forbidden", "message": "Guests can't archive channels."]])
        case let p where p.hasSuffix(":archive"):
            (200, ["channel": Typed.channel(Int(p.split(separator: "_").last!.split(separator: ":").first!)!, extra: Self.archivedBy),
                   "linked": Typed.linked()])
        case let p where p.hasSuffix(":restore"):
            (200, ["channel": Typed.channel(Int(p.split(separator: "_").last!.split(separator: ":").first!)!), "linked": Typed.linked()])
        case Typed.path("/posts"):
            (409, ["error": ["code": "conflict", "field": "channel",
                             "message": "Archived by James on 25 Oct: nothing more can be posted in it until it's unarchived."]])
        default: (404, ["error": ["code": "not_found", "message": "no such route"]])
        }
        return (HTTPResponse(status: .init(code: code), headerFields: [.contentType: "application/json"]), HTTPBody(Typed.json(answer)))
    }
}

/// Archiving against a real core (MB-638: shipwright/mb-638's), when THREADARCH_CORE and THREADARCH_TOKEN say where
/// (TEST_RUNNER_… for the simulator); skipped otherwise. A thread of its own in the core's first channel: Archive, the
/// lists' halves, a post refused with core's words, the screen's bar, channel.archived and channel.restored from ListEvents,
/// and Unarchive letting the same post through.
@MainActor
final class ChannelArchiveLiveTests: XCTestCase {
    func testArchivingAgainstALocalCore() async throws {
        let env = ProcessInfo.processInfo.environment
        guard let base = env["THREADARCH_CORE"].flatMap(URL.init(string:)), let token = env["THREADARCH_TOKEN"] else {
            throw XCTSkip("THREADARCH_CORE and THREADARCH_TOKEN not set")
        }
        let api = API(baseURL: base, token: token)
        let model = AppModel(api: api)
        let asked = try await model.workspaceID(BoardV1(api))
        let ws = try XCTUnwrap(asked)
        XCTAssertTrue(model.canArchiveChannels, "an owner")
        let start = try await BoardV1(api).events(in: ws, after: nil, wait: 0).next
        let t = try await api.startChannel(in: 1, title: "Archive me \(UUID().uuidString.prefix(6))", body: "first")
        XCTAssertNil(t.archived)

        model.archive(t.id, oldChannel: t.oldChannelId)
        for _ in 0..<100 where model.archives.isGoing(t.id) { try await Task.sleep(for: .milliseconds(50)) }
        let archive = try XCTUnwrap(model.archives.state(of: t.id), model.notice ?? "no notice")
        XCTAssertNotNil(archive.by, "core's answer links who: \(archive)")
        XCTAssertNil(model.notice)
        let archivedIDs = try await api.channels(in: t.oldChannelId, archived: true).channels.map(\.id)
        let openIDs = try await api.channels(in: t.oldChannelId, archived: false).channels.map(\.id)
        XCTAssertTrue(archivedIDs.contains(t.id), "the fold's half: \(archivedIDs)")
        XCTAssertFalse(openIDs.contains(t.id), "the open half: \(openIDs)")
        let screen = try await api.channelScreen(t.id)
        XCTAssertEqual(screen.detail.channel.archived?.by?.id, archive.by?.id, "the channel's screen reads it archived")

        let id = model.queue("one more thing", files: [], in: t.id)
        let refused = await model.deliver(id, in: t.id)
        XCTAssertNil(refused)
        let post = try XCTUnwrap(model.outbox[t.id]?.first)
        XCTAssertTrue(post.archived, "core's 409 on `channel`: \(post.failed ?? "-")")
        XCTAssertTrue(post.failed?.contains("archived by @") == true, post.failed ?? "-")

        model.archive(t.id, oldChannel: t.oldChannelId, false)
        for _ in 0..<100 where model.archives.isGoing(t.id) { try await Task.sleep(for: .milliseconds(50)) }
        XCTAssertNil(model.archives.state(of: t.id), model.notice ?? "")
        let sent = await model.deliver(id, in: t.id)
        XCTAssertEqual(sent?.body, "one more thing", "unarchived: the same post goes")

        let page = try await BoardV1(api).events(in: ws, after: start, wait: 0)
        let mine = page.items.filter { $0.channel == t.id && $0.type.hasPrefix("channel.") && $0.type != "channel.created" }
        XCTAssertEqual(mine.map(\.type).filter { $0 != "channel.read" }, ["channel.archived", "channel.restored"])
        XCTAssertEqual(mine.first { $0.type == "channel.archived" }?.oldChannel, t.oldChannelId)
        XCTAssertNotNil(mine.first { $0.type == "channel.archived" }?.channelInfo, "each carries the channel")
    }
}

#if os(iOS)
/// Archived channels drawn on this device, from a stand-in core: #board-eng's list with its Archived fold open, and an
/// archived channel with "Archived by James · Unarchive" where its reply box was, light and dark, as PNGs in
/// THREADARCH_RENDER_DIR (TEST_RUNNER_THREADARCH_RENDER_DIR). Skipped without it.
@MainActor
final class ChannelArchiveRenderTests: XCTestCase {
    func testRenderTheListAndAnArchivedChannel() async throws {
        guard let dir = ProcessInfo.processInfo.environment["THREADARCH_RENDER_DIR"].map({ URL(fileURLWithPath: $0) }) else {
            throw XCTSkip("THREADARCH_RENDER_DIR not set")
        }
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        let now = Date()
        func ago(_ s: Double) -> String { ISO8601DateFormatter().string(from: now.addingTimeInterval(-s)) }
        let by: [String: Any] = ["archivedAt": ago(3600), "archivedBy": Typed.id("mem", 1)]
        let open = [Typed.channel(17032, title: "MB-541 · voice calls with agents", replies: 146, extra: ["lastPostAt": ago(26 * 60), "preview": "Done: mac-m4 and nixos both run release 48's node"]),
                    Typed.channel(1018, title: "Bug reports", replies: 31, extra: ["lastPostAt": ago(39 * 60), "preview": "The fold keeps its place as you come back"]),
                    Typed.channel(7945, title: "Todos", replies: 8, extra: ["lastPostAt": ago(21 * 3600), "preview": "Book the dentist"])]
        let archived = [Typed.channel(2141, title: "The old roadmap", replies: 52, extra: by.merging(["lastPostAt": ago(2 * 86_400), "preview": "Superseded by MB-600's plan"]) { _, b in b }),
                        Typed.channel(649, title: "UI/UX, before the split", replies: 410, extra: by.merging(["lastPostAt": ago(9 * 86_400), "preview": "Moved to #board-eng"]) { _, b in b })]
        let posts = [Typed.post(21401, channel: 2141, author: 2, text: "The Q3 roadmap as it stood: three releases, voice calls first, then the trace view.", at: ago(3 * 86_400)),
                     Typed.post(21402, channel: 2141, author: 1, text: "Superseded by MB-600's plan. Archiving this one so nobody plans from it, but keeping it to read.", at: ago(2 * 86_400))]
        let api = API(baseURL: URL(string: "https://threadarch-renders.invalid")!, token: "mb_threadarch_renders")
        BoardV1.answer(api, with: StubTransport { _, path, _ in
            if path.hasSuffix("/me") { return (200, Typed.json(Typed.me(9))) }
            if path.contains("/threads?"), path.contains("archived=true") { return (200, Typed.json(["channels": archived, "linked": Typed.linked()])) }
            if path.contains("/threads?") { return (200, Typed.json(["channels": open, "linked": Typed.linked()])) }
            if path.contains("/channels/ch_2141") {
                return (200, Typed.json(["channel": archived[0], "posts": posts, "linked": Typed.linked()]))
            }
            return (404, Data(#"{"error": {"code": "not_found", "message": "Not Found"}}"#.utf8))
        })
        let model = AppModel(api: api)
        _ = try? await model.workspaceID(BoardV1(api))                   // an owner's: Unarchive is theirs
        model.me = Member(id: 9, handle: "james-briggs", name: "James Briggs", kind: "person", description: nil, lastSeen: nil, wake: nil)
        model.oldChannels = [try API.decoder.decode(oldChannel.self, from: JSONSerialization.data(withJSONObject: [
            "id": 3, "name": "board-eng", "kind": "channel", "created_at": 1, "unread": 0, "last_read": 0, "mentions": 0, "title": "board-eng"]))]
        ArchivedFold.opened = [3]
        defer { ArchivedFold.opened = [] }
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        let window = UIWindow(windowScene: scene)
        window.windowLevel = .alert + 1
        window.makeKeyAndVisible()
        defer { window.isHidden = true }
        let device = UIDevice.current.userInterfaceIdiom == .pad ? "ipad" : "iphone"
        let screens: [(String, () -> AnyView)] = [
            ("list", { AnyView(NavigationStack { CategoryView(oldChannelId: 3) }) }),
            ("channel", { AnyView(NavigationStack { ChannelView(channelId: 2141) }) }),
        ]
        for style in [UIUserInterfaceStyle.light, .dark] {
            window.overrideUserInterfaceStyle = style
            for (name, view) in screens {
                window.rootViewController = UIHostingController(rootView: view().environment(model))
                try await Task.sleep(for: .seconds(2.5))
                let image = UIGraphicsImageRenderer(bounds: window.bounds).image { _ in
                    window.drawHierarchy(in: window.bounds, afterScreenUpdates: true)
                }
                let url = dir.appendingPathComponent("\(device)-threadarchive-\(name)-\(style == .dark ? "dark" : "light").png")
                try XCTUnwrap(image.pngData()).write(to: url)
                print("render:", url.path)
            }
        }
        XCTAssertEqual(model.archives.state(of: 2141)?.by?.handle, "james", "the channel loaded archived")
    }
}
#endif
