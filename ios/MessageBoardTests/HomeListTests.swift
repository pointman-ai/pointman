import XCTest
@testable import MessageBoard

/// The home list (MB-827): its parts, the changes to your groups as they show before core answers, the threads you follow
/// (MB-972) and the iPhone's tabs.
final class HomeListTests: XCTestCase {
    private let now = Date(timeIntervalSince1970: 10_000_000)
    private let day = 86_400.0

    private func channel(_ id: Int, daysAgo: Double, dm: Bool = false, unread: Int = 0, mentions: Int = 0) -> Channel {
        let at = now.timeIntervalSince1970 - daysAgo * day
        return Channel(id: id, kind: dm ? "dm" : "channel", title: "c\(id)", createdAt: at, lastPostAt: at, unread: unread, mentions: mentions, joined: true)
    }

    private var channels: [Channel] {
        [channel(1, daysAgo: 1), channel(2, daysAgo: 30), channel(3, daysAgo: 30, unread: 2), channel(4, daysAgo: 2),
         channel(5, daysAgo: 1, dm: true, unread: 1), channel(6, daysAgo: 9, dm: true), channel(7, daysAgo: 3)]
    }

    private let groups = [ChannelGroup(id: 1, name: "a", channels: [2, 1, 3, 99], folded: false),
                          ChannelGroup(id: 2, name: "b", channels: [], folded: true),
                          ChannelGroup(id: 3, name: "c", channels: [6], folded: false)]

    func testItsParts() {
        let parts = HomeList.parts(channels, groups: groups, now: now)
        XCTAssertEqual(parts.map(\.title), ["a", "b", "c", "Channels", "Direct messages"])
        XCTAssertEqual(parts[0].shown.map(\.id), [1, 3], "your order; a quiet channel waits, one that's gone isn't there")
        XCTAssertEqual(parts[0].more, 1)
        XCTAssertEqual(parts[0].unread, 2, "a folded header's count is all of its channels'")
        XCTAssertTrue(parts[1].isEmpty)
        XCTAssertTrue(parts[1].folded)
        XCTAssertFalse(parts[2].isEmpty, "a DM in a group, quiet: behind Show all")
        XCTAssertEqual(parts[3].shown.map(\.id), [4, 7], "in no group: the newest post first")
        XCTAssertEqual(parts[4].shown.map(\.id), [5], "the DMs that aren't in a group")
    }

    func testShowAllAndWhatYouJustPutThere() {
        let parts = HomeList.parts(channels, groups: groups, all: [.group(1), .channels], kept: [6], now: now)
        XCTAssertEqual(parts[0].shown.map(\.id), [2, 1, 3])
        XCTAssertTrue(parts[0].showingAll)
        XCTAssertFalse(parts[3].showingAll, "nothing quiet to put away again")
        XCTAssertEqual(parts[2].shown.map(\.id), [6])
    }

    func testChangesAsCoreDoesThem() {
        func after(_ c: GroupChange) -> [ChannelGroup] { c.done(to: groups) }
        XCTAssertEqual(after(.move(3, to: 1, after: nil))[0].channels, [3, 2, 1, 99], "first")
        XCTAssertEqual(after(.move(2, to: 1, after: 3))[0].channels, [1, 3, 2, 99])
        XCTAssertEqual(after(.move(1, to: nil, after: nil))[0].channels, [2, 3, 99], "in none")
        let move = GroupChange.move(1, to: 3, after: 6)
        XCTAssertEqual(move.done(to: after(move)), after(move), "done twice is done once: its event and its answer")
        XCTAssertEqual(after(move).flatMap(\.channels).filter { $0 == 1 }.count, 1, "in at most one group")
        XCTAssertEqual(after(.place(3, after: nil)).map(\.id), [3, 1, 2])
        XCTAssertEqual(after(.place(1, after: 3)).map(\.id), [2, 3, 1])
        XCTAssertEqual(after(.place(1, after: 1)), groups)
        XCTAssertEqual(after(.delete(1)).map(\.id), [2, 3])
        XCTAssertTrue(after(.fold(1, true))[0].folded)
        XCTAssertEqual(after(.rename(1, "z"))[0].name, "z")
    }

    func testTheSecondLine() {
        var c = channel(1, daysAgo: 1)
        XCTAssertEqual(c.secondLine, Fmt.ago(c.lastPostAt))
        c.topic = "What ships next"
        XCTAssertEqual(c.secondLine, "What ships next")
        c.item = ChannelItem(level: "task", ref: "MB-827", title: "The apps")
        XCTAssertEqual(c.secondLine, "MB-827 · The apps")
    }

    private func post(_ id: Int, at: Double) -> Message {
        Message(id: id, channelId: 9, author: nil, body: "p\(id)", kind: "message", meta: [:], createdAt: at, editedAt: nil, deleted: false,
                attachments: [], attachmentCount: 0, reactions: [], mentions: [])
    }

    private func follow(_ root: Int, latest: Int?, unread: Int = 0, done: Bool = false) -> ThreadFollow {
        ThreadFollow(root: post(root, at: Double(root)), channel: ChannelBrief(id: 9, title: "Planning", kind: "channel"),
                     latest: latest.map { post($0, at: Double($0)) }, unread: unread, done: done, reason: "replied")
    }

    func testFollowedThreadsAreNewestReplyFirstLessTheDone() {
        let follows = [follow(1, latest: 50, unread: 2), follow(2, latest: 90), follow(3, latest: 95, done: true), follow(4, latest: nil)]
        XCTAssertEqual(FollowedThreads.shown(follows, lines: [:]).map(\.id), [2, 1, 4])
        XCTAssertEqual(FollowedThreads.shown(follows, lines: [:], done: [2]).map(\.id), [1, 4], "done here, before core has it")
        // a reply since the list: its line says so first
        let line = ThreadInfo(count: 3, lastAt: 100, lastId: 100, people: [], unread: 1)
        let shown = FollowedThreads.shown(follows, lines: [4: line])
        XCTAssertEqual(shown.map(\.id), [4, 2, 1])
        XCTAssertEqual(shown[0].unread, 1)
        // an older line than the list's: the list's
        let old = ThreadInfo(count: 1, lastAt: 40, lastId: 40, people: [], unread: 0)
        XCTAssertEqual(FollowedThreads.shown(follows, lines: [1: old]).first { $0.id == 1 }?.unread, 2)
    }

    func testAFollowKeptOnThisDeviceReadsBack() throws {
        let f = follow(1, latest: 50, unread: 2)
        XCTAssertEqual(try JSONDecoder().decode([ThreadFollow].self, from: JSONEncoder().encode([f])), [f])
    }

    private func config(_ tabs: [String]) -> AppConfig { AppConfig(values: [PhoneTabs.key: .array(tabs.map(JSONValue.string))]) }

    func testThePhonesTabs() {
        XCTAssertEqual(PhoneTabs(nil).tabs, [.board, .threads, .inbox, .you], "the default")
        XCTAssertEqual(PhoneTabs(config(["inbox", "board", "inbox", "nope", "usage", "machines"])).tabs, [.inbox, .board, .mac],
                       "your order, each once; what isn't one, or the phone hasn't, left out")
        XCTAssertEqual(PhoneTabs(config([])).tabs, [.board])
        XCTAssertEqual(PhoneTabs(config(["usage"])).tabs, [.board])
        // the sidebar's own arrangement isn't the phone's
        XCTAssertEqual(PhoneTabs(AppConfig(values: [SidebarLayout.itemsKey: .array([.string("inbox")])])).tabs, [.board, .threads, .inbox, .you])
    }

    func testEveryPlaceIsATabOnHomeOrInYou() {
        for tabs: [Tab] in [PhoneTabs(nil).tabs, [.you, .today], [.board, .you, .needsYou, .projects]] {
            let rows = tabs.contains(.board) ? PhoneTabs.homeRows(tabs) : []
            let all = tabs + rows + PhoneTabs.places(tabs)
            XCTAssertEqual(Set(all).count, all.count, "once each: \(tabs)")
            XCTAssertEqual(Set(all), [.board, .today, .needsYou, .threads, .inbox, .projects, .mac, .workflows, .extensions, .pinned, .you])
        }
        XCTAssertEqual(PhoneTabs.homeRows(PhoneTabs(nil).tabs), [.today, .needsYou])
    }
}
