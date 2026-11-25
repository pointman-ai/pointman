import XCTest
@testable import MessageBoard

/// The threads you follow and the iPhone's tabs (MB-972): what the Threads list shows, what's kept on this device, and where
/// each place is.
@MainActor
final class ThreadsAndTabsTests: XCTestCase {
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

    /// A tap anywhere on a row opens its thread: its words have no links to take it, and are otherwise as drawn.
    func testAFollowedThreadsWordsHaveNoLinks() {
        let body = "the plan is at https://example.com/plan, in [notes](https://example.com/notes)"
        let drawn = TextMemo.attributed(PostLinks.shorten(body))
        XCTAssertTrue(drawn.runs.contains { $0.link != nil }, "a post's own words have them")
        let words = ThreadFollowRow.words(body, me: nil)
        XCTAssertFalse(words.runs.contains { $0.link != nil })
        XCTAssertEqual(String(words.characters), String(drawn.characters))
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

    func testWhereAListThatIsntATabOpens() {
        let tabs = PhoneTabs(nil).tabs
        XCTAssertNil(PhoneTabs.host(of: .inbox, in: tabs), "a tab: itself")
        XCTAssertEqual(PhoneTabs.host(of: .needsYou, in: tabs), .board, "a row on Home")
        XCTAssertEqual(PhoneTabs.host(of: .today, in: tabs), .board)
        XCTAssertEqual(PhoneTabs.host(of: .mac, in: tabs), .you)
        XCTAssertNil(PhoneTabs.host(of: .mac, in: [.board, .inbox]), "neither Home nor You has it")
    }
}
