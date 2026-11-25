import XCTest
@testable import MessageBoard

/// What the board's rows name besides what their tap opens, for their menus (MB-660; James, channel 22216 [22626]:
/// "every place in the ui that references an object, including in chat messages, should be clickable to go to that
/// thing"): a channel's row, a DM's row, an inbox row, a DM's header, agents at work and a post a file is on.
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

    private func message(body: String, attachments: [[String: Any]] = [], channelTitle: String? = nil) throws -> Message {
        var m: [String: Any] = ["id": 1200, "channel_id": 1018, "body": body, "author": loupe,
                                "kind": "message", "meta": [:], "created_at": 100, "deleted": false,
                                "attachments": attachments, "attachment_count": attachments.count, "reactions": [],
                                "mentions": []]
        if let channelTitle { m["channel_title"] = channelTitle }
        return try decode(Message.self, m)
    }

    private func hosts(_ refs: [RefTarget]) -> [String] { refs.map { $0.url.host() ?? "" } }

    private func channel(_ id: Int, _ title: String, kind: String = "channel", more: [String: Any] = [:]) throws -> Channel {
        var c: [String: Any] = ["id": id, "kind": kind, "title": title, "created_at": 1, "last_post_at": 100, "post_count": 1,
                                "unread": 0, "mentions": 0, "joined": true]
        c.merge(more) { _, new in new }
        return try decode(Channel.self, c)
    }

    func testAChannelRowNamesItsPeopleItsLatestPostAndItsLinks() throws {
        let c = try channel(1018, "Bug reports", more: [
            "author": james, "last_post_id": 1200, "post_count": 9,
            "last_post": ["author": "loupe", "author_name": "Loupe", "body": "[MB-12](pointman://item/MB-12) is at https://example.com/a", "created_at": 100]])
        let refs = ChannelRow.refs(c, me: nil)
        XCTAssertEqual(Array(refs.prefix(3).map(\.title)), ["Loupe", "James", "the latest post"])
        XCTAssertEqual(Array(refs.prefix(3).map(\.url)),
                       [Ref.member("loupe"), Ref.member("james"), Ref.post(1200, channel: 1018)])
        XCTAssertEqual(Array(hosts(refs).dropFirst(3)), ["item", "example.com"], "the tasks and links in its last line")
    }

    func testAChannelWithNoPostsHasNoLatestPost() throws {
        XCTAssertEqual(ChannelRow.refs(try channel(40, "Loft", more: ["author": james, "post_count": 0]), me: nil).map(\.url),
                       [Ref.member("james")])
    }

    /// A channel's only post is its latest one, whatever its id (an old channel's first post has its channel's own number).
    func testAChannelsFirstPostIsItsLatestToo() throws {
        let c = try channel(40, "Loft", more: ["author": james, "last_post_id": 40, "last_post": [
            "author": "james", "author_name": "James", "body": "the loft", "created_at": 1]])
        XCTAssertTrue(ChannelRow.refs(c, me: nil).map(\.url).contains(Ref.post(40, channel: 40)))
    }

    func testAnInboxRowNamesItsAuthorChannelFilesAndLinks() throws {
        let item = InboxItem(why: "mention", message: try message(body: "https://example.com/a [MB-12](pointman://item/MB-12)", attachments: [attachment(9, "a.png")]),
                             unread: true)
        let refs = InboxRow.refs(item, in: [try channel(1018, "Bug reports")])
        XCTAssertEqual(Array(refs.prefix(3).map(\.title)), ["Loupe", "“Bug reports”", "a.png"])
        XCTAssertEqual(refs[1].url, URL(string: "pointman://channel/1018"))
        XCTAssertEqual(Array(hosts(refs).dropFirst(3)), ["example.com", "item"])
    }

    func testADMRowNamesTheOtherPerson() throws {
        let me = try decode(Member.self, james)
        let refs = ChannelRow.refs(try channel(8, "Loupe", kind: "dm", more: ["members": [james, loupe]]), me: me)
        XCTAssertEqual(refs.map(\.title), ["Loupe"])
        XCTAssertEqual(refs.map(\.url), [Ref.member("loupe")])
    }

    func testADMsHeaderLinksEachName() throws {
        let just = ChannelHeader.just([try decode(Member.self, james), try decode(Member.self, loupe)])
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

    func testAPostAFileIsOnNamesItsAuthorChannelAndLinks() throws {
        let refs = AssetDetailView.refs(try message(body: "see [MB-12](pointman://item/MB-12)", channelTitle: "YouTube"))
        XCTAssertEqual(Array(refs.prefix(2).map(\.title)), ["Loupe", "“YouTube”"])
        XCTAssertEqual(refs[1].url, Ref.channel(1018))
        XCTAssertEqual(hosts(refs), ["member", "channel", "item"])
    }
}
