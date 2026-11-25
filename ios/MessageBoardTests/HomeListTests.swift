import XCTest
@testable import MessageBoard

/// The home list (MB-827; docs/dev/flatter-board.md): your groups with their channels, Channels and Direct messages, which
/// quiet channels wait behind "Show all", and what each change of yours does to your groups, as core does it. These hold
/// what the old sidebar's groups held (`app.sidebar.groups`, gone with MB-822): each channel once, an order kept, an id that
/// isn't there now left out.
final class HomeListTests: XCTestCase {
    private let now = Date(timeIntervalSince1970: 1_792_000_000)

    private func channel(_ id: Int, dm: Bool = false, days: Double = 0, unread: Int = 0, mentions: Int = 0) -> Channel {
        Channel(id: id, kind: dm ? "dm" : "channel", title: "c\(id)", createdAt: 1,
                lastPostAt: now.timeIntervalSince1970 - days * 86_400, unread: unread, mentions: mentions, joined: true)
    }

    private func group(_ id: Int, _ channels: [Int], folded: Bool = false) -> ChannelGroup {
        ChannelGroup(id: id, name: "g\(id)", channels: channels, folded: folded)
    }

    private func ids(_ parts: [HomePart]) -> [[Int]] { parts.map { $0.shown.map(\.id) } }

    // MARK: the parts

    /// Your groups in your order, each with its channels in its order; then Channels and Direct messages, newest post first.
    func testGroupsThenChannelsThenDirectMessages() {
        let parts = HomeList.parts([channel(3, days: 2), channel(12), channel(40), channel(41, days: 1), channel(8, dm: true)],
                                   groups: [group(2, [40, 12]), group(1, [])], now: now)
        XCTAssertEqual(parts.map(\.id), [.group(2), .group(1), .channels, .dms])
        XCTAssertEqual(ids(parts), [[40, 12], [], [41, 3], [8]])
        XCTAssertTrue(parts[1].isEmpty, "an empty group is there, to drag a channel into")
        XCTAssertEqual(parts.map(\.title), ["g2", "g1", "Channels", "Direct messages"])
    }

    /// A channel is in one part, once: the first group with it. One that isn't there now (left, archived) is left out.
    func testAChannelIsInOnePart() {
        let parts = HomeList.parts([channel(3), channel(12)], groups: [group(1, [12, 99, 12]), group(2, [12, 3])], now: now)
        XCTAssertEqual(ids(parts), [[12], [3], [], []])
    }

    /// A DM may be in a group; the rest are under Direct messages.
    func testADMInAGroup() {
        let parts = HomeList.parts([channel(8, dm: true), channel(9, dm: true)], groups: [group(1, [8])], now: now)
        XCTAssertEqual(ids(parts), [[8], [], [9]])
    }

    /// A channel with nothing new and no post in 7 days waits behind "Show all"; asked for all, every one shows where it
    /// is, and the part can show less again. One with something new never waits, nor one just put there.
    func testQuietChannelsWaitBehindShowAll() {
        let mine = [channel(1, days: 1), channel(2, days: 8), channel(3, days: 30, unread: 1), channel(4, days: 30, mentions: 1),
                    channel(5, days: 30)]
        let groups = [group(7, [5, 4, 3, 2, 1])]
        let some = HomeList.parts(mine, groups: groups, now: now)[0]
        XCTAssertEqual(some.shown.map(\.id), [4, 3, 1])
        XCTAssertEqual(some.more, 2)
        XCTAssertFalse(some.showingAll)
        XCTAssertFalse(some.isEmpty)
        let all = HomeList.parts(mine, groups: groups, all: [.group(7)], now: now)[0]
        XCTAssertEqual(all.shown.map(\.id), [5, 4, 3, 2, 1], "where they are in the group")
        XCTAssertEqual(all.more, 0)
        XCTAssertTrue(all.showingAll)
        XCTAssertEqual(HomeList.parts(mine, groups: groups, kept: [5], now: now)[0].shown.map(\.id), [5, 4, 3, 1], "just put there")
        let loud = HomeList.parts([channel(1)], groups: [group(7, [1])], all: [.group(7)], now: now)[0]
        XCTAssertFalse(loud.showingAll, "nothing to put away: no Show less")
    }

    /// A group's header counts what's new in all of its channels, the quiet ones too.
    func testAFoldedGroupCountsWhatsNew() {
        let part = HomeList.parts([channel(1, unread: 2), channel(2, unread: 3, mentions: 1)], groups: [group(7, [1, 2], folded: true)], now: now)[0]
        XCTAssertTrue(part.folded)
        XCTAssertEqual([part.unread, part.mentions], [5, 1])
    }

    /// One second line: what it's for, else its topic, else when its last post was.
    func testTheSecondLine() {
        var c = channel(1, days: 2)
        XCTAssertEqual(c.secondLine, Fmt.ago(c.lastPostAt))
        c.topic = "the first screen"
        XCTAssertEqual(c.secondLine, "the first screen")
        c.topic = ""
        XCTAssertEqual(c.secondLine, Fmt.ago(c.lastPostAt), "an empty topic is none")
        c.topic = "the first screen"
        c.item = ChannelItem(level: "task", ref: "MB-12", title: "Ship it")
        XCTAssertEqual(c.secondLine, "MB-12 · Ship it")
        c.item = ChannelItem(level: "project", ref: "MB", title: "")
        XCTAssertEqual(c.secondLine, "MB")
    }

    // MARK: what a change does

    func testFoldedRenamedAndDeleted() {
        let groups = [group(1, [12]), group(2, [])]
        XCTAssertEqual(GroupChange.fold(2, true).done(to: groups).map(\.folded), [false, true])
        XCTAssertEqual(GroupChange.rename(1, "Spark").done(to: groups).map(\.name), ["Spark", "g2"])
        let left = GroupChange.delete(1).done(to: groups)
        XCTAssertEqual(left.map(\.id), [2])
        XCTAssertEqual(ids(HomeList.parts([channel(12)], groups: left, now: now)), [[], [12], []], "its channels are in none")
        XCTAssertEqual(GroupChange.delete(9).done(to: groups), groups, "one that isn't there: nothing")
    }

    /// Into a group after a channel there, first, or last when that one has gone; out of the one it was in; and in none.
    func testMovedIntoAndOutOfGroups() {
        let groups = [group(1, [12, 40]), group(2, [3])]
        func moved(_ c: Int, to: Int?, after: Int? = nil) -> [[Int]] { GroupChange.move(c, to: to, after: after).done(to: groups).map(\.channels) }
        XCTAssertEqual(moved(40, to: 2), [[12], [40, 3]], "first")
        XCTAssertEqual(moved(40, to: 2, after: 3), [[12], [3, 40]])
        XCTAssertEqual(moved(12, to: 1, after: 40), [[40, 12], [3]], "in its own group")
        XCTAssertEqual(moved(3, to: nil), [[12, 40], []], "in none")
        XCTAssertEqual(moved(7, to: 2, after: 3), [[12, 40], [3, 7]], "from none")
        XCTAssertEqual(moved(12, to: 1, after: 12), [[12, 40], [3]], "after itself: nothing")
    }

    func testAGroupPlacedAfterAnother() {
        let groups = [group(1, []), group(2, []), group(3, [])]
        XCTAssertEqual(GroupChange.place(1, after: 3).done(to: groups).map(\.id), [2, 3, 1])
        XCTAssertEqual(GroupChange.place(3, after: 1).done(to: groups).map(\.id), [1, 3, 2])
        XCTAssertEqual(GroupChange.place(3, after: nil).done(to: groups).map(\.id), [3, 1, 2], "first")
        XCTAssertEqual(GroupChange.place(2, after: 2).done(to: groups).map(\.id), [1, 2, 3])
    }

    // MARK: a drag

    /// A channel drags as its link, a group as its own word; any other text dropped is nothing.
    func testWhatADragCarries() {
        XCTAssertEqual(HomeDrag(HomeDrag.channel(40).text), .channel(40))
        XCTAssertEqual(HomeDrag(HomeDrag.group(2).text), .group(2))
        XCTAssertEqual(HomeDrag.channel(40).text, Ref.channel(40).absoluteString, "a link, dropped in a reply box")
        for other in ["pointman://thread/40", "pointman://channel/40?post=9", "pointman://channel/x", "https://pointman.ai/channel/40",
                      "pointman-group:x", "40", ""] {
            XCTAssertNil(HomeDrag(other), other)
        }
    }

    func testDroppedAmongAPartsRows() {
        let groups = [group(1, [12, 40]), group(2, [3])]
        let parts = HomeList.parts([channel(12), channel(40), channel(3), channel(41)], groups: groups, now: now)
        let one = parts[0], rest = parts[2]
        XCTAssertEqual(HomeDrag.channel(3).dropped(on: one, at: 0, of: [12, 40], groups: groups), .move(3, to: 1, after: nil))
        XCTAssertEqual(HomeDrag.channel(3).dropped(on: one, at: 1, of: [12, 40], groups: groups), .move(3, to: 1, after: 12))
        XCTAssertNil(HomeDrag.channel(12).dropped(on: one, at: 1, of: [12, 40], groups: groups), "where it was")
        XCTAssertEqual(HomeDrag.channel(3).dropped(on: rest, at: 0, of: [41], groups: groups), .move(3, to: nil, after: nil), "out of its group")
        XCTAssertNil(HomeDrag.channel(41).dropped(on: rest, at: 0, of: [41], groups: groups), "in none already")
        XCTAssertEqual(HomeDrag.group(1).dropped(on: parts[1], at: 0, of: [3], groups: groups), .place(1, after: 2))
        XCTAssertEqual(HomeDrag.group(1).dropped(on: rest, at: 0, of: [41], groups: groups), .place(1, after: 2), "below them all: last")
        XCTAssertNil(HomeDrag.group(2).dropped(on: rest, at: 0, of: [41], groups: groups), "last already")
    }

    func testDroppedOnAHeader() {
        let groups = [group(1, [12]), group(2, [3]), group(3, [])]
        let parts = HomeList.parts([channel(12), channel(3)], groups: groups, now: now)
        XCTAssertEqual(HomeDrag.channel(12).dropped(onHeader: parts[1], above: true, groups: groups), .move(12, to: 2, after: nil), "first in it")
        XCTAssertEqual(HomeDrag.group(3).dropped(onHeader: parts[1], above: true, groups: groups), .place(3, after: 1))
        XCTAssertEqual(HomeDrag.group(3).dropped(onHeader: parts[0], above: true, groups: groups), .place(3, after: nil), "above the first")
        XCTAssertEqual(HomeDrag.group(1).dropped(onHeader: parts[1], above: false, groups: groups), .place(1, after: 2))
        let same = HomeDrag.group(2).dropped(onHeader: parts[0], above: false, groups: groups)
        XCTAssertEqual(same?.done(to: groups) ?? groups, groups, "below it already: nothing moves")
        let own = HomeDrag.group(2).dropped(onHeader: parts[1], above: true, groups: groups)
        XCTAssertEqual(own?.done(to: groups) ?? groups, groups, "on its own header: nothing moves")
    }
}

/// The home list's changes on their way to core (GroupsModel): shown at once, sent one at a time in the order made, and
/// taken back, saying why, when core doesn't take one.
@MainActor
final class GroupsModelTests: XCTestCase {
    private func makeModel(_ answer: @escaping @Sendable (String, String) -> (Int, Any)) -> (AppModel, Locked<[String]>) {
        let api = API(baseURL: URL(string: "https://home-\(UUID().uuidString).example")!, token: "mb_\(UUID().uuidString)")
        let asked = Locked<[String]>([])
        BoardV1.answer(api, with: StubTransport { method, path, _ in
            if path == Typed.mePath { return (200, Typed.json(Typed.me())) }
            asked.withLock { $0.append("\(method) \(path)") }
            let (status, body) = answer(method, path)
            return (status, Typed.json(body))
        })
        let model = AppModel(api: api)
        model.channels = [12, 40].map { Channel(id: $0, kind: "channel", title: "c\($0)", createdAt: 1, lastPostAt: 1, joined: true) }
        model.groups = [ChannelGroup(id: 1, name: "One", channels: [12], folded: false), ChannelGroup(id: 2, name: "Two", channels: [40], folded: false)]
        return (model, asked)
    }

    private func until(_ what: String, _ done: () -> Bool) async throws {
        for _ in 0..<60 where !done() { try await Task.sleep(for: .milliseconds(50)) }
        XCTAssertTrue(done(), "waited for \(what)")
    }

    func testChangesShowAtOnceAndGoInOrder() async throws {
        let (model, asked) = makeModel { _, path in
            path.hasSuffix(":move") ? (200, ["group": ["id": "grp_2", "name": "Two"]]) : (200, ["group": ["id": "grp_1", "name": "Spark"]])
        }
        let home = GroupsModel()
        home.change(.move(12, to: 2, after: 40), model)
        home.change(.rename(1, "Spark"), model)
        XCTAssertEqual(home.groups(model).map(\.channels), [[], [40, 12]], "at once")
        XCTAssertEqual(home.groups(model).map(\.name), ["Spark", "Two"])
        try await until("both") { home.pending.isEmpty }
        XCTAssertEqual(asked.withLock { $0 }, ["POST \(Typed.path("/channels/ch_12:move"))", "PATCH \(Typed.path("/groups/grp_1"))"])
        XCTAssertEqual(model.groups.map(\.channels), [[], [40, 12]], "and after")
        XCTAssertNil(model.notice)
    }

    func testAChangeCoreRefusesGoesAway() async throws {
        let (model, _) = makeModel { _, _ in (500, ["error": ["code": "internal", "message": "the database is busy"]]) }
        let home = GroupsModel()
        home.change(.delete(1), model)
        XCTAssertEqual(home.groups(model).map(\.id), [2])
        try await until("the refusal") { home.pending.isEmpty }
        XCTAssertEqual(home.groups(model).map(\.id), [1, 2], "back")
        XCTAssertTrue(model.notice?.hasPrefix("Couldn't delete it") == true, model.notice ?? "no notice")
    }

    /// Leaving a channel takes it off your list at once, and out of its group; refused, it's back where it was.
    func testLeavingAChannel() async throws {
        let (model, asked) = makeModel { _, _ in (200, [String: Any]()) }
        let home = GroupsModel()
        await home.leave(model.channels[0], model)
        XCTAssertEqual(model.channels.map(\.id), [40])
        XCTAssertEqual(model.groups.map(\.channels), [[], [40]])
        XCTAssertEqual(asked.withLock { $0 }, ["POST \(Typed.path("/channels/ch_12:leave"))"])
        let (refused, _) = makeModel { _, _ in (500, ["error": ["code": "internal", "message": "busy"]]) }
        await home.leave(refused.channels[0], refused)
        XCTAssertEqual(refused.channels.map(\.id), [12, 40], "back in its place")
        XCTAssertTrue(refused.notice?.hasPrefix("Couldn't leave it") == true, refused.notice ?? "no notice")
    }

    /// Joining from Browse puts it in your list; its group's yours to choose, so it's in none.
    func testJoiningAChannel() async throws {
        let (model, asked) = makeModel { _, _ in (200, ["channel": Typed.channel(77, name: "Relays"), "linked": Typed.linked()]) }
        let home = GroupsModel()
        try await home.join(77, model)
        XCTAssertEqual(asked.withLock { $0 }, ["POST \(Typed.path("/channels/ch_77:join"))"])
        XCTAssertEqual(model.channels.last?.title, "Relays")
        XCTAssertTrue(home.kept.contains(77), "shows however quiet it is")
    }
}
