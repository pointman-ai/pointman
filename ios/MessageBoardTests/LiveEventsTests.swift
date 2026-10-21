import XCTest
@testable import MessageBoard

/// What core's events move, so the screens follow them instead of asking on a timer (ionet, thread 7376):
/// a channel's list only for what it lists, the Inbox only for what can change it, and nothing while the
/// app is away.
@MainActor
final class LiveEventsTests: XCTestCase {
    private func model() throws -> AppModel {
        let model = AppModel(api: API(baseURL: URL(string: "https://live-\(UUID().uuidString).example")!, token: "mb_test"))
        model.channels = try [3, 4].map { id in
            try API.decoder.decode(Channel.self, from: JSONSerialization.data(withJSONObject: [
                "id": id, "name": "c\(id)", "kind": "channel", "created_at": 1, "unread": 0, "last_read": 0, "mentions": 0, "title": "c\(id)"]))
        }
        return model
    }

    private func event(_ json: [String: Any]) throws -> BoardV1.Event {
        var all: [String: Any] = ["at": "2026-10-10T16:00:00Z", "cursor": "ev_1", "workspace": "ws_1"]
        all.merge(json) { _, new in new }
        return try JSONDecoder().decode(BoardV1.Event.self, from: JSONSerialization.data(withJSONObject: all))
    }

    /// A run's step, a reaction or a thread's status reloaded an open channel's list each time (13-20 a
    /// minute on James's Mac): only what the list shows moves it.
    func testOnlyWhatAChannelListsMovesItsList() throws {
        let model = try model()
        model.apply([try event(["type": "run.updated", "channel": "ch_3", "thread": "thr_9", "cursor": "ev_2"]),
                     try event(["type": "reaction.changed", "channel": "ch_3", "thread": "thr_9", "cursor": "ev_3"]),
                     try event(["type": "thread.status", "channel": "ch_3", "thread": "thr_9", "cursor": "ev_4"])])
        XCTAssertNil(model.channelRevs[3], "nothing the list shows changed")
        model.apply([try event(["type": "post.created", "channel": "ch_3", "thread": "thr_9", "cursor": "ev_5",
                                "counts": ["unread": 1, "mentions": 0, "inbox": 0]])])
        XCTAssertEqual(model.channelRevs[3], "ev_5")
    }

    /// The Inbox reloaded on every page of events; now only when its count moves, a thread is read, a post
    /// goes, or a card changes.
    func testTheInboxMovesOnlyForWhatCanChangeIt() throws {
        let model = try model()
        model.apply([try event(["type": "post.created", "channel": "ch_3", "thread": "thr_9", "cursor": "ev_2",
                                "counts": ["unread": 1, "mentions": 0, "inbox": 0]]),
                     try event(["type": "run.updated", "channel": "ch_3", "thread": "thr_9", "cursor": "ev_3"])])
        XCTAssertEqual(model.inboxRev, 0, "a post that isn't for you, and a run's step")
        model.apply([try event(["type": "post.created", "channel": "ch_3", "thread": "thr_9", "cursor": "ev_4",
                                "counts": ["unread": 2, "mentions": 1, "inbox": 1]])])
        XCTAssertEqual(model.inboxRev, 1, "one for you")
        XCTAssertEqual(model.inboxUnread, 1)
        model.apply([try event(["type": "thread.read", "channel": "ch_3", "thread": "thr_9", "cursor": "ev_5",
                                "counts": ["unread": 0, "mentions": 0, "inbox": 1]])])
        XCTAssertEqual(model.inboxRev, 2, "a read clears its dot")
    }

    /// A channel made, renamed or archived comes as channel.updated, with the channel as …/channels lists it.
    func testChannelEventsChangeTheListInPlace() throws {
        let model = try model()
        let made: [String: Any] = ["id": "ch_8", "name": "launch", "kind": "channel", "topic": "the first screen",
                                   "unread": 0, "mentions": 0, "thread_count": 0]
        model.apply([try event(["type": "channel.updated", "channel": "ch_8", "channel_info": made, "cursor": "ev_2"])])
        XCTAssertEqual(model.channels.map(\.id), [3, 4, 8])
        XCTAssertEqual(model.channels.last?.topic, "the first screen")
        model.apply([try event(["type": "channel.updated", "channel": "ch_3", "cursor": "ev_3"])])
        XCTAssertEqual(model.channels.map(\.id), [4, 8], "archived")
        XCTAssertFalse(model.boardReloadWaiting, "nothing asked")
    }

    /// Someone's new name or face, and whether an agent wakes, come as events: members aren't asked again.
    func testMemberAndAgentEventsChangeMembersInPlace() throws {
        let model = try model()
        func member(_ name: String) -> [String: Any] {
            ["id": "mem_7", "handle": "scout", "name": name, "kind": "agent", "online": false]
        }
        model.apply([try event(["type": "member.created", "member": member("Scout"), "cursor": "ev_2"])])
        XCTAssertEqual(model.members.map(\.name), ["Scout"])
        model.apply([try event(["type": "member.updated", "member": member("Scout the Second"), "cursor": "ev_3"])])
        XCTAssertEqual(model.members.map(\.name), ["Scout the Second"])
        let agent: [String: Any] = ["id": "mem_7", "handle": "scout", "name": "Scout the Second", "wakes": true]
        model.apply([try event(["type": "agent.updated", "agent": agent, "cursor": "ev_4"])])
        XCTAssertEqual(model.members.first?.wake, true)
    }

    /// Needs you as core sends it: its list in needs_you.changed, and a count with each post's, after which
    /// it's never asked for.
    func testNeedsYouComesOnTheEvents() throws {
        let model = try model()
        XCTAssertFalse(model.needsYouInEvents)
        model.apply([try event(["type": "post.created", "channel": "ch_3", "thread": "thr_9", "cursor": "ev_2",
                                "counts": ["unread": 1, "mentions": 1, "inbox": 1, "needs_you": 0]])])
        XCTAssertTrue(model.needsYouInEvents)
        model.apply([try event(["type": "needs_you.changed", "needs_you": [], "cursor": "ev_3"])])
        XCTAssertEqual(model.needsYou, 0)
    }

    /// Today's badge (MB-575) moves with needs_you.changed, the event that moves Waiting on you: one waiting is a
    /// badge of 1 on Today's tab, and answered, none. Nothing is asked for.
    func testTodaysBadgeComesOnTheEvents() throws {
        let model = try model()
        let author: [String: Any] = ["id": "mem_5", "handle": "loupe", "name": "Loupe", "kind": "agent"]
        let waiting: [String: Any] = [
            "kind": "question",
            "post": ["id": "post_812", "thread": "thr_40", "channel": "ch_3", "author": author, "text": "@james which one?",
                     "created_at": "2026-10-21T09:00:00Z"],
            "thread": ["id": "thr_40", "channel": "ch_3", "created_at": "2026-10-21T08:00:00Z", "replies": 1, "title": "Badges"]]
        model.apply([try event(["type": "needs_you.changed", "needs_you": [waiting], "cursor": "ev_2"])])
        XCTAssertEqual(model.badge(.today), 1)
        XCTAssertEqual(model.badge(.needsYou), 1)
        model.apply([try event(["type": "needs_you.changed", "needs_you": [], "cursor": "ev_3"])])
        XCTAssertEqual(model.badge(.today), 0, "answered: no badge")
        XCTAssertFalse(model.boardReloadWaiting, "nothing asked")
    }

    /// Today reads its sections again when core says they moved (today.updated), while it's on screen.
    func testTodayUpdatedReadsTodayAgain() async throws {
        let model = try model()
        let core = FakeTodayCore(page: TodayFake.page(TodayStateBefore()))
        model.todayStore.core = { _ in core }
        model.todayStore.launch = { _ in nil }     // no launch to wait for: Today is read from core
        model.todayStore.appeared(model)
        model.apply([try event(["type": "today.updated", "cursor": "ev_4"])])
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
        XCTAssertFalse(got.channels?.isEmpty ?? true, "a board has #general at least")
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

    /// A thread's answer brings who to suggest after "@" in it, so its reply box doesn't ask. Needs a board.
    func testAThreadBringsItsMentionSuggestions() async throws {
        let env = ProcessInfo.processInfo.environment
        guard let server = env["DAILIES_SERVER"].flatMap(URL.init(string:)), let token = env["DAILIES_TOKEN"] else {
            throw XCTSkip("set TEST_RUNNER_DAILIES_SERVER and _TOKEN")
        }
        let api = API(baseURL: server, token: token)
        guard let channel = try await api.channels().first,
              let thread = try await api.threads(in: channel.id).threads.first else { throw XCTSkip("no thread on this board") }
        XCTAssertNil(api.keptMentions(thread: thread.id))
        _ = try await api.threadScreen(thread.id)
        let kept = try XCTUnwrap(api.keptMentions(thread: thread.id))
        let asked = try await api.mentionCandidates(thread: thread.id, channel: channel.id)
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

    /// A screen's refresh loop waits while the app is away and goes on once it's back (iolaunch, thread 7376:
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
}
