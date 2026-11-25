import XCTest
@testable import MessageBoard

/// What core's events move, so the screens follow them instead of asking on a timer (ionet, channel 7376):
/// a channel only for its posts, the Inbox only for what can change it, and nothing while the
/// app is away.
@MainActor
final class LiveEventsTests: XCTestCase {
    private func model() throws -> AppModel {
        let model = AppModel(api: API(baseURL: URL(string: "https://live-\(UUID().uuidString).example")!, token: "mb_test"))
        model.channels = [3, 4].map { Channel(id: $0, kind: "channel", title: "c\($0)", createdAt: 1, lastPostAt: 1, joined: true) }
        return model
    }

    /// An event as ListEvents sends it (in channel 3 unless said), as AppModel gets it.
    private func event(_ cursor: String, _ kind: String, _ payload: [String: Any] = [:], channel: Int? = 3,
                       inThread: Int? = nil, linked: [String: Any] = Typed.linked()) throws -> BoardEvent {
        try Typed.boardEvent(Typed.event(cursor, kind, payload, channel: channel, inThread: inThread), linked: linked)
    }

    private func counts(unread: Int, mentions: Int, inbox: Int, needsYou: Int? = nil) -> [String: Any] {
        var c: [String: Any] = ["unread": unread, "mentions": mentions, "inbox": inbox]
        if let needsYou { c["needsYou"] = needsYou }
        return c
    }

    /// A run's step, a reaction or a channel's status reloaded an open channel each time (13-20 a minute on James's Mac):
    /// only a post in it does. A reply moves its own thread, and the channel only when it's shown there too.
    func testOnlyAPostMovesItsChannel() throws {
        let model = try model()
        model.apply([try event("ev_2", "run.updated"), try event("ev_3", "reaction.changed"), try event("ev_4", "channel.status")])
        XCTAssertNil(model.channelRevs[3], "nothing the channel lists changed")
        model.apply([try event("ev_5", "post.created", ["post": Typed.post(50, channel: 3), "counts": counts(unread: 1, mentions: 0, inbox: 0)])])
        XCTAssertEqual(model.channelRevs[3], "ev_5")
        let reply = Typed.post(51, channel: 3, extra: ["inThread": Typed.id("post", 50)])
        model.apply([try event("ev_6", "post.created", ["post": reply], inThread: 50)])
        XCTAssertEqual(model.threadRevs[50], "ev_6", "its thread")
        XCTAssertEqual(model.channelRevs[3], "ev_5", "not its channel")
        let both = Typed.post(52, channel: 3, extra: ["inThread": Typed.id("post", 50), "alsoInChannel": true])
        model.apply([try event("ev_7", "post.created", ["post": both], inThread: 50)])
        XCTAssertEqual(model.threadRevs[50], "ev_7")
        XCTAssertEqual(model.channelRevs[3], "ev_7", "shown in the channel too")
    }

    /// An event of one of the board's old kinds, or without the new keys, is skipped: it never lands on a channel by a
    /// `thr_` id or a post's `sideOf`.
    func testTheOldKindsAreNothing() throws {
        for kind in ["thread.created", "thread.status", "thread.present", "thread.archived", "side.updated", "channel.deleted"] {
            XCTAssertThrowsError(try event("ev_2", kind), kind)
        }
    }

    /// The Inbox reloaded on every page of events; now only when its count moves, a channel is read, a post
    /// goes, or a card changes.
    func testTheInboxMovesOnlyForWhatCanChangeIt() throws {
        let model = try model()
        model.apply([try event("ev_2", "post.created", ["counts": counts(unread: 1, mentions: 0, inbox: 0)]),
                     try event("ev_3", "run.updated")])
        XCTAssertEqual(model.inboxRev, 0, "a post that isn't for you, and a run's step")
        model.apply([try event("ev_4", "post.created", ["counts": counts(unread: 2, mentions: 1, inbox: 1)])])
        XCTAssertEqual(model.inboxRev, 1, "one for you")
        XCTAssertEqual(model.inboxUnread, 1)
        model.apply([try event("ev_5", "channel.read", ["counts": counts(unread: 0, mentions: 0, inbox: 1)])])
        XCTAssertEqual(model.inboxRev, 2, "a read clears its dot")
        model.apply([try event("ev_6", "thread.read", ["counts": counts(unread: 0, mentions: 0, inbox: 0)], inThread: 50)])
        XCTAssertEqual(model.inboxRev, 3, "and a thread's read")
        XCTAssertEqual(model.inboxUnread, 0)
    }

    /// A channel made, renamed, archived or restored comes on its events, with the channel as ListChannels lists it.
    func testChannelEventsChangeTheListInPlace() throws {
        let model = try model()
        func channel(_ name: String, _ extra: [String: Any] = [:]) -> [String: Any] {
            ["channel": Typed.channel(8, name: name, extra: extra)]
        }
        model.apply([try event("ev_2", "channel.created", channel("launch", ["topic": "the first screen"]), channel: 8)])
        XCTAssertEqual(model.channels.map(\.id).sorted(), [3, 4, 8])
        XCTAssertEqual(model.channels.first { $0.id == 8 }?.topic, "the first screen")
        model.apply([try event("ev_3", "channel.updated", channel("launch day"), channel: 8)])
        XCTAssertEqual(model.channels.first { $0.id == 8 }?.title, "launch day")
        XCTAssertNil(model.channels.first { $0.id == 8 }?.topic, "its topic taken off")
        model.apply([try event("ev_4", "channel.archived", channel("launch day", ["archivedAt": Typed.at, "archivedBy": Typed.id("mem", 1)]),
                               channel: 8)])
        XCTAssertEqual(model.channels.map(\.id).sorted(), [3, 4], "archived")
        model.apply([try event("ev_5", "channel.restored", channel("launch day"), channel: 8)])
        XCTAssertEqual(model.channels.map(\.id).sorted(), [3, 4, 8], "and back")
        XCTAssertFalse(model.boardReloadWaiting, "nothing asked")
    }

    /// A group made, renamed or deleted on another device (group.updated), as the apps get it: the group as it is now, or
    /// the one that went.
    func testAGroupsEventsSayWhatItIsNow() throws {
        let made = try event("ev_2", "group.updated", ["group": Typed.id("grp", 5), "now": [
            "id": "grp_5", "name": "Launch", "folded": true, "channels": [Typed.id("ch", 4), Typed.id("ch", 3)]]], channel: nil)
        XCTAssertEqual(made.group, ChannelGroup(id: 5, name: "Launch", channels: [4, 3], folded: true), "its channels in your order")
        XCTAssertNil(made.groupGone)
        let gone = try event("ev_3", "group.updated", ["group": Typed.id("grp", 5)], channel: nil)
        XCTAssertNil(gone.group)
        XCTAssertEqual(gone.groupGone, 5, "deleted: its channels are in no group")
    }

    /// Someone joining or leaving a channel (channel.members).
    func testAChannelsMembersEventSaysWhoJoinedOrLeft() throws {
        let joined = try event("ev_2", "channel.members", ["member": Typed.id("mem", 2), "joined": true])
        XCTAssertEqual(joined.channel, 3)
        XCTAssertEqual(joined.member?.handle, "loupe")
        XCTAssertEqual(joined.joined, true)
        let left = try event("ev_3", "channel.members", ["member": Typed.id("mem", 2)])   // protobuf's JSON leaves a false out
        XCTAssertEqual(left.joined, false)
    }

    /// Someone's new name or face, and whether an agent wakes, come as events: members aren't asked again.
    func testMemberAndAgentEventsChangeMembersInPlace() throws {
        let model = try model()
        func member(_ name: String) -> [String: Any] {
            ["member": ["id": "mem_7", "name": "scout"], "now": ["id": "mem_7", "handle": "scout", "name": name, "kind": "KIND_AGENT"]]
        }
        model.apply([try event("ev_2", "member.created", member("Scout"), channel: nil)])
        XCTAssertEqual(model.members.map(\.name), ["Scout"])
        model.apply([try event("ev_3", "member.updated", member("Scout the Second"), channel: nil)])
        XCTAssertEqual(model.members.map(\.name), ["Scout the Second"])
        let agent: [String: Any] = ["id": "mem_\(7)", "handle": "scout", "name": "Scout the Second", "wakes": true]
        model.apply([try event("ev_4", "agent.updated", ["agent": agent], channel: nil)])
        XCTAssertEqual(model.members.first?.wake, true)
        // without `now` the workspace no longer lists it (an agent taken away): it leaves the list
        model.apply([try event("ev_5", "member.updated", ["member": ["id": "mem_7", "name": "scout"]], channel: nil)])
        XCTAssertEqual(model.members.map(\.name), [])
    }

    /// Needs you as core sends it: its list in needs_you.changed, and a count with each post's, after which
    /// it's never asked for.
    func testNeedsYouComesOnTheEvents() throws {
        let model = try model()
        XCTAssertFalse(model.needsYouInEvents)
        model.apply([try event("ev_2", "post.created", ["counts": counts(unread: 1, mentions: 1, inbox: 1, needsYou: 0)])])
        XCTAssertTrue(model.needsYouInEvents)
        model.apply([try event("ev_3", "needs_you.changed", channel: nil)])   // empty: protobuf leaves the list out
        XCTAssertEqual(model.needsYou, 0)
    }

    /// Today's badge (MB-575) moves with needs_you.changed, the event that moves Waiting on you: one waiting is a
    /// badge of 1 on Today's tab, and answered, none. Nothing is asked for.
    func testTodaysBadgeComesOnTheEvents() throws {
        let model = try model()
        let waiting: [String: Any] = [
            "kind": "KIND_QUESTION",
            "post": Typed.post(812, channel: 40, author: 2, text: "@james which one?", at: "2026-10-21T09:00:00Z")]
        let linked = Typed.linked(channels: [Typed.channelSummary(40, name: "Badges")])
        model.apply([try event("ev_2", "needs_you.changed", ["items": [waiting]], channel: nil, linked: linked)])
        XCTAssertEqual(model.badge(.today), 1)
        XCTAssertEqual(model.badge(.needsYou), 1)
        model.apply([try event("ev_3", "needs_you.changed", channel: nil)])
        XCTAssertEqual(model.badge(.today), 0, "answered: no badge")
        XCTAssertFalse(model.boardReloadWaiting, "nothing asked")
    }

    /// Asked of you (MB-849) comes on needs_you.changed beside Needs you's list, oldest first, as Needs you's shape; it's
    /// lower than Needs you, so never on a badge. An event without it: nothing's asked.
    func testAskedOfYouComesOnTheEvents() throws {
        let model = try model()
        XCTAssertNil(model.asked, "not known yet")
        let linked = Typed.linked(channels: [Typed.channelSummary(40, name: "Chargers")])
        let asks: [[String: Any]] = [
            ["kind": "KIND_REQUEST", "post": Typed.post(810, channel: 40, author: 2, text: "Run /gcal add work", at: "2026-11-04T02:00:00Z")],
            ["kind": "KIND_QUESTION", "post": Typed.post(812, channel: 40, author: 2, text: "@james a 140 W charger?", at: "2026-11-04T03:00:00Z")]]
        model.apply([try event("ev_2", "needs_you.changed", ["asked": asks], channel: nil, linked: linked)])
        XCTAssertEqual(model.asked?.map(\.id), [810, 812], "oldest first, as core sends them")
        XCTAssertEqual(model.asked?.map(\.label), ["Request", "Question"])
        XCTAssertEqual(model.badge(.today), 0, "asks aren't Needs you's")
        XCTAssertEqual(model.badge(.needsYou), 0)
        XCTAssertEqual(model.needsItem(post: 810), .post(810), "a post's menu offers Mark Complete and Dismiss on an ask")
        model.apply([try event("ev_3", "needs_you.changed", channel: nil)])
        XCTAssertEqual(model.asked, [], "answered: none asked")
    }

    /// Today reads its sections again when core says they moved (today.updated), while it's on screen.
    func testTodayUpdatedReadsTodayAgain() async throws {
        let model = try model()
        let core = FakeTodayCore(page: TodayFake.page(TodayStateBefore()))
        model.todayStore.core = { _ in core }
        model.todayStore.launch = { _ in nil }     // no launch to wait for: Today is read from core
        model.todayStore.appeared(model)
        model.apply([try event("ev_4", "today.updated", channel: nil)])
        for _ in 0..<100 where core.reads.isEmpty { try await Task.sleep(for: .milliseconds(10)) }
        XCTAssertEqual(core.reads.count, 1)
        XCTAssertEqual(model.todayStore.base?.sections.map(\.id), ["rings", "needs_you", "todos", "done"])
    }

    /// The first screen in one request (GET …/launch), each part in the apps' own models. Needs a board:
    /// TEST_RUNNER_DAILIES_SERVER and _TOKEN.
    func testTheFirstScreenIsOneRequest() async throws {
        let env = ProcessInfo.processInfo.environment
        guard let server = env["DAILIES_SERVER"].flatMap(URL.init(string:)), let token = env["DAILIES_TOKEN"] else {
            throw XCTSkip("set TEST_RUNNER_DAILIES_SERVER and _TOKEN")
        }
        let api = API(baseURL: server, token: token)
        let got = try await api.launch(since: Calendar.current.startOfDay(for: .now))
        XCTAssertEqual(got.errors, [:])
        XCTAssertTrue(got.cursor.hasPrefix("evt_"), got.cursor)
        XCTAssertNotNil(got.me)
        XCTAssertFalse(got.channels?.isEmpty ?? true, "you're in a channel at least")
        XCTAssertNotNil(got.members)
        XCTAssertNotNil(got.inbox)
        XCTAssertNotNil(got.needsYou)
        XCTAssertNotNil(got.runs)
        XCTAssertNotNil(got.status)
        XCTAssertNotNil(got.config)
        XCTAssertNotNil(got.closed)
        let channels = try await api.channels()
        XCTAssertEqual(got.channels?.map(\.id), channels.map(\.id), "the same channels as their own route")
    }

    /// A channel's answer brings who to suggest after "@" in it, so its reply box doesn't ask. Needs a board.
    func testAChannelBringsItsMentionSuggestions() async throws {
        let env = ProcessInfo.processInfo.environment
        guard let server = env["DAILIES_SERVER"].flatMap(URL.init(string:)), let token = env["DAILIES_TOKEN"] else {
            throw XCTSkip("set TEST_RUNNER_DAILIES_SERVER and _TOKEN")
        }
        let api = API(baseURL: server, token: token)
        guard let channel = try await api.channels().first else { throw XCTSkip("you're in no channel on this board") }
        XCTAssertNil(api.keptMentions(channel: channel.id))
        _ = try await api.channelScreen(channel.id)
        let kept = try XCTUnwrap(api.keptMentions(channel: channel.id))
        let asked = try await api.mentionCandidates(channel: channel.id)
        XCTAssertEqual(kept.map(\.handle), asked.map(\.handle), "as …/available gives them")
    }

    /// Away, the long polls under way stop at once, and no other is asked until the app is back.
    func testAwayStopsTheLongPollsUntilBack() async throws {
        let model = try model()
        model.wentAway()
        XCTAssertTrue(model.away)
        model.cameBack()
        XCTAssertFalse(model.away)
    }

    /// A screen's refresh loop waits while the app is away and goes on once it's back (iolaunch, channel 7376:
    /// Machines asked core every 5 s in the background).
    func testScreenLoopsWaitWhileAway() async throws {
        let model = AppModel()
        await model.untilBack()                          // in front: at once
        model.wentAway()
        var ticks = 0
        let loop = Task { @MainActor in
            await model.untilBack()
            ticks += 1
        }
        try await Task.sleep(for: .milliseconds(200))
        XCTAssertEqual(ticks, 0, "nothing while away")
        model.cameBack()
        await loop.value
        XCTAssertEqual(ticks, 1, "on again once back")
    }

    /// An event holds every payload inline, and at -Onone each copy of one on a frame is the whole event. Keep-awake's
    /// fields on `Node` (MB-782) grew it by 800 bytes, to 36,016, and the follower's mapping overflowed a cooperative
    /// thread's 512 KB (keys-smoke `workflows`, SIGBUS in `BoardEvent.kind(of:)`); the mapping now runs on DeepStack. Two
    /// paths still read whole events on 512 KB: the page's decode inside the generated `listEvents`, and the stream's
    /// `Frame` (Terminals.swift). The budget guards those: past it, move them onto DeepStack too before raising it.
    func testAnEventStaysWithinItsSizeBudget() {
        let size = MemoryLayout<BoardEvent.TypedEvent>.size
        print("MemoryLayout<Components.Schemas.Event>.size = \(size) bytes, budget \(Self.eventBudget)")
        XCTAssertLessThanOrEqual(size, Self.eventBudget, "an event is \(size) bytes, over its budget of \(Self.eventBudget): "
            + "move the listEvents decode and the stream's Frame decode onto DeepStack before raising it")
    }

    /// A page of events is mapped on a thread with a deep stack (DeepStack), not on the follower's 512 KB one.
    func testAPageIsMappedOnADeepStack() async {
        let (stack, value) = await DeepStack.run { (Thread.current.stackSize, 42) }
        XCTAssertGreaterThanOrEqual(stack, DeepStack.size, "the work ran on the deep stack's thread")
        XCTAssertEqual(value, 42, "and its answer comes back")
    }

    /// The most bytes an event may take: 36,016 at MB-782, with ~14% room (see testAnEventStaysWithinItsSizeBudget)
    static let eventBudget = 40_960
}
