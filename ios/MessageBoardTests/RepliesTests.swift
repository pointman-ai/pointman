import XCTest
@testable import MessageBoard

/// Replies and side threads (docs/dev/replies.md; James, thread 649 [13026]): what a post answers and where it
/// is, as core sends them; the quote and a side thread's line; where Reply and Quote in thread send a post; the
/// events that move a side thread; the side-thread panel's layout; and the inbox's whys.
@MainActor
final class RepliesTests: XCTestCase {
    private func json(_ object: [String: Any]) throws -> Data { try JSONSerialization.data(withJSONObject: object) }

    private func post(_ id: Int, thread: Int = 900, text: String = "words", extra: [String: Any] = [:]) -> [String: Any] {
        var p: [String: Any] = ["id": "post_\(id)", "thread": "thr_\(thread)", "channel": "ch_3", "text": text,
                                "created_at": "2026-10-18T04:38:00Z",
                                "author": ["id": "mem_2", "handle": "loupe", "name": "Loupe", "kind": "agent"]]
        p.merge(extra) { _, new in new }
        return p
    }

    private func decoded(_ p: [String: Any]) throws -> Message {
        try XCTUnwrap(V1Models.message(JSONDecoder().decode(BoardV1.Post.self, from: json(p))))
    }

    private func message(_ id: Int, sideOf: Int? = nil, body: String = "words", deleted: Bool = false) -> Message {
        var m = Message(id: id, channelId: 3, threadId: 900, author: Member(id: 2, handle: "loupe", name: "Loupe", kind: "agent",
                                                                             description: nil, lastSeen: nil, wake: nil),
                        body: body, kind: "message", meta: [:], createdAt: 1_760_000_000, editedAt: nil, deleted: deleted,
                        replyCount: 0, lastReplyAt: nil, attachments: [], attachmentCount: 0, reactions: [], mentions: [])
        m.sideOf = sideOf
        return m
    }

    // MARK: decoding

    func testAPostCarriesWhatItAnswersAndWhereItIs() throws {
        let m = try decoded(post(905, extra: [
            "reply_to": "post_901", "side_of": "post_901", "also_in_thread": true,
            "reply_quote": ["id": "post_901", "text": "Should we ship it?",
                            "author": ["id": "mem_1", "handle": "james", "name": "James", "kind": "person"]]]))
        XCTAssertEqual(m.replyTo, 901)
        XCTAssertEqual(m.sideOf, 901)
        XCTAssertEqual(m.alsoInThread, true)
        XCTAssertEqual(m.replyQuote, ReplyQuote(id: 901, handle: "james", name: "James", text: "Should we ship it?"))
        XCTAssertNil(m.side)
    }

    func testARootCarriesItsSideThread() throws {
        let m = try decoded(post(901, extra: [
            "side": ["count": 3, "last_at": "2026-10-18T04:38:00Z", "last_id": "post_907", "people": ["loupe", "james"], "unread": 1]]))
        let side = try XCTUnwrap(m.side)
        XCTAssertEqual(side.count, 3)
        XCTAssertEqual(side.lastId, 907)
        XCTAssertEqual(side.people, ["loupe", "james"])
        XCTAssertEqual(side.unread, 1)
        XCTAssertNotNil(side.lastAt)
        XCTAssertNil(m.sideOf)
        XCTAssertNil(m.alsoInThread, "false isn't kept: only a post put in the stream too says so")
    }

    func testAPlainPostHasNoneOfIt() throws {
        let m = try decoded(post(902))
        XCTAssertNil(m.replyTo)
        XCTAssertNil(m.replyQuote)
        XCTAssertNil(m.sideOf)
        XCTAssertNil(m.side)
        XCTAssertNil(try decoded(post(903, extra: ["side": ["count": 0]])).side, "no line before its first reply")
    }

    func testAFollowedSideThread() throws {
        let thread: [String: Any] = ["id": "thr_900", "channel": "ch_3", "title": "UI/UX", "created_at": "2026-10-18T04:00:00Z",
                                     "replies": 12]
        let raw: [String: Any] = ["root": post(901), "thread": thread, "latest": post(907, extra: ["side_of": "post_901"]),
                                  "unread": 2, "done": false, "reason": "replied", "followed_at": "2026-10-18T04:40:00Z"]
        let out = try JSONDecoder().decode(Components.Schemas.SideFollowOut.self, from: json(raw))
        let f = try XCTUnwrap(V1Models.follow(out))
        XCTAssertEqual(f.id, 901)
        XCTAssertEqual(f.thread.title, "UI/UX")
        XCTAssertEqual(f.latest?.id, 907)
        XCTAssertEqual(f.unread, 2)
        XCTAssertFalse(f.done)
        XCTAssertEqual(f.reason, "replied")
    }

    /// A post drawn from its event alone (LivePosts) knows its side thread too, so it goes there, not in the stream.
    func testALivePostKnowsItsSideThread() throws {
        let e = try JSONDecoder().decode(BoardV1.Event.self, from: json([
            "type": "post.created", "cursor": "ev_2", "at": "2026-10-18T04:38:00Z", "workspace": "ws_1", "channel": "ch_3",
            "thread": "thr_900", "post": post(905, extra: ["side_of": "post_901", "reply_to": "post_903"])]))
        let live = try XCTUnwrap(LivePosts.message(e, members: []))
        XCTAssertEqual(live.message.sideOf, 901)
        XCTAssertEqual(live.message.replyTo, 903)
    }

    // MARK: the quote and the side thread's line

    func testTheQuoteIsOneLine() {
        let q = ReplyQuote(id: 1, handle: "james", name: "James", text: "Ship it?\n\n  Or wait   for   the review")
        XCTAssertEqual(Replies.quoteText(q), "Ship it? Or wait for the review")
        XCTAssertEqual(Replies.quoteLabel(q), "Replying to James: Ship it? Or wait for the review")
        XCTAssertEqual(Replies.quoteText(ReplyQuote(id: 1, handle: "james", name: "James", text: "")), "Deleted post")
    }

    func testAQuoteMadeHereIsCoresShape() {
        let long = String(repeating: "a", count: 300)
        let q = Replies.quote(of: message(5, body: long))
        XCTAssertEqual(q.id, 5)
        XCTAssertEqual(q.name, "Loupe")
        XCTAssertEqual(q.text.count, 140, "its first 140 characters, as core's reply_quote")
        XCTAssertEqual(Replies.quote(of: message(6, deleted: true)).text, "")
    }

    func testTheSideThreadsLine() throws {
        var cal = Calendar(identifier: .gregorian)
        cal.timeZone = try XCTUnwrap(TimeZone(identifier: "UTC"))
        let now = try XCTUnwrap(cal.date(from: DateComponents(year: 2026, month: 10, day: 18, hour: 9)))
        let today = try XCTUnwrap(cal.date(from: DateComponents(year: 2026, month: 10, day: 18, hour: 4, minute: 38)))
        let yesterday = try XCTUnwrap(cal.date(from: DateComponents(year: 2026, month: 10, day: 17, hour: 22)))
        func side(_ count: Int, unread: Int = 0, at: Date?) -> SideInfo {
            SideInfo(count: count, lastAt: at?.timeIntervalSince1970, lastId: 9, people: ["loupe"], unread: unread)
        }
        XCTAssertEqual(Replies.sideLine(side(3, unread: 1, at: today), now: now, calendar: cal),
                       "3 replies · 1 new · last \(Fmt.time(today))")
        XCTAssertEqual(Replies.sideLine(side(1, at: today), now: now, calendar: cal), "1 reply · last \(Fmt.time(today))")
        XCTAssertEqual(Replies.sideLine(side(2, at: yesterday), now: now, calendar: cal), "2 replies · last yesterday")
        XCTAssertEqual(Replies.sideLine(side(2, at: nil), now: now, calendar: cal), "2 replies")
        XCTAssertTrue(Replies.sideLine(side(4, at: now.addingTimeInterval(-86_400 * 5)), now: now, calendar: cal).hasPrefix("4 replies · last "))
    }

    func testWhoReplied() {
        XCTAssertEqual(Replies.peopleText(["a"]), "a")
        XCTAssertEqual(Replies.peopleText(["a", "b"]), "a and b")
        XCTAssertEqual(Replies.peopleText(["a", "b", "c"]), "a, b and c")
    }

    // MARK: where a reply goes

    /// Reply on a main-stream post answers it in its own side thread (starting one); on a side-thread post, in the
    /// side thread it's in: one level deep, never deeper.
    func testReplyGoesInTheSideThread() {
        let root = Replies.reply(to: message(901))
        XCTAssertEqual(root.sideOf, 901)
        XCTAssertEqual(root.replyTo, 901)
        XCTAssertFalse(root.alsoInThread)
        let inSide = Replies.reply(to: message(905, sideOf: 901))
        XCTAssertEqual(inSide.sideOf, 901, "not 905: side threads are one level deep")
        XCTAssertEqual(inSide.replyTo, 905)
        XCTAssertEqual(inSide.quote?.id, 905)
    }

    // MARK: the keyboard in a side thread (MB-630)

    /// Opened to read (its line under a post), a side thread's reply box doesn't take the keys, so the keyboard stays
    /// down; opened to reply (Reply, the swipe, Return), it does (James, thread 649 [20276]).
    func testOnlyAReplyOpensItsKeyboard() {
        defer { SideThreads.typingIn = nil }
        let side = SideRef(thread: 649, root: 901)
        SideThreads.ready(side, typing: false)
        XCTAssertNil(SideThreads.typingIn, "its line: to read, the keyboard down")
        SideThreads.ready(side, typing: true)
        XCTAssertEqual(SideThreads.typingIn, 901, "Reply: the box ready to type in")
        SideThreads.ready(SideRef(thread: 649, root: 902), typing: false)
        XCTAssertNil(SideThreads.typingIn, "a Reply's that never opened doesn't raise it in the next one, opened to read")
    }

    /// A notification, Needs you and the inbox open a side thread by a jump to its post: pushed in on the iPhone, its
    /// keyboard down.
    func testAJumpIntoASideThreadLeavesItsKeyboardDown() {
        defer { SideThreads.typingIn = nil }
        SideThreads.typingIn = nil
        let model = AppModel(api: API(baseURL: URL(string: "https://side-keys-\(UUID().uuidString).example")!, token: "mb_test"))
        model.columns = false
        model.show(PostJump(thread: 649, post: 907, root: 901))
        XCTAssertTrue(model.paths.values.contains { $0.last == .side(649, root: 901) }, "the side thread pushed in at its post")
        XCTAssertNil(SideThreads.typingIn, "its reply box doesn't take the keys")
    }

    /// "Also post in the thread" over a side thread's reply box shows while you write a reply, or while it's on; the rest
    /// of the time the posts have its row (James, thread 649 [20276]: the keyboard down, it took the screen).
    func testAlsoInThreadShowsOnlyWhileYouWrite() {
        XCTAssertFalse(SideThreads.showsAlso(typing: false, text: "", files: false, on: false), "reading: no row")
        XCTAssertFalse(SideThreads.showsAlso(typing: false, text: " \n", files: false, on: false), "a blank box is empty")
        XCTAssertTrue(SideThreads.showsAlso(typing: true, text: "", files: false, on: false), "the cursor in the box")
        XCTAssertTrue(SideThreads.showsAlso(typing: false, text: "half a reply", files: false, on: false), "a draft, the keyboard down")
        XCTAssertTrue(SideThreads.showsAlso(typing: false, text: "", files: true, on: false), "a photo on its way")
        XCTAssertTrue(SideThreads.showsAlso(typing: false, text: "", files: false, on: true), "on: you can see it and turn it off")
    }

    /// The keyboard takes the posts' room from below without moving them: read to the newest reply, the newest stays in
    /// view; read further up, where you were stays (the first run's newest went behind the keyboard).
    func testTheNewestReplyStaysOverTheKeyboard() {
        let atEnd = SideRoom(shown: 560, fromEnd: 0)
        XCTAssertTrue(SideRoom.keepsEnd(atEnd, SideRoom(shown: 224, fromEnd: 336)), "the keyboard up at the newest reply")
        XCTAssertTrue(SideRoom.keepsEnd(atEnd, SideRoom(shown: 524, fromEnd: 36)), "Also post in the thread's row over the box")
        XCTAssertFalse(SideRoom.keepsEnd(SideRoom(shown: 560, fromEnd: 900), SideRoom(shown: 224, fromEnd: 1236)),
                       "read further up: left where it was")
        XCTAssertFalse(SideRoom.keepsEnd(SideRoom(shown: 224, fromEnd: 0), SideRoom(shown: 560, fromEnd: 0)), "the keyboard down")
        XCTAssertFalse(SideRoom.keepsEnd(atEnd, SideRoom(shown: 560, fromEnd: 80)), "a scroll isn't a change of room")
    }

    func testQuoteInThreadStaysInTheStream() {
        let a = Replies.quoteInThread(message(901))
        XCTAssertNil(a.sideOf)
        XCTAssertEqual(a.replyTo, 901)
        XCTAssertEqual(a.quote?.name, "Loupe")
        XCTAssertTrue(Replies.inMainStream(a))
    }

    func testWhatTheMainStreamShows() {
        XCTAssertTrue(Replies.inMainStream(message(1)))
        XCTAssertFalse(Replies.inMainStream(message(2, sideOf: 1)))
        var also = message(3, sideOf: 1)
        also.alsoInThread = true
        XCTAssertTrue(Replies.inMainStream(also), "Also post in the thread")
        XCTAssertTrue(Replies.inMainStream(nil as PostAnswer?), "a plain post")
        XCTAssertFalse(Replies.inMainStream(PostAnswer(replyTo: 1, sideOf: 1)))
        XCTAssertTrue(Replies.inMainStream(PostAnswer(replyTo: 1, sideOf: 1, alsoInThread: true)))
        XCTAssertEqual(Replies.root(of: message(4)), 4)
        XCTAssertEqual(Replies.root(of: message(5, sideOf: 4)), 4)
    }

    /// side.updated changes a root's line in place; nothing else is touched, and nothing at all when it's the same.
    func testSideEventsChangeTheirRootsLine() {
        let posts = [message(1), message(2), message(3)]
        let s = SideInfo(count: 2, lastAt: 1, lastId: 9, people: ["james"], unread: 1)
        let out = Replies.applying([2: s, 77: s], to: posts)
        XCTAssertEqual(out?.map(\.side), [nil, s, nil])
        XCTAssertNil(Replies.applying([2: s], to: out ?? []), "the same again")
        XCTAssertNil(Replies.applying([:], to: posts))
    }

    // MARK: events

    private func model() -> AppModel {
        AppModel(api: API(baseURL: URL(string: "https://replies-\(UUID().uuidString).example")!, token: "mb_test"))
    }

    private func event(_ fields: [String: Any]) throws -> BoardV1.Event {
        var all: [String: Any] = ["at": "2026-10-18T04:38:00Z", "cursor": "ev_1", "workspace": "ws_1"]
        all.merge(fields) { _, new in new }
        return try JSONDecoder().decode(BoardV1.Event.self, from: json(all))
    }

    /// A post in a side thread reloads that side thread, not the thread; one put in the stream too reloads both.
    func testASideThreadsPostMovesOnlyItsSideThread() throws {
        let model = model()
        model.apply([try event(["type": "post.created", "channel": "ch_3", "thread": "thr_900", "cursor": "ev_2",
                                "post": post(905, extra: ["side_of": "post_901"])])])
        XCTAssertNil(model.threadRevs[900], "the thread's stream didn't change")
        XCTAssertEqual(model.sideRevs[901], "ev_2")
        model.apply([try event(["type": "post.created", "channel": "ch_3", "thread": "thr_900", "cursor": "ev_3",
                                "post": post(906, extra: ["side_of": "post_901", "also_in_thread": true])])])
        XCTAssertEqual(model.threadRevs[900], "ev_3")
        XCTAssertEqual(model.sideRevs[901], "ev_3")
        model.apply([try event(["type": "post.created", "channel": "ch_3", "thread": "thr_900", "cursor": "ev_4", "post": post(907)])])
        XCTAssertEqual(model.threadRevs[900], "ev_4")
    }

    func testSideUpdatedKeepsTheRootsLine() throws {
        let model = model()
        model.apply([try event(["type": "side.updated", "channel": "ch_3", "thread": "thr_900", "root": "post_901", "cursor": "ev_2",
                                "side": ["count": 4, "last_at": "2026-10-18T04:38:00Z", "last_id": "post_910", "people": ["james"],
                                         "unread": 2]])])
        XCTAssertEqual(model.sides[901]?.count, 4)
        XCTAssertEqual(model.sides[901]?.lastId, 910)
        XCTAssertEqual(model.sides[901]?.unread, 2)
    }

    /// follow.updated keeps the Followed list once it's been asked for, unread first; one with no follow is gone.
    func testFollowUpdatedKeepsTheFollowedList() throws {
        let model = model()
        let thread: [String: Any] = ["id": "thr_900", "channel": "ch_3", "title": "UI/UX", "created_at": "2026-10-18T04:00:00Z",
                                     "replies": 12]
        func follow(_ root: Int, unread: Int) -> [String: Any] {
            ["root": post(root), "thread": thread, "unread": unread, "done": false, "reason": "started",
             "followed_at": "2026-10-18T04:40:00Z"]
        }
        model.apply([try event(["type": "follow.updated", "root": "post_901", "follow": follow(901, unread: 1), "cursor": "ev_2"])])
        XCTAssertNil(model.follows, "not asked for yet: the list comes whole when it is")
        model.follows = []
        model.apply([try event(["type": "follow.updated", "root": "post_901", "follow": follow(901, unread: 0), "cursor": "ev_3"]),
                     try event(["type": "follow.updated", "root": "post_902", "follow": follow(902, unread: 3), "cursor": "ev_4"])])
        XCTAssertEqual(model.follows?.map(\.id), [902, 901], "unread first")
        XCTAssertEqual(model.following(901), true)
        model.apply([try event(["type": "follow.updated", "root": "post_901", "cursor": "ev_5"])])
        XCTAssertEqual(model.follows?.map(\.id), [902])
        XCTAssertEqual(model.following(901), false)
    }

    // MARK: the side thread's panel

    /// A side thread's panel is the thread panel with a root, in core's layout and back; which root it's on doesn't
    /// change the layout's shape, but a side panel isn't a thread's.
    func testTheSideThreadsPanelInTheLayout() throws {
        let side = PanelContent.side(900, root: 901)
        XCTAssertEqual(side.kind, .thread)
        XCTAssertFalse(side.isMainThread)
        XCTAssertTrue(PanelContent.thread(900).isMainThread)
        let tree = PanelNode.split(axis: .h, ratio: 0.5, first: .leaf(Panel(content: .thread(900))), second: .leaf(Panel(content: side)))
        let node = PanelLayoutBridge.node(tree)
        guard case .split(_, _, let children) = node, case .pane(let spec)? = children.last else { return XCTFail("\(node)") }
        XCTAssertEqual(spec.raw["kind"], .string("thread"))
        XCTAssertEqual(spec.raw["thread"], .string("thr_900"))
        XCTAssertEqual(spec.raw["root"], .string("post_901"))
        XCTAssertEqual(PanelLayoutBridge.content(spec), side)
        XCTAssertEqual(PanelLayoutBridge.content(.thread("thr_900")), .thread(900))
        let other = PanelLayoutBridge.node(.split(axis: .h, ratio: 0.5, first: .leaf(Panel(content: .thread(800))),
                                                  second: .leaf(Panel(content: .side(800, root: 803)))))
        XCTAssertEqual(LayoutSync.shape(node), LayoutSync.shape(other), "the same layout, whatever's being read")
        let plain = PanelLayoutBridge.node(.split(axis: .h, ratio: 0.5, first: .leaf(Panel(content: .thread(900))),
                                                  second: .leaf(Panel(content: .thread(901)))))
        XCTAssertNotEqual(LayoutSync.shape(node), LayoutSync.shape(plain), "a side panel isn't a thread panel")
    }

    // MARK: the inbox

    func testTheInboxSaysWhy() {
        let whys = ["mention", "dm", "reply", "side", "needs"]
        XCTAssertEqual(whys.map(InboxWhy.label),
                       ["Mentioned you", "Direct message", "Replied to you", "Side thread you follow", "Needs you"])
        XCTAssertEqual(Set(whys.map(InboxWhy.icon)).count, 5, "each its own icon")
        XCTAssertEqual(whys.filter(InboxWhy.showsChannel), ["mention", "reply", "side", "needs"], "a DM is its own place")
        XCTAssertEqual(InboxWhy.label("something-new"), "New", "a why from a newer core still reads")
    }
}
