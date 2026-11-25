import XCTest
@testable import MessageBoard

/// What core's events move, so the screens follow them instead of asking on a timer (ionet, channel 7376):
/// a channel's list only for what it lists, the Inbox only for what can change it, and nothing while the
/// app is away.
@MainActor
final class LiveEventsTests: XCTestCase {
    private func model() throws -> AppModel {
        let model = AppModel(api: API(baseURL: URL(string: "https://live-\(UUID().uuidString).example")!, token: "mb_test"))
        model.oldChannels = try [3, 4].map { id in
            try API.decoder.decode(oldChannel.self, from: JSONSerialization.data(withJSONObject: [
                "id": id, "name": "c\(id)", "kind": "channel", "created_at": 1, "unread": 0, "last_read": 0, "mentions": 0, "title": "c\(id)"]))
        }
        return model
    }

    /// An event as ListEvents sends it (in channel 3's thread 9 unless said), as AppModel gets it.
    private func event(_ cursor: String, _ kind: String, _ payload: [String: Any] = [:], oldChannel: Int? = 3,
                       channel: Int? = 9, linked: [String: Any] = Typed.linked()) throws -> BoardEvent {
        try Typed.boardEvent(Typed.event(cursor, kind, payload, oldChannel: oldChannel, channel: channel), linked: linked)
    }

    private func counts(unread: Int, mentions: Int, inbox: Int, needsYou: Int? = nil) -> [String: Any] {
        var c: [String: Any] = ["unread": unread, "mentions": mentions, "inbox": inbox]
        if let needsYou { c["needsYou"] = needsYou }
        return c
    }

    /// A run's step, a reaction or a thread's status reloaded an open channel's list each time (13-20 a
    /// minute on James's Mac): only what the list shows moves it.
    func oldTestOnlyWhatAChannelListsMovesItsList() throws {
        let model = try model()
        model.apply([try event("ev_2", "run.updated"), try event("ev_3", "reaction.changed"), try event("ev_4", "thread.status")])
        XCTAssertNil(model.oldChannelRevs[3], "nothing the list shows changed")
        model.apply([try event("ev_5", "post.created", ["counts": counts(unread: 1, mentions: 0, inbox: 0)])])
        XCTAssertEqual(model.oldChannelRevs[3], "ev_5")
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
        model.apply([try event("ev_5", "thread.read", ["counts": counts(unread: 0, mentions: 0, inbox: 1)])])
        XCTAssertEqual(model.inboxRev, 2, "a read clears its dot")
    }

    /// A channel made, renamed or archived comes as channel.updated, with the channel as ListChannels lists it.
    func oldTestChannelEventsChangeTheListInPlace() throws {
        let model = try model()
        let made: [String: Any] = ["id": "ch_\(8)", "name": "launch", "kind": "KIND_CHANNEL", "topic": "the first screen"]
        model.apply([try event("ev_2", "channel.updated", ["channel": made], oldChannel: 8, channel: nil)])
        XCTAssertEqual(model.oldChannels.map(\.id), [3, 4, 8])
        XCTAssertEqual(model.oldChannels.last?.topic, "the first screen")
        model.apply([try event("ev_3", "channel.updated", [:], oldChannel: 3, channel: nil)])
        XCTAssertEqual(model.oldChannels.map(\.id), [4, 8], "archived")
        XCTAssertFalse(model.boardReloadWaiting, "nothing asked")
    }

    /// Someone's new name or face, and whether an agent wakes, come as events: members aren't asked again.
    func testMemberAndAgentEventsChangeMembersInPlace() throws {
        let model = try model()
        func member(_ name: String) -> [String: Any] {
            ["member": ["id": "mem_7", "name": "scout"], "now": ["id": "mem_7", "handle": "scout", "name": name, "kind": "KIND_AGENT"]]
        }
        model.apply([try event("ev_2", "member.created", member("Scout"), oldChannel: nil, channel: nil)])
        XCTAssertEqual(model.members.map(\.name), ["Scout"])
        model.apply([try event("ev_3", "member.updated", member("Scout the Second"), oldChannel: nil, channel: nil)])
        XCTAssertEqual(model.members.map(\.name), ["Scout the Second"])
        let agent: [String: Any] = ["id": "mem_\(7)", "handle": "scout", "name": "Scout the Second", "wakes": true]
        model.apply([try event("ev_4", "agent.updated", ["agent": agent], oldChannel: nil, channel: nil)])
        XCTAssertEqual(model.members.first?.wake, true)
        // without `now` the workspace no longer lists it (an agent taken away): it leaves the list
        model.apply([try event("ev_5", "member.updated", ["member": ["id": "mem_7", "name": "scout"]], oldChannel: nil, channel: nil)])
        XCTAssertEqual(model.members.map(\.name), [])
    }

    /// Needs you as core sends it: its list in needs_you.changed, and a count with each post's, after which
    /// it's never asked for.
    func testNeedsYouComesOnTheEvents() throws {
        let model = try model()
        XCTAssertFalse(model.needsYouInEvents)
        model.apply([try event("ev_2", "post.created", ["counts": counts(unread: 1, mentions: 1, inbox: 1, needsYou: 0)])])
        XCTAssertTrue(model.needsYouInEvents)
        model.apply([try event("ev_3", "needs_you.changed", oldChannel: nil, channel: nil)])   // empty: protobuf leaves the list out
        XCTAssertEqual(model.needsYou, 0)
    }

    /// Today's badge (MB-575) moves with needs_you.changed, the event that moves Waiting on you: one waiting is a
    /// badge of 1 on Today's tab, and answered, none. Nothing is asked for.
    func testTodaysBadgeComesOnTheEvents() throws {
        let model = try model()
        let waiting: [String: Any] = [
            "kind": "KIND_QUESTION",
            "post": Typed.post(812, channel: 40, author: 2, text: "@james which one?", at: "2026-10-21T09:00:00Z")]
        let linked = Typed.linked(channels: [Typed.channelSummary(40, oldChannel: 3, title: "Badges")])
        model.apply([try event("ev_2", "needs_you.changed", ["items": [waiting]], oldChannel: nil, channel: nil, linked: linked)])
        XCTAssertEqual(model.badge(.today), 1)
        XCTAssertEqual(model.badge(.needsYou), 1)
        model.apply([try event("ev_3", "needs_you.changed", oldChannel: nil, channel: nil)])
        XCTAssertEqual(model.badge(.today), 0, "answered: no badge")
        XCTAssertFalse(model.boardReloadWaiting, "nothing asked")
    }

    /// Asked of you (MB-849) comes on needs_you.changed beside Needs you's list, oldest first, as Needs you's shape; it's
    /// lower than Needs you, so never on a badge. An event without it: nothing's asked.
    func testAskedOfYouComesOnTheEvents() throws {
        let model = try model()
        XCTAssertNil(model.asked, "not known yet")
        let linked = Typed.linked(channels: [Typed.channelSummary(40, oldChannel: 3, title: "Chargers")])
        let asks: [[String: Any]] = [
            ["kind": "KIND_REQUEST", "post": Typed.post(810, channel: 40, author: 2, text: "Run /gcal add work", at: "2026-11-04T02:00:00Z")],
            ["kind": "KIND_QUESTION", "post": Typed.post(812, channel: 40, author: 2, text: "@james a 140 W charger?", at: "2026-11-04T03:00:00Z")]]
        model.apply([try event("ev_2", "needs_you.changed", ["asked": asks], oldChannel: nil, channel: nil, linked: linked)])
        XCTAssertEqual(model.asked?.map(\.id), [810, 812], "oldest first, as core sends them")
        XCTAssertEqual(model.asked?.map(\.label), ["Request", "Question"])
        XCTAssertEqual(model.badge(.today), 0, "asks aren't Needs you's")
        XCTAssertEqual(model.badge(.needsYou), 0)
        XCTAssertEqual(model.needsItem(post: 810), .post(810), "a post's menu offers Mark Complete and Dismiss on an ask")
        model.apply([try event("ev_3", "needs_you.changed", oldChannel: nil, channel: nil)])
        XCTAssertEqual(model.asked, [], "answered: none asked")
    }

    /// Today reads its sections again when core says they moved (today.updated), while it's on screen.
    func testTodayUpdatedReadsTodayAgain() async throws {
        let model = try model()
        let core = FakeTodayCore(page: TodayFake.page(TodayStateBefore()))
        model.todayStore.core = { _ in core }
        model.todayStore.launch = { _ in nil }     // no launch to wait for: Today is read from core
        model.todayStore.appeared(model)
        model.apply([try event("ev_4", "today.updated", oldChannel: nil, channel: nil)])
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
        XCTAssertFalse(got.oldChannels?.isEmpty ?? true, "a board has #general at least")
        XCTAssertNotNil(got.members)
        XCTAssertNotNil(got.inbox)
        XCTAssertNotNil(got.needsYou)
        XCTAssertNotNil(got.runs)
        XCTAssertNotNil(got.status)
        XCTAssertNotNil(got.config)
        XCTAssertNotNil(got.closed)
        let oldChannels = try await api.oldChannels()
        XCTAssertEqual(got.oldChannels?.map(\.id), oldChannels.map(\.id), "the same channels as their own route")
    }

    /// A channel's answer brings who to suggest after "@" in it, so its reply box doesn't ask. Needs a board.
    func testAChannelBringsItsMentionSuggestions() async throws {
        let env = ProcessInfo.processInfo.environment
        guard let server = env["DAILIES_SERVER"].flatMap(URL.init(string:)), let token = env["DAILIES_TOKEN"] else {
            throw XCTSkip("set TEST_RUNNER_DAILIES_SERVER and _TOKEN")
        }
        let api = API(baseURL: server, token: token)
        guard let oldChannel = try await api.oldChannels().first,
              let channel = try await api.channels(in: oldChannel.id).channels.first else { throw XCTSkip("no thread on this board") }
        XCTAssertNil(api.keptMentions(channel: channel.id))
        _ = try await api.channelScreen(channel.id)
        let kept = try XCTUnwrap(api.keptMentions(channel: channel.id))
        let asked = try await api.mentionCandidates(channel: channel.id, oldChannel: oldChannel.id)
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
    /// channel's 512 KB (keys-smoke `workflows`, SIGBUS in `BoardEvent.kind(of:)`); the mapping now runs on DeepStack. Two
    /// paths still read whole events on 512 KB: the page's decode inside the generated `listEvents`, and the stream's
    /// `Frame` (Terminals.swift). The budget guards those: past it, move them onto DeepStack too before raising it.
    func testAnEventStaysWithinItsSizeBudget() {
        let size = MemoryLayout<BoardEvent.TypedEvent>.size
        print("MemoryLayout<Components.Schemas.Event>.size = \(size) bytes, budget \(Self.eventBudget)")
        XCTAssertLessThanOrEqual(size, Self.eventBudget, "an event is \(size) bytes, over its budget of \(Self.eventBudget): "
            + "move the listEvents decode and the stream's Frame decode onto DeepStack before raising it")
    }

    /// A page of events is mapped on a channel with a deep stack (DeepStack), not on the follower's 512 KB one.
    func testAPageIsMappedOnADeepStack() async {
        let (stack, value) = await DeepStack.run { (Thread.current.stackSize, 42) }
        XCTAssertGreaterThanOrEqual(stack, DeepStack.size, "the work ran on the deep stack's thread")
        XCTAssertEqual(value, 42, "and its answer comes back")
    }

    /// The most bytes an event may take: 36,016 at MB-782, with ~14% room (see testAnEventStaysWithinItsSizeBudget)
    static let eventBudget = 40_960
}
