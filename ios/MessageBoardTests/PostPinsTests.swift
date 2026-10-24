import HTTPTypes
import OpenAPIRuntime
import SwiftUI
import XCTest
@testable import MessageBoard

/// Pinned posts and side threads (MB-624; James, thread 649 [19387]): core's pins read, a pin going at once (its tint
/// and the list) and then to core, Undo, a failure putting it back with core's words, a core without pins, the events
/// from your other devices, a deleted post's pin, and the links.
@MainActor
final class PostPinsTests: XCTestCase {
    nonisolated private static func ref(_ kind: String, _ id: String, _ label: String, _ url: String = "", state: String = "open") -> String {
        #"{"kind": "\#(kind)", "id": "\#(id)", "label": "\#(label)", "url": "\#(url)", "state": "\#(state)"}"#
    }

    /// One of core's pins (PostPinOut).
    nonisolated static func pin(_ post: Int, side: Bool = false, at: String = "2026-10-24T06:40:00Z", text: String = "Ship it on Friday",
                    gone: Bool = false) -> String {
        let p = gone ? ref("post", "post_\(post)", "[\(post)]", state: "missing")
            : ref("post", "post_\(post)", "[\(post)] in UI/UX", "pointman://thread/649?post=\(post)")
        return #"{"post": \#(p), "thread": \#(ref("thread", "thr_649", "UI/UX", "pointman://thread/649")), "channel": \#(ref("channel", "ch_3", "#board-eng", "pointman://channel/3")), "side": \#(side), "pinned_at": "\#(at)", "author": \#(ref("agent", "mem_4", "@loupe", "pointman://member/loupe")), "excerpt": "\#(gone ? "" : text)"}"#
    }

    private func decoded<T: Decodable>(_ type: T.Type, _ json: String) throws -> T {
        try JSONDecoder().decode(T.self, from: Data(json.utf8))
    }

    private func message(_ id: Int, side: Bool = false, pinned: String? = nil) throws -> Message {
        var extra = side ? #", "side": {"count": 2, "last_at": "2026-10-24T06:41:00Z", "last_id": "post_\#(id + 1)", "people": ["james"], "unread": 0}"# : ""
        if let pinned { extra += #", "pinned": "\#(pinned)""# }
        let json = #"{"id": "post_\#(id)", "thread": "thr_649", "channel": "ch_3", "author": {"id": "mem_4", "handle": "loupe", "name": "Loupe", "kind": "agent"}, "text": "Ship   it\non Friday", "created_at": "2026-10-24T06:30:00Z"\#(extra)}"#
        return try XCTUnwrap(V1Models.message(try decoded(BoardV1.Post.self, json)))
    }

    private func event(_ json: [String: Any]) throws -> BoardV1.Event {
        var all: [String: Any] = ["at": "2026-10-24T06:45:00Z", "cursor": "ev_1", "workspace": "ws_1"]
        all.merge(json) { _, new in new }
        return try JSONDecoder().decode(BoardV1.Event.self, from: JSONSerialization.data(withJSONObject: all))
    }

    /// A model on a stand-in core, its Undo `wait` short.
    private func makeModel(_ core: PinCore, wait: Duration = .milliseconds(300)) -> AppModel {
        let api = API(baseURL: URL(string: "https://pins-\(UUID().uuidString).example")!, token: "mb_\(UUID().uuidString)")
        BoardV1.answer(api, with: core)
        let model = AppModel(api: api)
        model.pins.undoFor = wait
        return model
    }

    /// Waits up to 3 s for `done`.
    private func until(_ what: String, _ done: () -> Bool) async throws {
        for _ in 0..<60 where !done() { try await Task.sleep(for: .milliseconds(50)) }
        XCTAssertTrue(done(), "waited for \(what)")
    }

    private func body(_ sent: PinCore.Sent?) throws -> [String: AnyHashable]? {
        guard let data = sent?.body, !data.isEmpty else { return nil }
        return try JSONSerialization.jsonObject(with: data) as? [String: AnyHashable]
    }

    // MARK: core's words

    /// A pin as core lists it: its post, thread and channel by their Refs, its author's handle, its text and where it is;
    /// a deleted post's is a missing Ref with no text, still listed.
    func testCoresPinsRead() throws {
        let page = try decoded(Components.Schemas.PagePostPinOut.self,
                               #"{"items": [\#(Self.pin(12)), \#(Self.pin(30, side: true)), \#(Self.pin(7, gone: true))], "next": null}"#)
        let pins = page.items.compactMap { PostPin($0) }
        XCTAssertEqual(pins.map(\.post), [12, 30, 7])
        let one = pins[0]
        XCTAssertEqual(one.thread, 649)
        XCTAssertEqual(one.channel, 3)
        XCTAssertFalse(one.side)
        XCTAssertEqual(one.kind, .post)
        XCTAssertEqual(one.author, "loupe")
        XCTAssertEqual(one.excerpt, "Ship it on Friday")
        XCTAssertEqual(one.place, "UI/UX · #board-eng")
        XCTAssertEqual(one.pinnedAt, BoardV1.seconds("2026-10-24T06:40:00Z"))
        XCTAssertFalse(one.missing)
        XCTAssertEqual(pins[1].kind, .side)
        XCTAssertEqual(pins[1].place, "UI/UX · #board-eng · with its side thread")
        XCTAssertTrue(pins[2].missing, "a deleted post's pin stays, as a missing Ref")
        XCTAssertEqual(pins[2].excerpt, "")
        XCTAssertTrue(pins[2].spoken.hasPrefix("Deleted post, by "), pins[2].spoken)
    }

    /// PostOut.pinned is yours: post, side, or nil (not pinned, or a core before pins).
    func testAPostSaysWhetherYouPinnedIt() throws {
        XCTAssertEqual(try message(1, pinned: "post").pinned, .post)
        XCTAssertEqual(try message(2, pinned: "side").pinned, .side)
        XCTAssertNil(try message(3).pinned)
        var live = try message(4)
        V1Models.answers(try decoded(BoardV1.Post.self, #"{"id": "post_4", "thread": "thr_649", "channel": "ch_3", "author": {"id": "mem_4", "handle": "loupe", "name": "Loupe", "kind": "agent"}, "text": "x", "created_at": "2026-10-24T06:30:00Z", "pinned": "post"}"#),
                         into: &live)
        XCTAssertEqual(live.pinned, .post, "a post drawn from an event says so too (LivePosts)")
    }

    // MARK: pin and unpin

    /// Pin: the tint and the list at once, with Undo; then core, whose row it shows from then on.
    func testAPinGoesAtOnceThenToCore() async throws {
        let core = PinCore()
        let model = makeModel(core)
        await model.loadPins()
        XCTAssertEqual(model.pins.list, [])
        let m = try message(12)
        model.pin(m, .post)
        XCTAssertEqual(model.pins.kind(of: m), .post, "tinted at once")
        XCTAssertEqual(model.pins.list?.map(\.post), [12], "and in Pinned")
        XCTAssertEqual(model.pins.list?.first?.excerpt, "Ship it on Friday", "its text on one line")
        XCTAssertEqual(model.pins.undo?.said, "Pinned")
        try await until("the pin") { core.acts.count == 1 && model.pins.list?.first?.pinnedAt == BoardV1.seconds("2026-10-24T06:40:00Z") }
        let sent = try XCTUnwrap(core.acts.first)
        XCTAssertEqual(sent.method, "PUT")
        XCTAssertEqual(sent.path, "/v1/workspaces/ws_1/pins/post_12")
        XCTAssertEqual(try body(sent), ["side": false])
        XCTAssertEqual(model.pins.list?.first?.place, "UI/UX · #board-eng", "core's row")
        try await until("Undo's end") { model.pins.undo == nil }
        XCTAssertNil(model.notice)
    }

    /// Pin with Side Thread sends side, and its row opens the side thread with the root on top.
    func testPinWithItsSideThread() async throws {
        let core = PinCore()
        let model = makeModel(core)
        let root = try message(30, side: true)
        model.pin(root, .side)
        XCTAssertEqual(model.pins.kind(of: root), .side)
        XCTAssertEqual(model.pins.undo?.said, "Pinned with its side thread")
        try await until("the pin") { core.acts.count == 1 }
        XCTAssertEqual(try body(core.acts.first), ["side": true])
        let place = await model.pinPlace(try XCTUnwrap(PostPin(try decoded(Components.Schemas.PostPinOut.self, Self.pin(30, side: true)))))
        XCTAssertEqual(place, PostJump(thread: 649, post: 30, root: 30))
    }

    /// Undo: back as it was, and core told so after the pin, never before it.
    func testUndoUnpinsAfterThePin() async throws {
        let core = PinCore(actWait: 0.2)
        let model = makeModel(core)
        await model.loadPins()
        let m = try message(12)
        model.pin(m, .post)
        let undo = try XCTUnwrap(model.pins.undo)
        model.undoPin(undo)
        XCTAssertNil(model.pins.kind(of: m), "untinted at once")
        XCTAssertEqual(model.pins.list, [])
        XCTAssertNil(model.pins.undo, "nothing more to undo")
        try await until("both calls") { core.acts.count == 2 }
        XCTAssertEqual(core.acts.map(\.method), ["PUT", "DELETE"], "in the order they were made")
        try await Task.sleep(for: .milliseconds(300))
        XCTAssertNil(model.pins.kind(of: m), "the pin's answer, coming after, doesn't put it back")
        XCTAssertEqual(model.pins.list, [])
    }

    /// Unpin from Pinned: off the list at once, then core; its Undo pins it again as it was, with its side thread.
    func testUnpinFromTheListAndUndo() async throws {
        let core = PinCore(pins: [Self.pin(30, side: true), Self.pin(12, at: "2026-10-24T06:10:00Z")])
        let model = makeModel(core)
        await model.loadPins()
        XCTAssertEqual(model.pins.list?.map(\.post), [30, 12])
        let side = try XCTUnwrap(model.pins.list?.first)
        model.unpin(side)
        XCTAssertEqual(model.pins.list?.map(\.post), [12])
        XCTAssertEqual(model.pins.undo?.said, "Unpinned")
        XCTAssertNil(model.pins.kind(of: try message(30, side: true, pinned: "side")), "its post isn't tinted, whatever it was drawn with")
        try await until("the unpin") { core.acts.count == 1 }
        XCTAssertEqual(core.acts.first?.method, "DELETE")
        XCTAssertEqual(core.acts.first?.path, "/v1/workspaces/ws_1/pins/post_30")
        model.undoPin(try XCTUnwrap(model.pins.undo))
        XCTAssertEqual(model.pins.list?.map(\.post), [30, 12], "back in its place")
        try await until("the pin again") { core.acts.count == 2 }
        XCTAssertEqual(core.acts.last?.method, "PUT")
        XCTAssertEqual(try body(core.acts.last), ["side": true], "with its side thread, as it was")
    }

    /// Core doesn't take it: back as it was, saying why in core's words.
    func testAFailurePutsItBack() async throws {
        let core = PinCore(actStatus: 403)
        let model = makeModel(core)
        await model.loadPins()
        let m = try message(12)
        model.pin(m, .post)
        try await until("the failure") { model.notice != nil }
        XCTAssertNil(model.pins.kind(of: m))
        XCTAssertEqual(model.pins.list, [])
        XCTAssertNil(model.pins.undo, "no Undo for what didn't happen")
        XCTAssertEqual(model.notice, "Couldn't pin it: that post isn't yours to see")
    }

    /// An unpin core says wasn't pinned (its own 404): unpinned all the same, nothing said.
    func testUnpinningOneCoreHasNot() async throws {
        let core = PinCore(pins: [Self.pin(12)], actStatus: 404)
        let model = makeModel(core)
        await model.loadPins()
        model.unpin(try XCTUnwrap(model.pins.list?.first))
        try await until("the unpin") { core.acts.count == 1 }
        try await Task.sleep(for: .milliseconds(100))
        XCTAssertEqual(model.pins.list, [])
        XCTAssertNil(model.notice)
    }

    /// A core before pins (its 404 for a route it hasn't got): the list says so, and so does a pin, which comes off.
    func testACoreWithoutPins() async throws {
        let core = PinCore(routes: false)
        let model = makeModel(core)
        await model.loadPins()
        XCTAssertTrue(model.pins.missing)
        XCTAssertNil(model.pins.list)
        model.pins.missing = false                      // a post's menu offered Pin before the list was asked
        let m = try message(12)
        model.pin(m, .post)
        try await until("the refusal") { model.notice != nil }
        XCTAssertNil(model.pins.kind(of: m))
        XCTAssertTrue(model.pins.missing, "the menus leave Pin out from now on")
        XCTAssertEqual(model.notice, "This board can't pin posts yet: it needs updating.")
    }

    // MARK: your other devices

    /// pin.added and pin.removed from another device: the tint and the list follow; a pin.added whose pin is null
    /// (unpinned since) changes nothing, its pin.removed coming after.
    func testEventsFromYourOtherDevices() async throws {
        let core = PinCore()
        let model = makeModel(core)
        await model.loadPins()
        let m = try message(12)
        let pin = try JSONSerialization.jsonObject(with: Data(Self.pin(12).utf8))
        model.apply([try event(["type": "pin.added", "post_id": "post_12", "thread": "thr_649", "pin": pin])])
        XCTAssertEqual(model.pins.kind(of: m), .post)
        XCTAssertEqual(model.pins.list?.map(\.post), [12])
        model.apply([try event(["type": "pin.added", "post_id": "post_13", "thread": "thr_649", "cursor": "ev_2"])])
        XCTAssertEqual(model.pins.list?.map(\.post), [12], "a pin.added with no pin")
        model.apply([try event(["type": "pin.removed", "post_id": "post_12", "thread": "thr_649", "cursor": "ev_3"])])
        XCTAssertNil(model.pins.kind(of: try message(12, pinned: "post")), "unpinned, though its post was drawn pinned")
        XCTAssertEqual(model.pins.list, [])
        XCTAssertTrue(core.acts.isEmpty, "nothing sent for another device's")
    }

    /// Core's list, once loaded whole, is what's pinned: a post drawn pinned that isn't in it isn't, and one in it is.
    func testTheWholeListSaysWhatsPinned() async throws {
        let core = PinCore(pins: [Self.pin(12, side: true)])
        let model = makeModel(core)
        XCTAssertEqual(model.pins.kind(of: try message(20, pinned: "post")), .post, "before the list: its post's word")
        await model.loadPins()
        XCTAssertNil(model.pins.kind(of: try message(20, pinned: "post")))
        XCTAssertEqual(model.pins.kind(of: try message(12)), .side)
        model.pins.gap()
        XCTAssertEqual(model.pins.kind(of: try message(20, pinned: "post")), .post, "after a gap, the posts' word until it's asked again")
    }

    // MARK: a deleted post, the links

    /// A deleted post's pin: "Deleted post" in its row, it opens its thread, and it's unpinned like any.
    func testADeletedPostsPin() async throws {
        let core = PinCore(pins: [Self.pin(7, gone: true)])
        let model = makeModel(core)
        await model.loadPins()
        let gone = try XCTUnwrap(model.pins.list?.first)
        XCTAssertTrue(gone.missing)
        let place = await model.pinPlace(gone)
        XCTAssertEqual(place, PostJump(thread: 649, post: 649), "its thread")
        model.unpin(gone)
        try await until("the unpin") { core.acts.count == 1 }
        XCTAssertEqual(model.pins.list, [])
        XCTAssertTrue(gone.spoken.hasPrefix("Deleted post"))
        // and a deleted post isn't pinned from the keys (its menu leaves Pin out the same way)
        let deleted = try API.decoder.decode(Message.self, from: JSONSerialization.data(withJSONObject: [
            "id": 8, "channel_id": 3, "thread_id": 649, "body": "", "kind": "message", "meta": [:], "created_at": 100,
            "deleted": true, "reply_count": 0, "attachments": [], "attachment_count": 0, "reactions": [], "mentions": []] as [String: Any]))
        XCTAssertTrue(PinKeys.press("post.pin", deleted, model: model))
        XCTAssertEqual(model.notice, "A deleted post can't be pinned")
        try await Task.sleep(for: .milliseconds(100))
        XCTAssertEqual(core.acts.count, 1, "nothing sent for it")
    }

    /// ⇧P pins the selected post and unpins it again; ⌥⇧P pins a side thread's root with its side thread, and says
    /// what to press on a post that isn't one.
    func testTheMacsKeys() async throws {
        let core = PinCore()
        let model = makeModel(core)
        await model.loadPins()
        let m = try message(12)
        XCTAssertFalse(PinKeys.press("post.copy_link", m, model: model), "not one of its keys")
        XCTAssertTrue(PinKeys.press("post.pin", m, model: model))
        XCTAssertEqual(model.pins.kind(of: m), .post)
        XCTAssertTrue(PinKeys.press("post.pin", m, model: model))
        XCTAssertNil(model.pins.kind(of: m), "again: unpinned")
        XCTAssertTrue(PinKeys.press("post.pin_side", m, model: model))
        XCTAssertNil(model.pins.kind(of: m), "not a side thread's root")
        XCTAssertTrue(model.notice?.hasPrefix("Only a side thread's first post pins with it") == true, model.notice ?? "")
        let root = try message(30, side: true)
        XCTAssertTrue(PinKeys.press("post.pin_side", root, model: model))
        XCTAssertEqual(model.pins.kind(of: root), .side)
        let top = try message(31)
        XCTAssertTrue(PinKeys.press("post.pin_side", top, sideRoot: true, model: model), "the root on top of its own side thread")
        XCTAssertEqual(model.pins.kind(of: top), .side)
        try await until("the calls") { core.acts.count == 4 }
        XCTAssertEqual(core.acts.filter { $0.path.hasSuffix("/post_12") }.map(\.method), ["PUT", "DELETE"], "one post's in order")
        XCTAssertEqual(Set(core.acts.filter { $0.method == "PUT" }.map(\.path)),
                       ["/v1/workspaces/ws_1/pins/post_12", "/v1/workspaces/ws_1/pins/post_30", "/v1/workspaces/ws_1/pins/post_31"])
    }

    // MARK: renders (TEST_RUNNER_PINS_RENDER_DIR=<dir>): the real tabs in a window, by day and by night

    private func renderModel() throws -> AppModel {
        let model = AppModel()
        let now = Date().timeIntervalSince1970
        func decode<T: Decodable>(_ type: T.Type, _ json: [String: Any]) throws -> T {
            try API.decoder.decode(T.self, from: JSONSerialization.data(withJSONObject: json))
        }
        let james: [String: Any] = ["id": 9, "handle": "james", "name": "James", "kind": "human"]
        let loupe: [String: Any] = ["id": 4, "handle": "loupe", "name": "Loupe", "kind": "agent"]
        model.me = try decode(Member.self, james)
        model.members = try [james, loupe].map { try decode(Member.self, $0) }
        Directory.shared.learn(members: model.members)
        model.channels = [try decode(Channel.self, ["id": 3, "name": "board-eng", "kind": "channel", "created_at": now - 86400, "unread": 0,
                                                    "last_read": 0, "mentions": 0, "title": "#board-eng"])]
        func post(_ id: Int, _ who: [String: Any], _ body: String, ago: Double, pinned: String? = nil) throws -> Message {
            var m: [String: Any] = ["id": id, "channel_id": 3, "thread_id": 649, "author": who, "body": body, "kind": "message", "meta": [:],
                                    "created_at": now - ago, "deleted": false, "reply_count": 0, "attachments": [], "attachment_count": 0,
                                    "reactions": [], "mentions": []]
            if id == 649 { m["thread_id"] = nil }
            var made = try decode(Message.self, m)
            made.pinned = pinned.flatMap(PinKind.init(rawValue:))
            return made
        }
        let thread = try decode(ForumThread.self, ["id": 649, "channel_id": 3, "title": "UI/UX", "author": james, "created_at": now - 7200,
                                                   "kind": "thread", "last_post_at": now - 60, "reply_count": 3, "unread": 0, "mentions": 0,
                                                   "preview": "", "attachments": [], "attachment_count": 0])
        model.threadCache[649] = ThreadDetail(thread: thread, posts: [
            try post(649, james, "can we add pinned messages and subthreads?", ago: 7200),
            try post(19393, loupe, "Pins are yours alone, like bookmarks: a post, or a side thread's root with its side thread.", ago: 3600, pinned: "post"),
            try post(19404, loupe, "Pinned goes before Board in the sidebar, and it's a tab on the iPhone.", ago: 1800),
            try post(19422, james, "Ship it on Friday.", ago: 60),
        ])
        let items = [Self.pin(19422, at: "2026-10-24T06:58:00Z", text: "Ship it on Friday."),
                     Self.pin(19387, side: true, at: "2026-10-24T06:50:00Z",
                              text: "can we add pinned messages / subthreads? When a message gets pinned it keeps a different colour"),
                     Self.pin(19393, at: "2026-10-24T06:40:00Z", text: "Pins are yours alone, like bookmarks: a post, or a side thread's root."),
                     Self.pin(18966, gone: true)]
        let page = try decoded(Components.Schemas.PagePostPinOut.self, #"{"items": [\#(items.joined(separator: ", "))], "next": null}"#)
        let pins = page.items.compactMap { PostPin($0) }
        model.pins.took(pins, whole: false)
        return model
    }

    private func shoot(_ name: String, _ setUp: (AppModel) -> Void) async throws {
        guard let dir = ProcessInfo.processInfo.environment["PINS_RENDER_DIR"].map({ URL(fileURLWithPath: $0) }) else {
            throw XCTSkip("PINS_RENDER_DIR not set")
        }
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        for (look, style) in [("light", UIUserInterfaceStyle.light), ("dark", .dark)] {
            let model = try renderModel()
            let kept = try XCTUnwrap(UserDefaults(suiteName: "touch-pins"))
            kept.removePersistentDomain(forName: "touch-pins")
            let tiles = TouchTiles(defaults: kept, key: "tiles")
            tiles.connect(model)
            setUp(model)
            let window = UIWindow(windowScene: scene)
            window.windowLevel = .alert + 1
            window.overrideUserInterfaceStyle = style
            window.rootViewController = UIHostingController(rootView: MainTabs().environment(model).environment(tiles))
            window.makeKeyAndVisible()
            try await Task.sleep(for: .seconds(2))
            let image = UIGraphicsImageRenderer(bounds: window.bounds).image { _ in
                window.drawHierarchy(in: window.bounds, afterScreenUpdates: true)
            }
            window.isHidden = true
            let device = UIDevice.current.userInterfaceIdiom == .pad ? "ipad" : "iphone"
            let url = dir.appendingPathComponent("\(device)-pins-\(name)-\(look).png")
            try XCTUnwrap(image.pngData()).write(to: url)
            print("render:", url.path)
        }
    }

    /// The Pinned tab: newest first, a side pin's line saying so, a deleted post's row.
    func testRenderThePinnedList() async throws {
        try await shoot("list") { model in model.tab = .pinned }
    }

    /// A thread with a pinned post: its tint, its edge and its pin.
    func testRenderAThreadWithAPinnedPost() async throws {
        try await shoot("thread") { model in
            model.tab = .board
            model.paths[.board] = [.thread(649)]
        }
    }

    /// pointman://pinned is the list; a thread link with side=1 opens that post's side thread.
    func testTheLinks() throws {
        XCTAssertTrue(PinnedLink.matches(try XCTUnwrap(URL(string: "pointman://pinned"))))
        XCTAssertFalse(PinnedLink.matches(try XCTUnwrap(URL(string: "pointman://thread/649"))))
        XCTAssertEqual(AppModel.route(for: try XCTUnwrap(URL(string: "pointman://thread/649?post=30&side=1"))), .side(649, root: 30))
        XCTAssertEqual(AppModel.route(for: try XCTUnwrap(URL(string: "pointman://thread/649?post=30"))), .thread(649, focus: 30))
    }
}

/// A stand-in core for pins: GET …/pins lists `pins`; PUT answers the pin (or `actStatus`'s refusal); DELETE 204 (or
/// core's own 404). `routes` false: a core before pins, answering each as a route it hasn't got.
private final class PinCore: ClientTransport, @unchecked Sendable {
    struct Sent { let method: String; let path: String; let body: Data }
    private let lock = NSLock()
    private var log: [Sent] = []
    private let pins: [String]
    private let actStatus: Int
    private let routes: Bool
    private let actWait: Double
    /// the PUTs and DELETEs, oldest first
    var acts: [Sent] { lock.withLock { log.filter { $0.method != "GET" } } }

    init(pins: [String] = [], actStatus: Int = 200, routes: Bool = true, actWait: Double = 0) {
        self.pins = pins
        self.actStatus = actStatus
        self.routes = routes
        self.actWait = actWait
    }

    func send(_ request: HTTPRequest, body: HTTPBody?, baseURL: URL, operationID: String) async throws -> (HTTPResponse, HTTPBody?) {
        let data = body == nil ? Data() : try await Data(collecting: body!, upTo: 1 << 20)
        let full = baseURL.path + (request.path ?? "")
        let path = full.split(separator: "?").first.map(String.init) ?? full
        let method = request.method.rawValue
        lock.withLock { log.append(Sent(method: method, path: path, body: data)) }
        let act = method == "PUT" || method == "DELETE"
        if act, actWait > 0, method == "PUT" { try await Task.sleep(for: .seconds(actWait)) }
        let post = path.split(separator: "/").last.flatMap { BoardV1.number(String($0)) } ?? 0
        let side = ((try? JSONSerialization.jsonObject(with: data)) as? [String: Any])?["side"] as? Bool ?? false
        let (status, answer): (Int, String) = switch (method, path) {
        case (_, "/v1/me"): (200, #"{"id": "mem_9", "handle": "james", "name": "James", "kind": "human", "workspaces": [{"id": "ws_1", "slug": "aurelio", "name": "Aurelio", "role": "owner"}]}"#)
        case _ where !routes: (404, #"{"error": {"code": "not_found", "message": "Not Found"}}"#)
        case ("GET", let p) where p.hasSuffix("/pins"): (200, #"{"items": [\#(pins.joined(separator: ", "))], "next": null}"#)
        case ("PUT", _) where actStatus == 200: (200, PostPinsTests.pin(post, side: side))
        case ("PUT", _): (actStatus, #"{"error": {"code": "forbidden", "message": "that post isn't yours to see"}}"#)
        case ("DELETE", _) where actStatus == 404: (404, #"{"error": {"code": "not_found", "message": "no such pin of yours"}}"#)
        case ("DELETE", _): (204, "")
        default: (404, #"{"error": {"code": "not_found", "message": "no such route"}}"#)
        }
        return (HTTPResponse(status: .init(code: status), headerFields: [.contentType: "application/json"]), HTTPBody(Data(answer.utf8)))
    }
}
