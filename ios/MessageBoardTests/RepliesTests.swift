import XCTest
@testable import MessageBoard

/// Replies and threads (docs/dev/replies.md; James, channel 649 [13026]): what a post answers and where it
/// is, as core sends them; the quote and a thread's line; where Reply and Quote in channel send a post; the
/// events that move a thread; the thread panel's layout; and the inbox's whys.
@MainActor
final class RepliesTests: XCTestCase {
    private func json(_ object: [String: Any]) throws -> Data { try JSONSerialization.data(withJSONObject: object) }

    /// A typed post as core's typed /v1 sends it, with what's around it and what it links, as the apps draw it.
    private func decoded(_ p: [String: Any], activity: [String: Any]? = nil,
                         linked: [String: Any] = Typed.linked()) throws -> Message {
        let post = try BoardV1.decode(V1Models.TypedPost.self, from: json(p))
        let around = try activity.map { try BoardV1.decode(V1Models.Activity.self, from: json($0)) }
        let l = try BoardV1.decode(Components.Schemas.Linked.self, from: json(linked))
        return try XCTUnwrap(V1Models.message(post, activity: around, linked: Linked(l)))
    }

    private func message(_ id: Int, inThread: Int? = nil, body: String = "words", deleted: Bool = false) -> Message {
        var m = Message(id: id, oldChannelId: 3, channelId: 900, author: Member(id: 2, handle: "loupe", name: "Loupe", kind: "agent",
                                                                             description: nil, lastSeen: nil, wake: nil),
                        body: body, kind: "message", meta: [:], createdAt: 1_760_000_000, editedAt: nil, deleted: deleted,
                        replyCount: 0, lastReplyAt: nil, attachments: [], attachmentCount: 0, reactions: [], mentions: [])
        m.inThread = inThread
        return m
    }

    // MARK: decoding

    func testAPostCarriesWhatItAnswersAndWhereItIs() throws {
        let m = try decoded(Typed.post(905, extra: [
            "replyTo": Typed.id("post", 901), "sideOf": Typed.id("post", 901), "alsoInThread": true]),
            linked: Typed.linked(posts: [Typed.postSummary(901, author: 1, preview: "Should we ship it?")]))
        XCTAssertEqual(m.replyTo, 901)
        XCTAssertEqual(m.inThread, 901)
        XCTAssertEqual(m.alsoInChannel, true)
        XCTAssertEqual(m.replyQuote, ReplyQuote(id: 901, handle: "james", name: "James", text: "Should we ship it?"))
        XCTAssertNil(m.thread)
    }

    func testARootCarriesItsSideChannel() throws {
        let m = try decoded(Typed.post(901), activity: [
            "post": Typed.id("post", 901),
            "side": ["count": 3, "lastAt": "2026-10-18T04:38:00Z", "last": Typed.id("post", 907),
                     "people": [Typed.id("mem", 2), Typed.id("mem", 1)], "unread": 1]])
        let thread = try XCTUnwrap(m.thread)
        XCTAssertEqual(thread.count, 3)
        XCTAssertEqual(thread.lastId, 907)
        XCTAssertEqual(thread.people, ["loupe", "james"])
        XCTAssertEqual(thread.unread, 1)
        XCTAssertNotNil(thread.lastAt)
        XCTAssertNil(m.inThread)
        XCTAssertNil(m.alsoInChannel, "false isn't kept: only a post put in the stream too says so")
    }

    func testAPlainPostHasNoneOfIt() throws {
        let m = try decoded(Typed.post(902))
        XCTAssertNil(m.replyTo)
        XCTAssertNil(m.replyQuote)
        XCTAssertNil(m.inThread)
        XCTAssertNil(m.thread)
        XCTAssertNil(try decoded(Typed.post(903), activity: ["post": Typed.id("post", 903), "side": ["count": 0]]).thread,
                     "no line before its first reply")
    }

    func testAFollowedSideChannel() throws {
        let raw: [String: Any] = ["post": Typed.id("post", 901), "thread": Typed.id("thr", 900), "latest": Typed.id("post", 907),
                                  "unread": 2, "done": false, "reason": "REASON_REPLIED", "followedAt": "2026-10-18T04:40:00Z"]
        let linked = try BoardV1.decode(Components.Schemas.Linked.self, from: json(Typed.linked(
            posts: [Typed.postSummary(901), Typed.postSummary(907, preview: "and then")])))
        let out = try BoardV1.decode(Components.Schemas.Follow.self, from: json(raw))
        let f = try XCTUnwrap(V1Models.follow(out, linked: Linked(linked)))
        XCTAssertEqual(f.id, 901)
        XCTAssertEqual(f.channel.title, "UI/UX")
        XCTAssertEqual(f.latest?.id, 907)
        XCTAssertEqual(f.latest?.body, "and then")
        XCTAssertEqual(f.unread, 2)
        XCTAssertFalse(f.done)
        XCTAssertEqual(f.reason, "replied")
    }

    /// A post drawn from its event alone (LivePosts) knows its thread too, so it goes there, not in the stream.
    func testALivePostKnowsItsSideChannel() throws {
        let e = try Typed.boardEvent(Typed.event("ev_2", "post.created", ["post": Typed.post(905, extra: [
            "sideOf": Typed.id("post", 901), "replyTo": Typed.id("post", 903)])], oldChannel: 3, channel: 900))
        let live = try XCTUnwrap(LivePosts.message(e))
        XCTAssertEqual(live.message.inThread, 901)
        XCTAssertEqual(live.message.replyTo, 903)
    }

    // MARK: the quote and the thread's line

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

    func testTheSideChannelsLine() throws {
        var cal = Calendar(identifier: .gregorian)
        cal.timeZone = try XCTUnwrap(TimeZone(identifier: "UTC"))
        let now = try XCTUnwrap(cal.date(from: DateComponents(year: 2026, month: 10, day: 18, hour: 9)))
        let today = try XCTUnwrap(cal.date(from: DateComponents(year: 2026, month: 10, day: 18, hour: 4, minute: 38)))
        let yesterday = try XCTUnwrap(cal.date(from: DateComponents(year: 2026, month: 10, day: 17, hour: 22)))
        func thread(_ count: Int, unread: Int = 0, at: Date?) -> ThreadInfo {
            ThreadInfo(count: count, lastAt: at?.timeIntervalSince1970, lastId: 9, people: ["loupe"], unread: unread)
        }
        XCTAssertEqual(Replies.threadLine(thread(3, unread: 1, at: today), now: now, calendar: cal),
                       "3 replies · 1 new · last \(Fmt.time(today))")
        XCTAssertEqual(Replies.threadLine(thread(1, at: today), now: now, calendar: cal), "1 reply · last \(Fmt.time(today))")
        XCTAssertEqual(Replies.threadLine(thread(2, at: yesterday), now: now, calendar: cal), "2 replies · last yesterday")
        XCTAssertEqual(Replies.threadLine(thread(2, at: nil), now: now, calendar: cal), "2 replies")
        XCTAssertTrue(Replies.threadLine(thread(4, at: now.addingTimeInterval(-86_400 * 5)), now: now, calendar: cal).hasPrefix("4 replies · last "))
    }

    func testWhoReplied() {
        XCTAssertEqual(Replies.peopleText(["a"]), "a")
        XCTAssertEqual(Replies.peopleText(["a", "b"]), "a and b")
        XCTAssertEqual(Replies.peopleText(["a", "b", "c"]), "a, b and c")
    }

    // MARK: where a reply goes

    /// Reply on a main-stream post answers it in its own thread (starting one); on a thread post, in the
    /// thread it's in: one level deep, never deeper.
    func testReplyGoesInTheSideChannel() {
        let root = Replies.reply(to: message(901))
        XCTAssertEqual(root.inThread, 901)
        XCTAssertEqual(root.replyTo, 901)
        XCTAssertFalse(root.alsoInChannel)
        let inSide = Replies.reply(to: message(905, inThread: 901))
        XCTAssertEqual(inSide.inThread, 901, "not 905: side threads are one level deep")
        XCTAssertEqual(inSide.replyTo, 905)
        XCTAssertEqual(inSide.quote?.id, 905)
    }

    // MARK: the keyboard in a thread (MB-630)

    /// Opened to read (its line under a post), a thread's reply box doesn't take the keys, so the keyboard stays
    /// down; opened to reply (Reply, the swipe, Return), it does (James, channel 649 [20276]).
    func testOnlyAReplyOpensItsKeyboard() {
        defer { Threads.typingIn = nil }
        let thread = ThreadRef(channel: 649, root: 901)
        Threads.ready(thread, typing: false)
        XCTAssertNil(Threads.typingIn, "its line: to read, the keyboard down")
        Threads.ready(thread, typing: true)
        XCTAssertEqual(Threads.typingIn, 901, "Reply: the box ready to type in")
        Threads.ready(ThreadRef(channel: 649, root: 902), typing: false)
        XCTAssertNil(Threads.typingIn, "a Reply's that never opened doesn't raise it in the next one, opened to read")
    }

    /// A notification, Needs you and the inbox open a thread by a jump to its post: pushed in on the iPhone, its
    /// keyboard down.
    func testAJumpIntoASideChannelLeavesItsKeyboardDown() {
        defer { Threads.typingIn = nil }
        Threads.typingIn = nil
        let model = AppModel(api: API(baseURL: URL(string: "https://side-keys-\(UUID().uuidString).example")!, token: "mb_test"))
        model.columns = false
        model.show(PostJump(channel: 649, post: 907, root: 901))
        XCTAssertTrue(model.paths.values.contains { $0.last == .thread(649, root: 901) }, "the side thread pushed in at its post")
        XCTAssertNil(Threads.typingIn, "its reply box doesn't take the keys")
    }

    /// "Also post in the channel" over a thread's reply box shows while you write a reply, or while it's on; the rest
    /// of the time the posts have its row (James, channel 649 [20276]: the keyboard down, it took the screen).
    func testAlsoInChannelShowsOnlyWhileYouWrite() {
        XCTAssertFalse(Threads.showsAlso(typing: false, text: "", files: false, on: false), "reading: no row")
        XCTAssertFalse(Threads.showsAlso(typing: false, text: " \n", files: false, on: false), "a blank box is empty")
        XCTAssertTrue(Threads.showsAlso(typing: true, text: "", files: false, on: false), "the cursor in the box")
        XCTAssertTrue(Threads.showsAlso(typing: false, text: "half a reply", files: false, on: false), "a draft, the keyboard down")
        XCTAssertTrue(Threads.showsAlso(typing: false, text: "", files: true, on: false), "a photo on its way")
        XCTAssertTrue(Threads.showsAlso(typing: false, text: "", files: false, on: true), "on: you can see it and turn it off")
    }

    /// The keyboard takes the posts' room from below without moving them: read to the newest reply, the newest stays in
    /// view; read further up, where you were stays (the first run's newest went behind the keyboard).
    func testTheNewestReplyStaysOverTheKeyboard() {
        let atEnd = ThreadRoom(shown: 560, fromEnd: 0)
        XCTAssertTrue(ThreadRoom.keepsEnd(atEnd, ThreadRoom(shown: 224, fromEnd: 336)), "the keyboard up at the newest reply")
        XCTAssertTrue(ThreadRoom.keepsEnd(atEnd, ThreadRoom(shown: 524, fromEnd: 36)), "Also post in the thread's row over the box")
        XCTAssertFalse(ThreadRoom.keepsEnd(ThreadRoom(shown: 560, fromEnd: 900), ThreadRoom(shown: 224, fromEnd: 1236)),
                       "read further up: left where it was")
        XCTAssertFalse(ThreadRoom.keepsEnd(ThreadRoom(shown: 224, fromEnd: 0), ThreadRoom(shown: 560, fromEnd: 0)), "the keyboard down")
        XCTAssertFalse(ThreadRoom.keepsEnd(atEnd, ThreadRoom(shown: 560, fromEnd: 80)), "a scroll isn't a change of room")
    }

    func testQuoteInChannelStaysInTheStream() {
        let a = Replies.quoteInChannel(message(901))
        XCTAssertNil(a.inThread)
        XCTAssertEqual(a.replyTo, 901)
        XCTAssertEqual(a.quote?.name, "Loupe")
        XCTAssertTrue(Replies.inMainStream(a))
    }

    func testWhatTheMainStreamShows() {
        XCTAssertTrue(Replies.inMainStream(message(1)))
        XCTAssertFalse(Replies.inMainStream(message(2, inThread: 1)))
        var also = message(3, inThread: 1)
        also.alsoInChannel = true
        XCTAssertTrue(Replies.inMainStream(also), "Also post in the thread")
        XCTAssertTrue(Replies.inMainStream(nil as PostAnswer?), "a plain post")
        XCTAssertFalse(Replies.inMainStream(PostAnswer(replyTo: 1, inThread: 1)))
        XCTAssertTrue(Replies.inMainStream(PostAnswer(replyTo: 1, inThread: 1, alsoInChannel: true)))
        XCTAssertEqual(Replies.root(of: message(4)), 4)
        XCTAssertEqual(Replies.root(of: message(5, inThread: 4)), 4)
    }

    /// side.updated changes a root's line in place; nothing else is touched, and nothing at all when it's the same.
    func testSideEventsChangeTheirRootsLine() {
        let posts = [message(1), message(2), message(3)]
        let s = ThreadInfo(count: 2, lastAt: 1, lastId: 9, people: ["james"], unread: 1)
        let out = Replies.applying([2: s, 77: s], to: posts)
        XCTAssertEqual(out?.map(\.thread), [nil, s, nil])
        XCTAssertNil(Replies.applying([2: s], to: out ?? []), "the same again")
        XCTAssertNil(Replies.applying([:], to: posts))
    }

    // MARK: events

    private func model() -> AppModel {
        AppModel(api: API(baseURL: URL(string: "https://replies-\(UUID().uuidString).example")!, token: "mb_test"))
    }

    /// A post's event in channel 900, as ListEvents sends it.
    private func posted(_ cursor: String, _ post: [String: Any]) throws -> BoardEvent {
        try Typed.boardEvent(Typed.event(cursor, "post.created", ["post": post], oldChannel: 3, channel: 900))
    }

    /// A post in a thread reloads that thread, not the channel; one put in the stream too reloads both.
    func testASideChannelsPostMovesOnlyItsSideChannel() throws {
        let model = model()
        model.apply([try posted("ev_2", Typed.post(905, extra: ["sideOf": Typed.id("post", 901)]))])
        XCTAssertNil(model.channelRevs[900], "the thread's stream didn't change")
        XCTAssertEqual(model.threadRevs[901], "ev_2")
        model.apply([try posted("ev_3", Typed.post(906, extra: ["sideOf": Typed.id("post", 901), "alsoInThread": true]))])
        XCTAssertEqual(model.channelRevs[900], "ev_3")
        XCTAssertEqual(model.threadRevs[901], "ev_3")
        model.apply([try posted("ev_4", Typed.post(907))])
        XCTAssertEqual(model.channelRevs[900], "ev_4")
    }

    func testSideUpdatedKeepsTheRootsLine() throws {
        let model = model()
        model.apply([try Typed.boardEvent(Typed.event("ev_2", "side.updated", [
            "root": Typed.id("post", 901),
            "side": ["count": 4, "lastAt": "2026-10-18T04:38:00Z", "last": Typed.id("post", 910), "people": [Typed.id("mem", 1)],
                     "unread": 2]], oldChannel: 3, channel: 900))])
        XCTAssertEqual(model.threads[901]?.count, 4)
        XCTAssertEqual(model.threads[901]?.lastId, 910)
        XCTAssertEqual(model.threads[901]?.unread, 2)
        XCTAssertEqual(model.threads[901]?.people, ["james"])
    }

    /// follow.updated keeps the Followed list once it's been asked for, unread first; one with no follow is gone.
    func testFollowUpdatedKeepsTheFollowedList() throws {
        let model = model()
        func follow(_ cursor: String, _ root: Int, unread: Int?) throws -> BoardEvent {
            var payload: [String: Any] = ["root": Typed.id("post", root)]
            if let unread {
                payload["follow"] = ["post": Typed.id("post", root), "thread": Typed.id("thr", 900), "unread": unread,
                                     "reason": "REASON_STARTED", "followedAt": "2026-10-18T04:40:00Z"]
            }
            return try Typed.boardEvent(Typed.event(cursor, "follow.updated", payload),
                                        linked: Typed.linked(posts: [Typed.postSummary(901), Typed.postSummary(902)]))
        }
        model.apply([try follow("ev_2", 901, unread: 1)])
        XCTAssertNil(model.follows, "not asked for yet: the list comes whole when it is")
        model.follows = []
        model.apply([try follow("ev_3", 901, unread: 0), try follow("ev_4", 902, unread: 3)])
        XCTAssertEqual(model.follows?.map(\.id), [902, 901], "unread first")
        XCTAssertEqual(model.following(901), true)
        model.apply([try follow("ev_5", 901, unread: nil)])
        XCTAssertEqual(model.follows?.map(\.id), [902])
        XCTAssertEqual(model.following(901), false)
    }

    // MARK: the thread's panel

    /// A thread's panel is the channel panel with a root, in core's layout and back; which root it's on doesn't
    /// change the layout's shape, but a side panel isn't a channel's.
    func testTheSideChannelsPanelInTheLayout() throws {
        let thread = PanelContent.thread(900, root: 901)
        XCTAssertEqual(thread.kind, .channel)
        XCTAssertFalse(thread.isMainThread)
        XCTAssertTrue(PanelContent.channel(900).isMainThread)
        let tree = PanelNode.split(axis: .h, ratio: 0.5, first: .leaf(Panel(content: .channel(900))), second: .leaf(Panel(content: thread)))
        let node = PanelLayoutBridge.node(tree)
        guard case .split(_, _, let children) = node, case .pane(let spec)? = children.last else { return XCTFail("\(node)") }
        XCTAssertEqual(spec.raw["kind"], .string("thread"))
        XCTAssertEqual(spec.raw["thread"], .string("thr_900"))
        XCTAssertEqual(spec.raw["root"], .string("post_901"))
        XCTAssertEqual(PanelLayoutBridge.content(spec), thread)
        XCTAssertEqual(PanelLayoutBridge.content(.channel("thr_900")), .channel(900))
        let other = PanelLayoutBridge.node(.split(axis: .h, ratio: 0.5, first: .leaf(Panel(content: .channel(800))),
                                                  second: .leaf(Panel(content: .thread(800, root: 803)))))
        XCTAssertEqual(LayoutSync.shape(node), LayoutSync.shape(other), "the same layout, whatever's being read")
        let plain = PanelLayoutBridge.node(.split(axis: .h, ratio: 0.5, first: .leaf(Panel(content: .channel(900))),
                                                  second: .leaf(Panel(content: .channel(901)))))
        XCTAssertNotEqual(LayoutSync.shape(node), LayoutSync.shape(plain), "a side panel isn't a thread panel")
    }

    // MARK: the inbox

    func testTheInboxSaysWhy() {
        let whys = ["mention", "dm", "reply", "side", "needs"]
        XCTAssertEqual(whys.map(InboxWhy.label),
                       ["Mentioned you", "Direct message", "Replied to you", "Side thread you follow", "Needs you"])
        XCTAssertEqual(Set(whys.map(InboxWhy.icon)).count, 5, "each its own icon")
        XCTAssertEqual(whys.filter(InboxWhy.oldShowsChannel), ["mention", "reply", "side", "needs"], "a DM is its own place")
        XCTAssertEqual(InboxWhy.label("something-new"), "New", "a why from a newer core still reads")
    }
}
