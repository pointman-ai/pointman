import XCTest
@testable import MessageBoard

/// What the board's rows name besides what their tap opens, for their menus (MB-660; James, channel 22216 [22626]:
/// "every place in the ui that references an object, including in chat messages, should be clickable to go to that
/// thing"): a thread row, an inbox row, a channel row, a DM's header, agents at work and a post a file is on.
@MainActor
final class BoardRefsTests: XCTestCase {
    private func decode<T: Decodable>(_ type: T.Type, _ json: [String: Any]) throws -> T {
        try API.decoder.decode(T.self, from: JSONSerialization.data(withJSONObject: json))
    }

    private let loupe: [String: Any] = ["id": 5, "handle": "loupe", "name": "Loupe", "kind": "agent"]
    private let james: [String: Any] = ["id": 2, "handle": "james", "name": "James", "kind": "human"]

    private func attachment(_ id: Int, _ title: String) -> [String: Any] {
        ["asset": ["id": id, "path": "renders/\(title)", "title": title, "kind": "video", "project": ["slug": "p", "name": "P"],
                   "created_at": 1, "updated_at": 1, "version_count": 1, "open_notes": 0]]
    }

    private func message(body: String, attachments: [[String: Any]] = [], oldChannelTitle: String? = nil) throws -> Message {
        var m: [String: Any] = ["id": 1200, "channel_id": 3, "thread_id": 1018, "body": body, "author": loupe,
                                "kind": "message", "meta": [:], "created_at": 100, "deleted": false, "reply_count": 0,
                                "attachments": attachments, "attachment_count": attachments.count, "reactions": [],
                                "mentions": []]
        if let oldChannelTitle { m["channel_title"] = oldChannelTitle }
        return try decode(Message.self, m)
    }

    private func hosts(_ refs: [RefTarget]) -> [String] { refs.map { $0.url.host() ?? "" } }

    func testAChannelRowNamesItsPeopleItsLatestPostItsFilesAndItsLinks() throws {
        let t = try decode(Channel.self, [
            "id": 1018, "channel_id": 3, "title": "Bug reports", "author": james, "created_at": 1, "kind": "message",
            "last_post_id": 1200, "last_post_at": 100, "reply_count": 9, "unread": 0, "mentions": 0, "preview": "",
            "last_post": ["author": "loupe", "author_name": "Loupe", "body": "[MB-12](pointman://item/MB-12) is at https://example.com/a", "created_at": 100],
            "attachments": [attachment(77, "cut.mp4")], "attachment_count": 1])
        let refs = ChannelRow.refs(t)
        XCTAssertEqual(Array(refs.prefix(4).map(\.title)), ["Loupe", "James", "the latest post", "cut.mp4"])
        XCTAssertEqual(Array(refs.prefix(4).map(\.url)),
                       [Ref.member("loupe"), Ref.member("james"), Ref.post(1200, channel: 1018), Ref.asset(77)])
        XCTAssertEqual(Array(hosts(refs).dropFirst(4)), ["item", "example.com"], "the tasks and links in its last line")
    }

    func testAChannelStartedAndNotRepliedToHasNoLatestPost() throws {
        let t = try decode(Channel.self, [
            "id": 40, "channel_id": 3, "title": "Loft", "author": james, "created_at": 1, "kind": "message",
            "last_post_id": 40, "last_post_at": 1, "reply_count": 0, "unread": 0, "mentions": 0, "preview": "the loft",
            "attachments": [], "attachment_count": 0])
        XCTAssertEqual(ChannelRow.refs(t).map(\.url), [Ref.member("james")])
    }

    func oldTestAnInboxRowNamesItsAuthorChannelFilesAndLinks() throws {
        let item = InboxItem(why: "mention", message: try message(body: "https://example.com/a [MB-12](pointman://item/MB-12)", attachments: [attachment(9, "a.png")]),
                             unread: true)
        let board = try decode(oldChannel.self, ["id": 3, "name": "board-eng", "kind": "channel", "created_at": 1, "unread": 0,
                                              "last_read": 0, "mentions": 0, "title": "board-eng"])
        let refs = InboxRow.refs(item, in: [board])
        XCTAssertEqual(Array(refs.prefix(3).map(\.title)), ["Loupe", "#board-eng", "a.png"])
        XCTAssertEqual(refs[1].url, URL(string: "pointman://channel/3"))
        XCTAssertEqual(Array(hosts(refs).dropFirst(3)), ["example.com", "item"])
    }

    func testADMRowNamesTheOtherPersonAndTheLatestChannel() throws {
        let me = try decode(Member.self, james)
        let dm = try decode(oldChannel.self, ["id": 8, "kind": "dm", "created_at": 1, "unread": 0, "last_read": 0, "mentions": 0,
                                           "title": "James and Loupe", "members": [james, loupe],
                                           "latest_thread": ["id": 51, "title": "Loft lighting"]])
        let refs = oldChannelRow.refs(dm, me: me)
        XCTAssertEqual(refs.map(\.title), ["Loupe", "“Loft lighting”"])
        XCTAssertEqual(refs.map(\.url), [Ref.member("loupe"), Ref.channel(51)])
    }

    func testADMsHeaderLinksEachName() throws {
        let just = oldChannelHeader.just([try decode(Member.self, james), try decode(Member.self, loupe)])
        XCTAssertEqual(String(just.characters), "Just James and Loupe.")
        let links = just.runs.compactMap { run in run.link.map { (String(just[run.range].characters), $0) } }
        XCTAssertEqual(links.map(\.0), ["James", "Loupe"])
        XCTAssertEqual(links.map(\.1), [Ref.member("james"), Ref.member("loupe")])
    }

    func testAgentsAtWorkNameTheAgentAndItsRun() throws {
        let run = try decode(AgentRun.self, ["id": 812, "handle": "scene", "name": "Scene", "status": "running", "started_at": 1])
        XCTAssertEqual(WorkingRow.refs(run).map(\.url), [Ref.member("scene"), Ref.run("812")])
        XCTAssertEqual(WorkingRow.refs(run).last?.state, "running")
    }

    func oldTestAPostAFileIsOnNamesItsAuthorChannelAndLinks() throws {
        let refs = AssetDetailView.refs(try message(body: "see [MB-12](pointman://item/MB-12)", oldChannelTitle: "#youtube"))
        XCTAssertEqual(Array(refs.prefix(2).map(\.title)), ["Loupe", "#youtube"])
        XCTAssertEqual(hosts(refs), ["member", "channel", "item"])
    }
}
