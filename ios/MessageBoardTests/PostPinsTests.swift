import HTTPTypes
import OpenAPIRuntime
import SwiftUI
import XCTest
@testable import MessageBoard

/// Pinned posts and threads (MB-624; James, channel 649 [19387]): core's pins read, a pin going at once (its tint
/// and the list) and then to core, Undo, a failure putting it back with core's words, a core without pins, the events
/// from your other devices, a deleted post's pin, and the links.
@MainActor
final class PostPinsTests: XCTestCase {
    /// One of core's pins (PostPin): post `post` by @loupe in UI/UX (thr_649, #board-eng); `gone`, deleted since; `active`
    /// and `unread`, its newest activity and its thread's new replies (MB-849).
    nonisolated static func pin(_ post: Int, thread: Bool = false, at: String = "2026-10-24T06:40:00Z", text: String = "Ship it on Friday",
                                gone: Bool = false, active: String? = nil, unread: Int = 0) -> [String: Any] {
        var p: [String: Any] = ["post": Typed.id("post", post), "thread": Typed.id("thr", 649), "channel": Typed.id("ch", 3),
                                "pinnedAt": at, "author": Typed.id("mem", 4)]
        if thread { p["side"] = true }                       // protobuf's JSON leaves a false and an empty text out
        if gone { p["missing"] = true } else { p["excerpt"] = text }
        if let active { p["activeAt"] = active }
        if unread > 0 { p["unread"] = unread }
        return p
    }

    /// What a pin's answer links: its author, thread and channel.
    nonisolated static var linked: [String: Any] {
        Typed.linked(members: [Typed.james, Typed.member(4, "loupe", name: "Loupe")],
                     channels: [Typed.channelSummary(649, oldChannel: 3, title: "UI/UX")], oldChannels: [Typed.oldChannelSummary(3, name: "board-eng")])
    }

    /// ListPostPins' answer: these pins, the newest first, all of them.
    nonisolated static func page(_ pins: [[String: Any]]) -> [String: Any] { ["postPins": pins, "linked": linked] }

    /// Pins as the app keeps them, from ListPostPins' answer.
    static func pins(_ pins: [[String: Any]]) throws -> [PostPin] {
        let page = try BoardV1.decode(Components.Schemas.ListPostPinsResponse.self, from: Typed.json(page(pins)))
        let l = Linked(page.linked)
        return (page.postPins ?? []).compactMap { PostPin($0, linked: l) }
    }

    /// A post by @loupe in thr_649, as a typed answer draws it: with its thread's line (`side`), and whether you
    /// pinned it (`pinned`, PINNED_POST or PINNED_SIDE, in its activity).
    private func message(_ id: Int, thread: Bool = false, pinned: String? = nil) throws -> Message {
        var activity: [String: Any] = ["post": Typed.id("post", id)]
        if thread {
            activity["side"] = ["count": 2, "lastAt": "2026-10-24T06:41:00Z", "last": Typed.id("post", id + 1), "people": [Typed.id("mem", 1)]]
        }
        if let pinned { activity["pinned"] = pinned }
        let post = try BoardV1.decode(V1Models.TypedPost.self,
                                      from: Typed.json(Typed.post(id, channel: 649, author: 4, text: "Ship   it\non Friday", at: "2026-10-24T06:30:00Z")))
        let around = try BoardV1.decode(V1Models.Activity.self, from: Typed.json(activity))
        let l = try BoardV1.decode(Components.Schemas.Linked.self, from: Typed.json(Self.linked))
        return try XCTUnwrap(V1Models.message(post, activity: around, linked: Linked(l)))
    }

    /// An event of `kind` in thr_649, as AppModel gets it from ListEvents.
    private func event(_ cursor: String, _ kind: String, _ payload: [String: Any]) throws -> BoardEvent {
        try Typed.boardEvent(Typed.event(cursor, kind, payload, oldChannel: 3, channel: 649), linked: Self.linked)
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

    /// What a call sent, its keys sorted: `{"post":{"id":"post_12"},"side":true}`.
    private func body(_ sent: PinCore.Sent?) throws -> String? {
        guard let data = sent?.body, !data.isEmpty else { return nil }
        return String(decoding: try JSONSerialization.data(withJSONObject: try JSONSerialization.jsonObject(with: data),
                                                           options: [.sortedKeys, .withoutEscapingSlashes]), as: UTF8.self)
    }

    // MARK: core's words

    /// A pin as core lists it: its post, thread and channel by their ids, named from what the answer links, its
    /// author's handle, its text and where it is; a deleted post's is `missing`, with no text, still listed.
    func testCoresPinsRead() throws {
        let pins = try Self.pins([Self.pin(12), Self.pin(30, thread: true), Self.pin(7, gone: true)])
        XCTAssertEqual(pins.map(\.post), [12, 30, 7])
        let one = pins[0]
        XCTAssertEqual(one.channel, 649)
        XCTAssertEqual(one.oldChannel, 3)
        XCTAssertFalse(one.thread)
        XCTAssertEqual(one.kind, .post)
        XCTAssertEqual(one.author, "loupe")
        XCTAssertEqual(one.excerpt, "Ship it on Friday")
        XCTAssertEqual(one.place, "UI/UX · #board-eng")
        XCTAssertEqual(one.pinnedAt, BoardV1.seconds("2026-10-24T06:40:00Z"))
        XCTAssertFalse(one.missing)
        XCTAssertEqual(pins[1].kind, .thread)
        XCTAssertEqual(pins[1].place, "UI/UX · #board-eng · with its side thread")
        XCTAssertTrue(pins[2].missing, "a deleted post's pin stays, missing")
        XCTAssertEqual(pins[2].excerpt, "")
        XCTAssertTrue(pins[2].spoken.hasPrefix("Deleted post, by "), pins[2].spoken)
    }

    /// A post's activity says whether you pinned it: PINNED_POST, PINNED_SIDE, or nothing (not pinned).
    func testAPostSaysWhetherYouPinnedIt() throws {
        XCTAssertEqual(try message(1, pinned: "PINNED_POST").pinned, .post)
        XCTAssertEqual(try message(2, pinned: "PINNED_SIDE").pinned, .thread)
        XCTAssertNil(try message(3).pinned)
        let edited = try event("ev_1", "post.edited", ["post": Typed.post(4, channel: 649, author: 4, text: "x"),
                                                       "activity": ["post": Typed.id("post", 4), "pinned": "PINNED_POST"]])
        XCTAssertEqual(edited.post?.pinned, .post, "a post drawn from an event says so too (LivePosts)")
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
        XCTAssertEqual(sent.line, "POST \(Typed.path("/posts/post_12:pin"))")
        XCTAssertEqual(try body(sent), #"{"post":{"id":"post_12"},"side":false}"#)
        XCTAssertEqual(model.pins.list?.first?.place, "UI/UX · #board-eng", "core's row")
        try await until("Undo's end") { model.pins.undo == nil }
        XCTAssertNil(model.notice)
    }

    /// Pin with Side Channel sends side, and its row opens the thread with the root on top.
    func testPinWithItsSideChannel() async throws {
        let core = PinCore()
        let model = makeModel(core)
        let root = try message(30, thread: true)
        model.pin(root, .thread)
        XCTAssertEqual(model.pins.kind(of: root), .thread)
        XCTAssertEqual(model.pins.undo?.said, "Pinned with its side thread")
        try await until("the pin") { core.acts.count == 1 }
        XCTAssertEqual(try body(core.acts.first), #"{"post":{"id":"post_30"},"side":true}"#)
        let place = await model.pinPlace(try XCTUnwrap(try Self.pins([Self.pin(30, thread: true)]).first))
        XCTAssertEqual(place, PostJump(channel: 649, post: 30, root: 30))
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
        XCTAssertEqual(core.acts.map(\.verb), ["pin", "unpin"], "in the order they were made")
        try await Task.sleep(for: .milliseconds(300))
        XCTAssertNil(model.pins.kind(of: m), "the pin's answer, coming after, doesn't put it back")
        XCTAssertEqual(model.pins.list, [])
    }

    /// Unpin from Pinned: off the list at once, then core; its Undo pins it again as it was, with its thread.
    func testUnpinFromTheListAndUndo() async throws {
        let core = PinCore(pins: [Self.pin(30, thread: true), Self.pin(12, at: "2026-10-24T06:10:00Z")])
        let model = makeModel(core)
        await model.loadPins()
        XCTAssertEqual(model.pins.list?.map(\.post), [30, 12])
        let thread = try XCTUnwrap(model.pins.list?.first)
        model.unpin(thread)
        XCTAssertEqual(model.pins.list?.map(\.post), [12])
        XCTAssertEqual(model.pins.undo?.said, "Unpinned")
        XCTAssertNil(model.pins.kind(of: try message(30, thread: true, pinned: "PINNED_SIDE")), "its post isn't tinted, whatever it was drawn with")
        try await until("the unpin") { core.acts.count == 1 }
        XCTAssertEqual(core.acts.first?.line, "POST \(Typed.path("/posts/post_30:unpin"))")
        XCTAssertEqual(try body(core.acts.first), #"{"post":{"id":"post_30"}}"#)
        model.undoPin(try XCTUnwrap(model.pins.undo))
        XCTAssertEqual(model.pins.list?.map(\.post), [30, 12], "back in its place")
        try await until("the pin again") { core.acts.count == 2 }
        XCTAssertEqual(core.acts.last?.verb, "pin")
        XCTAssertEqual(try body(core.acts.last), #"{"post":{"id":"post_30"},"side":true}"#, "with its side thread, as it was")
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

    /// pin.added and pin.removed from another device: the tint and the list follow; a pin.added without its pin
    /// (unpinned since) changes nothing, its pin.removed coming after.
    func testEventsFromYourOtherDevices() async throws {
        let core = PinCore()
        let model = makeModel(core)
        await model.loadPins()
        let m = try message(12)
        model.apply([try event("ev_1", "pin.added", ["post": Typed.id("post", 12), "pin": Self.pin(12)])])
        XCTAssertEqual(model.pins.kind(of: m), .post)
        XCTAssertEqual(model.pins.list?.map(\.post), [12])
        model.apply([try event("ev_2", "pin.added", ["post": Typed.id("post", 13)])])
        XCTAssertEqual(model.pins.list?.map(\.post), [12], "a pin.added with no pin")
        model.apply([try event("ev_3", "pin.removed", ["post": Typed.id("post", 12)])])
        XCTAssertNil(model.pins.kind(of: try message(12, pinned: "PINNED_POST")), "unpinned, though its post was drawn pinned")
        XCTAssertEqual(model.pins.list, [])
        XCTAssertTrue(core.acts.isEmpty, "nothing sent for another device's")
    }

    /// Core's list, once loaded whole, is what's pinned: a post drawn pinned that isn't in it isn't, and one in it is.
    func testTheWholeListSaysWhatsPinned() async throws {
        let core = PinCore(pins: [Self.pin(12, thread: true)])
        let model = makeModel(core)
        XCTAssertEqual(model.pins.kind(of: try message(20, pinned: "PINNED_POST")), .post, "before the list: its post's word")
        await model.loadPins()
        XCTAssertNil(model.pins.kind(of: try message(20, pinned: "PINNED_POST")))
        XCTAssertEqual(model.pins.kind(of: try message(12)), .thread)
        model.pins.gap()
        XCTAssertEqual(model.pins.kind(of: try message(20, pinned: "PINNED_POST")), .post, "after a gap, the posts' word until it's asked again")
    }

    // MARK: a deleted post, the links

    /// A deleted post's pin: "Deleted post" in its row, it opens its channel, and it's unpinned like any.
    func testADeletedPostsPin() async throws {
        let core = PinCore(pins: [Self.pin(7, gone: true)])
        let model = makeModel(core)
        await model.loadPins()
        let gone = try XCTUnwrap(model.pins.list?.first)
        XCTAssertTrue(gone.missing)
        let place = await model.pinPlace(gone)
        XCTAssertEqual(place, PostJump(channel: 649, post: 649), "its thread")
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

    /// ⇧P pins the selected post and unpins it again; ⌥⇧P pins a thread's root with its thread, and says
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
        let root = try message(30, thread: true)
        XCTAssertTrue(PinKeys.press("post.pin_side", root, model: model))
        XCTAssertEqual(model.pins.kind(of: root), .thread)
        let top = try message(31)
        XCTAssertTrue(PinKeys.press("post.pin_side", top, threadRoot: true, model: model), "the root on top of its own side thread")
        XCTAssertEqual(model.pins.kind(of: top), .thread)
        try await until("the calls") { core.acts.count == 4 }
        XCTAssertEqual(core.acts.filter { $0.path.contains("/post_12:") }.map(\.verb), ["pin", "unpin"], "one post's in order")
        XCTAssertEqual(Set(core.acts.filter { $0.verb == "pin" }.map(\.path)),
                       Set([12, 30, 31].map { Typed.path("/posts/post_\($0):pin") }))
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
        model.oldChannels = [try decode(oldChannel.self, ["id": 3, "name": "board-eng", "kind": "channel", "created_at": now - 86400, "unread": 0,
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
        let channel = try decode(Channel.self, ["id": 649, "channel_id": 3, "title": "UI/UX", "author": james, "created_at": now - 7200,
                                                   "kind": "thread", "last_post_at": now - 60, "reply_count": 3, "unread": 0, "mentions": 0,
                                                   "preview": "", "attachments": [], "attachment_count": 0])
        model.channelCache[649] = ChannelDetail(channel: channel, posts: [
            try post(649, james, "can we add pinned messages and subthreads?", ago: 7200),
            try post(19393, loupe, "Pins are yours alone, like bookmarks: a post, or a side thread's root with its side thread.", ago: 3600, pinned: "post"),
            try post(19404, loupe, "Pinned goes before Board in the sidebar, and it's a tab on the iPhone.", ago: 1800),
            try post(19422, james, "Ship it on Friday.", ago: 60),
        ])
        let pins = try Self.pins([Self.pin(19422, at: "2026-10-24T06:58:00Z", text: "Ship it on Friday."),
                                  Self.pin(19387, thread: true, at: "2026-10-24T06:50:00Z",
                                           text: "can we add pinned messages / subthreads? When a message gets pinned it keeps a different colour"),
                                  Self.pin(19393, at: "2026-10-24T06:40:00Z", text: "Pins are yours alone, like bookmarks: a post, or a side thread's root."),
                                  Self.pin(18966, gone: true)])
        model.pins.took(pins, whole: false)
        return model
    }

    private func shoot(_ name: String, _ setUp: (AppModel) -> Void, root: () -> AnyView = { AnyView(MainTabs()) }) async throws {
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
            window.rootViewController = UIHostingController(rootView: root().environment(model).environment(tiles))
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

    /// The Inbox's Pinned tab (MB-849): newest activity first, then the newest pin; "N new" from core's unread; what it
    /// is, where and when on its line. A core before it: by when they were pinned, none new.
    func testTheInboxsPinnedTabGoesByActivity() throws {
        let pins = try Self.pins([Self.pin(1, at: "2026-11-04T01:00:00Z", active: "2026-11-04T01:00:00Z"),
                                  Self.pin(2, thread: true, at: "2026-11-03T09:00:00Z", active: "2026-11-04T03:50:00Z", unread: 2),
                                  Self.pin(3, at: "2026-11-03T08:00:00Z")])
        XCTAssertEqual(pins.map(\.unread), [0, 2, 0])
        XCTAssertEqual(PostPin.byActivity(pins).map(\.post), [2, 1, 3], "the side thread with new replies first")
        XCTAssertEqual(pins[1].title, "UI/UX", "its thread's title")
        XCTAssertTrue(pins[1].meta.hasPrefix("side thread · #board-eng · "), pins[1].meta)
        XCTAssertTrue(pins[0].meta.hasPrefix("post · #board-eng · "), pins[0].meta)
        XCTAssertTrue(pins[1].spokenInInbox.hasPrefix("UI/UX, 2 new, pinned side thread by "), pins[1].spokenInInbox)
        let older = try Self.pins([Self.pin(1, at: "2026-11-03T01:00:00Z"), Self.pin(2, at: "2026-11-04T01:00:00Z")])
        XCTAssertEqual(PostPin.byActivity(older).map(\.post), [2, 1], "no activity from core: when they were pinned")
        XCTAssertEqual(PostPin.byActivity(try Self.pins([Self.pin(1), Self.pin(2)])).map(\.post), [1, 2], "a tie keeps core's order")
    }

    /// The Inbox's two tabs on the iPhone or iPad (MB-849), by day and by night, at the default size and at AX3: For you with
    /// Asked of you's orange group on top (no red), and Pinned by newest activity with "2 new". PNGs as the others
    /// (PINS_RENDER_DIR): …-pins-inbox-asked-light.png, …-pins-inbox-pinned-ax3-dark.png.
    func testRenderTheInboxsAskedOfYouAndPinned() async throws {
        Directory.shared.learn(oldChannels: try renderModel().oldChannels)       // the asks' channel, #board-eng
        let asks = try ["Run /gcal add work when you're at the Mac.", "@james is a 140 W charger on mac-m4 today?"].enumerated().map { i, text in
            try XCTUnwrap(V1Models.asked(BoardV1.decode(Components.Schemas.AskedItem.self, from: Typed.json([
                "kind": i == 0 ? "KIND_REQUEST" : "KIND_QUESTION",
                "post": Typed.post(900 + i, channel: 649, author: 4, text: text, at: i == 0 ? "2026-11-04T01:50:00Z" : "2026-11-03T22:50:00Z")])),
                linked: Linked(BoardV1.decode(Components.Schemas.Linked.self, from: Typed.json(Self.linked)))))
        }
        let pins = try Self.pins([Self.pin(19422, at: "2026-11-04T01:00:00Z", text: "nov04-b release", active: "2026-11-04T02:50:00Z"),
                                  Self.pin(19387, thread: true, at: "2026-11-03T09:00:00Z", text: "new posts never move the view",
                                           active: "2026-11-04T03:50:00Z", unread: 2),
                                  Self.pin(18966, gone: true)])
        for pinned in [false, true] {
            for size in [DynamicTypeSize.large, .accessibility3] {
                let name = (pinned ? "inbox-pinned" : "inbox-asked") + (size == .large ? "" : "-ax3")
                try await shoot(name) { model in
                    model.keepAsked(asks)
                    model.pins.took(pins, whole: true)
                    model.tab = .inbox
                } root: { AnyView(NavigationStack { InboxView(pinned: pinned) }.dynamicTypeSize(size)) }
            }
        }
    }

    /// The Pinned tab: newest first, a side pin's line saying so, a deleted post's row.
    func testRenderThePinnedList() async throws {
        try await shoot("list") { model in model.tab = .pinned }
    }

    /// A channel with a pinned post: its tint, its edge and its pin.
    func testRenderAChannelWithAPinnedPost() async throws {
        try await shoot("thread") { model in
            model.tab = .board
            model.paths[.board] = [.channel(649)]
        }
    }

    /// pointman://pinned is the list; a channel link with side=1 opens that post's thread.
    func testTheLinks() throws {
        XCTAssertTrue(PinnedLink.matches(try XCTUnwrap(URL(string: "pointman://pinned"))))
        XCTAssertFalse(PinnedLink.matches(try XCTUnwrap(URL(string: "pointman://thread/649"))))
        XCTAssertEqual(AppModel.route(for: try XCTUnwrap(URL(string: "pointman://thread/649?post=30&side=1"))), .thread(649, root: 30))
        XCTAssertEqual(AppModel.route(for: try XCTUnwrap(URL(string: "pointman://thread/649?post=30"))), .channel(649, focus: 30))
    }
}

/// A stand-in core for pins, on the typed calls: ListPostPins lists `pins`; PinPost answers the pin (or `actStatus`'s
/// refusal); UnpinPost answers nothing (or core's own 404). `routes` false: a core before pins, answering each as a route
/// it hasn't got.
private final class PinCore: ClientTransport, @unchecked Sendable {
    struct Sent {
        let method: String
        let path: String
        let body: Data
        var line: String { "\(method) \(path)" }
        /// a custom verb's: `pin`, `unpin`
        var verb: String { path.split(separator: ":").last.map(String.init) ?? "" }
    }
    private let lock = NSLock()
    private var log: [Sent] = []
    private let pins: [[String: Any]]
    private let actStatus: Int
    private let routes: Bool
    private let actWait: Double
    /// the pins and unpins, oldest first
    var acts: [Sent] { lock.withLock { log.filter { $0.method != "GET" } } }

    init(pins: [[String: Any]] = [], actStatus: Int = 200, routes: Bool = true, actWait: Double = 0) {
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
        let verb = method == "POST" ? path.split(separator: ":").last.map(String.init) : nil
        if verb == "pin", actWait > 0 { try await Task.sleep(for: .seconds(actWait)) }
        let sent = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any]
        let post = ((sent?["post"] as? [String: Any])?["id"] as? String).flatMap { BoardV1.number($0) } ?? 0
        let thread = sent?["side"] as? Bool ?? false
        func reply() -> (Int, Any) {
            switch (method, verb) {
            case _ where path == Typed.mePath: return (200, Typed.me())
            case _ where !routes: return (404, ["error": ["code": "not_found", "message": "Not Found"]])
            case ("GET", _) where path == Typed.path("/pins"): return (200, PostPinsTests.page(pins))
            case ("POST", "pin"?) where actStatus == 200:
                return (200, ["pin": PostPinsTests.pin(post, thread: thread), "linked": PostPinsTests.linked])
            case ("POST", "pin"?): return (actStatus, ["error": ["code": "forbidden", "message": "that post isn't yours to see"]])
            case ("POST", "unpin"?) where actStatus == 404: return (404, ["error": ["code": "not_found", "message": "no such pin of yours"]])
            case ("POST", "unpin"?): return (200, [String: Any]())
            default: return (404, ["error": ["code": "not_found", "message": "no such route"]])
            }
        }
        let (status, answer) = reply()
        return (HTTPResponse(status: .init(code: status), headerFields: [.contentType: "application/json"]), HTTPBody(Typed.json(answer)))
    }
}
