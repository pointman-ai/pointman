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

    /// A post in a channel this app hasn't listed (a new channel, a new DM) asks for the channels.
    func testAPostInAChannelNotListedYetAsksForTheChannels() throws {
        let model = try model()
        model.apply([try event(["type": "post.created", "channel": "ch_3", "thread": "thr_9",
                                "counts": ["unread": 1, "mentions": 0, "inbox": 0]])])
        XCTAssertFalse(model.boardReloadWaiting)
        model.apply([try event(["type": "thread.created", "channel": "ch_8", "thread": "thr_20",
                                "counts": ["unread": 1, "mentions": 0, "inbox": 0]])])
        XCTAssertTrue(model.boardReloadWaiting)
    }

    /// Today's tasks done move with their items' events.
    func testItemEventsAreKeptForToday() throws {
        let model = try model()
        let item: [String: Any] = ["id": "item_5", "title": "Fix it", "kind": "item", "level": "task", "state": "Done",
                                   "category": "done", "rank": "a", "ready": true, "revision": 2, "project": "MB",
                                   "created_at": "2026-10-10T10:00:00Z", "updated_at": "2026-10-10T16:00:00Z",
                                   "closed_at": "2026-10-10T16:00:00Z"]
        model.apply([try event(["type": "item.updated", "item": item])])
        XCTAssertEqual(model.liveItems.map(\.id), ["item_5"])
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
