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
/// asks (your open ones, archived in the fold), Archive and Unarchive at once with core's answer after (and back if core
/// says no), channel.archived and channel.restored, and a post core refused for it.
@MainActor
final class ChannelArchiveTests: XCTestCase {
    private func decode<T: Decodable>(_ type: T.Type, _ json: [String: Any]) throws -> T {
        try API.decoder.decode(T.self, from: JSONSerialization.data(withJSONObject: json))
    }

    private func channel(_ id: Int, kind: String = "channel", at: Double = 100) throws -> Channel {
        try decode(Channel.self, ["id": id, "kind": kind, "title": "Bug reports \(id)", "created_at": 1, "last_post_at": at,
                                  "post_count": 9, "unread": 0, "mentions": 0, "joined": true])
    }

    private func archived(_ id: Int, at: Double = 100) throws -> Channel {
        var t = try channel(id, at: at)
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
        Directory.shared.learn(members: [])                       // who it was is Linked's James, not one another test taught it
        let typed = try BoardV1.decode(Components.Schemas.Channel.self, from: Typed.json(
            Typed.channel(1018, extra: ["archivedAt": "2026-10-25T08:30:00Z", "archivedBy": Typed.id("mem", 1)])))
        let t = try XCTUnwrap(V1Models.channel(typed, linked: Linked(try BoardV1.decode(Components.Schemas.Linked.self,
                                                                                        from: Typed.json(Typed.linked())))))
        let archive = try XCTUnwrap(t.archived)
        XCTAssertEqual(archive.at, ISO8601DateFormatter().date(from: "2026-10-25T08:30:00Z")?.timeIntervalSince1970)
        XCTAssertEqual(archive.by?.handle, "james")
        let name = try XCTUnwrap(archive.by?.name)
        XCTAssertTrue(name.hasPrefix("James"), name)
        XCTAssertEqual(archive.line(me: 7), "Archived by \(name)")
        XCTAssertEqual(archive.line(me: 1), "Archived by you", "your own")
        XCTAssertEqual(ChannelArchive(at: 1, by: nil).line(me: 1), "Archived by someone", "who isn't known yet")

        let open = try BoardV1.decode(Components.Schemas.Channel.self, from: Typed.json(Typed.channel(1019)))
        XCTAssertNil(V1Models.channel(open, linked: Linked(nil))?.archived)
    }

    // MARK: the lists

    /// Your list asks for open channels only and the fold for archived ones, every page of each.
    func testTheListsAskForOpenOrArchivedChannels() async throws {
        let core = ChannelArchiveCore()
        let model = makeModel(core)
        let api = try XCTUnwrap(model.api)
        let open = try await api.channels()
        let fold = ArchivedFold()
        await fold.load(api)
        _ = try await api.channels(archived: nil)
        let asks = core.sent.filter { $0.method == "GET" }.map(\.path)
        XCTAssertEqual(asks.count, 4)
        XCTAssertTrue(asks[0].hasPrefix(Typed.path("/channels?")) && asks[0].contains("archived=false"), asks[0])
        XCTAssertTrue(asks[1].contains("archived=true"), asks[1])
        XCTAssertTrue(asks[2].contains("archived=true") && asks[2].contains("after=next"), "its next page: " + asks[2])
        XCTAssertFalse(asks[3].contains("archived"), "both: " + asks[3])
        XCTAssertEqual(open.map(\.id), [1018])
        XCTAssertEqual(fold.channels.map(\.id), [7001, 7002], "the fold's own pages")
        XCTAssertEqual(fold.channels.first?.archived?.by?.handle, "james")
        XCTAssertTrue(fold.loaded)
    }

    /// A channel unarchived since the fold loaded leaves it at once, and one archived again comes back; newest first.
    func testRowsLeaveTheFoldAtOnce() async throws {
        let model = makeModel(ChannelArchiveCore())
        let fold = ArchivedFold()
        await fold.load(try XCTUnwrap(model.api))                // 7001 and 7002, archived
        XCTAssertEqual(fold.shown(model).map(\.id), [7002, 7001], "newest first")
        model.archives.hear(7001, nil)
        XCTAssertEqual(fold.shown(model).map(\.id), [7002], "open again: out of the fold")
        model.archives.hear(7001, ChannelArchive(at: 1, by: model.me))
        XCTAssertEqual(fold.shown(model).map(\.id), [7002, 7001])
        XCTAssertNil(model.shown(try channel(1019)).archived, "one nothing was heard of is as it loaded")
        model.archives.hear(1019, ChannelArchive(at: 1, by: model.me))
        XCTAssertNotNil(model.shown(try channel(1019)).archived, "and archived, its row says so")
    }

    // MARK: Archive and Unarchive

    /// Archive shows at once, as yours, then core's answer says when and by whom; it leaves your list, and the fold loads again.
    func testArchiveShowsAtOnceThenCoresAnswer() async throws {
        let core = ChannelArchiveCore()
        let model = makeModel(core)
        let t = try channel(1018)
        model.channels = [t, try channel(1019)]
        let before = model.archives.rev
        model.archive(1018)
        XCTAssertEqual(model.shown(t).archived?.by?.id, 9, "at once, by you")
        XCTAssertTrue(model.archives.isGoing(1018))
        XCTAssertEqual(model.archives.rev, before + 1, "the fold loads again")
        model.archive(1018)                          // a second press while it goes: nothing more

        try await until("core's answer") { !model.archives.isGoing(1018) }
        let posts = core.sent.filter { $0.method == "POST" }
        XCTAssertEqual(posts.map(\.path), [Typed.path("/channels/ch_1018:archive")])
        XCTAssertEqual(try JSONSerialization.jsonObject(with: posts[0].body) as? [String: [String: String]],
                       ["channel": ["id": "ch_1018"]])
        XCTAssertEqual(model.shown(t).archived?.by?.handle, "james", "core's: archived by mem_1, James")
        XCTAssertEqual(model.shown(t).archived?.at, ISO8601DateFormatter().date(from: "2026-10-25T08:30:00Z")?.timeIntervalSince1970)
        XCTAssertEqual(model.channels.map(\.id), [1019], "your list holds the open ones")
        XCTAssertNil(model.notice)
        XCTAssertEqual(ChannelMenuRow(model.shown(t)).archived, true, "its menu has Unarchive now")
    }

    /// Unarchive: open at once, then core's answer, and it's in your list again.
    func testUnarchiveOpensItAgain() async throws {
        let core = ChannelArchiveCore()
        let model = makeModel(core)
        let t = try archived(7001)
        model.archive(7001, false)
        XCTAssertNil(model.shown(t).archived, "open at once")
        try await until("core's answer") { !model.archives.isGoing(7001) }
        XCTAssertEqual(core.sent.filter { $0.method == "POST" }.map(\.path), [Typed.path("/channels/ch_7001:restore")])
        XCTAssertNil(model.shown(t).archived)
        XCTAssertEqual(model.channels.map(\.id), [7001])
        XCTAssertEqual(ChannelMenuRow(model.shown(t)).archived, false)
    }

    /// Core doesn't take it (a guest, say): back as it was, with core's words.
    func testArchiveCoreRefusesPutsItBack() async throws {
        let core = ChannelArchiveCore(refuse: true)
        let model = makeModel(core)
        let t = try channel(1018)
        model.archive(1018)
        XCTAssertNotNil(model.shown(t).archived)
        try await until("core's answer") { !model.archives.isGoing(1018) }
        XCTAssertNil(model.shown(t).archived, "open again")
        XCTAssertEqual(model.notice, "Couldn't archive it: Guests can't archive channels.")
    }

    // MARK: live

    /// channel.archived and channel.restored, from anywhere: the channel as it is now, at once on every list and screen:
    /// out of your list and back in it, if you're in it.
    func testEventsArchiveAndRestoreAtOnce() async throws {
        let model = makeModel(ChannelArchiveCore())
        let t = try channel(1018)
        model.channels = [t, try channel(1019)]
        let gone = Typed.channel(1018, extra: ["archivedAt": "2026-10-25T08:30:00Z", "archivedBy": Typed.id("mem", 2)])
        model.apply([try Typed.boardEvent(Typed.event("evt_10", "channel.archived", ["channel": gone], channel: 1018))])
        XCTAssertEqual(model.shown(t).archived?.by?.handle, "loupe")
        XCTAssertEqual(model.archives.state(of: 1018)?.line(me: 9), "Archived by Loupe", "the channel's bar, by its number")
        XCTAssertEqual(model.channels.map(\.id), [1019])

        let back = try Typed.boardEvent(Typed.event("evt_11", "channel.restored", ["channel": Typed.channel(1018)]))
        XCTAssertEqual(back.channel, 1018, "from the channel itself, the event naming none")
        model.apply([back])
        XCTAssertNil(model.shown(t).archived)
        XCTAssertEqual(Set(model.channels.map(\.id)), [1018, 1019])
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

    /// A channel's menu: Archive or Unarchive where the row knows which; a DM's has neither (it can't be archived).
    func testTheMenuKnowsWhichWhereItCan() throws {
        let open = ChannelMenuRow(try channel(1018))
        XCTAssertEqual(open.archived, false)
        XCTAssertNil(ChannelMenuRow(try channel(8, kind: "dm")).archived, "a DM")
        XCTAssertEqual(ChannelMenuRow(try archived(7001)).archived, true)
        let hit = SearchHit(channel: 9, title: "x", post: nil, matches: 1)
        XCTAssertNil(ChannelMenuRow(hit, known: nil).archived, "a search result the app hasn't had: neither")
        XCTAssertEqual(ChannelMenuRow(hit, known: try archived(9)).archived, true)
    }
}

/// A stand-in core for archiving: GetMe; ListChannels (archived=true: 7001, then 7002 on its next page); ArchiveChannel and
/// RestoreChannel (archived by James at 08:30, or a guest's refusal); and CreatePost refused, its channel archived.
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
        let channels = Typed.path("/channels")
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

/// Archiving against a real core (MB-638: shipwright/mb-638's), when CHANNELARCHIVE_CORE and CHANNELARCHIVE_TOKEN say where
/// (TEST_RUNNER_… for the simulator); skipped otherwise. A channel of its own: Archive, the
/// lists' halves, a post refused with core's words, the screen's bar, channel.archived and channel.restored from ListEvents,
/// and Unarchive letting the same post through.
@MainActor
final class ChannelArchiveLiveTests: XCTestCase {
    func testArchivingAgainstALocalCore() async throws {
        let env = ProcessInfo.processInfo.environment
        guard let base = env["CHANNELARCHIVE_CORE"].flatMap(URL.init(string:)), let token = env["CHANNELARCHIVE_TOKEN"] else {
            throw XCTSkip("CHANNELARCHIVE_CORE and CHANNELARCHIVE_TOKEN not set")
        }
        let api = API(baseURL: base, token: token)
        let model = AppModel(api: api)
        let asked = try await model.workspaceID(BoardV1(api))
        let ws = try XCTUnwrap(asked)
        XCTAssertTrue(model.canArchiveChannels, "an owner")
        let start = try await BoardV1(api).events(in: ws, after: nil, wait: 0).next
        let t = try await api.createChannel(name: "Archive me \(UUID().uuidString.prefix(6))", body: "first")
        XCTAssertNil(t.archived)

        model.archive(t.id)
        for _ in 0..<100 where model.archives.isGoing(t.id) { try await Task.sleep(for: .milliseconds(50)) }
        let archive = try XCTUnwrap(model.archives.state(of: t.id), model.notice ?? "no notice")
        XCTAssertNotNil(archive.by, "core's answer links who: \(archive)")
        XCTAssertNil(model.notice)
        let archivedIDs = try await api.channels(archived: true).map(\.id)
        let openIDs = try await api.channels(archived: false).map(\.id)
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

        model.archive(t.id, false)
        for _ in 0..<100 where model.archives.isGoing(t.id) { try await Task.sleep(for: .milliseconds(50)) }
        XCTAssertNil(model.archives.state(of: t.id), model.notice ?? "")
        let sent = await model.deliver(id, in: t.id)
        XCTAssertEqual(sent?.body, "one more thing", "unarchived: the same post goes")

        let page = try await BoardV1(api).events(in: ws, after: start, wait: 0)
        let mine = page.items.filter { $0.channel == t.id && $0.type.hasPrefix("channel.") && $0.type != "channel.created" }
        XCTAssertEqual(mine.map(\.type).filter { $0 != "channel.read" }, ["channel.archived", "channel.restored"])
        XCTAssertNotNil(mine.first { $0.type == "channel.archived" }?.channelInfo, "each carries the channel")
    }
}

#if os(iOS)
/// Archived channels drawn on this device, from a stand-in core: an archived channel with "Archived by James · Unarchive" where its reply box was, light and dark, as PNGs in
/// CHANNELARCHIVE_RENDER_DIR (TEST_RUNNER_CHANNELARCHIVE_RENDER_DIR). Skipped without it.
@MainActor
final class ChannelArchiveRenderTests: XCTestCase {
    func testRenderAnArchivedChannel() async throws {
        guard let dir = ProcessInfo.processInfo.environment["CHANNELARCHIVE_RENDER_DIR"].map({ URL(fileURLWithPath: $0) }) else {
            throw XCTSkip("CHANNELARCHIVE_RENDER_DIR not set")
        }
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        let now = Date()
        func ago(_ s: Double) -> String { ISO8601DateFormatter().string(from: now.addingTimeInterval(-s)) }
        let by: [String: Any] = ["archivedAt": ago(3600), "archivedBy": Typed.id("mem", 1)]
        let archived = Typed.channel(2141, name: "The old roadmap", posts: 52, extra: by.merging(["lastPostAt": ago(2 * 86_400)]) { _, b in b })
        let posts = [Typed.post(21401, channel: 2141, author: 2, text: "The Q3 roadmap as it stood: three releases, voice calls first, then the trace view.", at: ago(3 * 86_400)),
                     Typed.post(21402, channel: 2141, author: 1, text: "Superseded by MB-600's plan. Archiving this one so nobody plans from it, but keeping it to read.", at: ago(2 * 86_400))]
        let api = API(baseURL: URL(string: "https://channelarchive-renders.invalid")!, token: "mb_channelarchive_renders")
        BoardV1.answer(api, with: StubTransport { _, path, _ in
            if path.hasSuffix("/me") { return (200, Typed.json(Typed.me(9))) }
            if path.contains("/channels/ch_2141") {
                return (200, Typed.json(["channel": archived, "posts": posts, "linked": Typed.linked()]))
            }
            return (404, Data(#"{"error": {"code": "not_found", "message": "Not Found"}}"#.utf8))
        })
        let model = AppModel(api: api)
        _ = try? await model.workspaceID(BoardV1(api))                   // an owner's: Unarchive is theirs
        model.me = Member(id: 9, handle: "james-briggs", name: "James Briggs", kind: "person", description: nil, lastSeen: nil, wake: nil)
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        let window = UIWindow(windowScene: scene)
        window.windowLevel = .alert + 1
        window.makeKeyAndVisible()
        defer { window.isHidden = true }
        let device = UIDevice.current.userInterfaceIdiom == .pad ? "ipad" : "iphone"
        let screens: [(String, () -> AnyView)] = [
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
                let url = dir.appendingPathComponent("\(device)-channelarchive-\(name)-\(style == .dark ? "dark" : "light").png")
                try XCTUnwrap(image.pngData()).write(to: url)
                print("render:", url.path)
            }
        }
        XCTAssertEqual(model.archives.state(of: 2141)?.by?.handle, "james", "the channel loaded archived")
    }
}
#endif
