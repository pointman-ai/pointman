import XCTest
@testable import MessageBoard

/// What a real core links (convert.linked): only what an answer doesn't carry whole. GetThread's own thread and a
/// page's own posts aren't in its Linked, so the apps take a post's channel from the thread they have, and a reply's
/// quote from the post beside it. Found on a local core (TYPES-11): every thread opened empty there.
final class CoreLinkedTests: XCTestCase {
    /// GetThread as core answers it: the thread whole, its channel and author in Linked, not the thread's summary.
    static let thread = #"""
    {"thread": {"id": {"value": "thr_2"}, "channel": {"value": "ch_1"}, "title": "Code", "startedBy": {"value": "mem_1"},
                "createdAt": "2026-10-24T11:47:23.756Z", "lastPostAt": "2026-10-24T11:48:00Z", "replies": 1},
     "posts": [{"id": {"value": "post_2"}, "thread": {"value": "thr_2"}, "author": {"value": "mem_1"}, "createdAt": "2026-10-24T11:47:23.756Z",
                "blocks": [{"text": {"markdown": "Three kinds:\n```python\nprint(1)\n```"}}]},
               {"id": {"value": "post_3"}, "thread": {"value": "thr_2"}, "author": {"value": "mem_1"}, "createdAt": "2026-10-24T11:48:00Z",
                "replyTo": {"value": "post_2"}, "blocks": [{"text": {"markdown": "And a fourth"}}]}],
     "linked": {"members": [{"id": {"value": "mem_1"}, "kind": "KIND_PERSON", "handle": "james", "name": "James Briggs"}],
                "channels": [{"id": {"value": "ch_1"}, "kind": "KIND_CHANNEL", "name": "general"}]}}
    """#

    func testAThreadsPostsReadWithoutItsSummary() throws {
        let got = try BoardV1.decode(Components.Schemas.GetThreadResponse.self, from: Data(Self.thread.utf8))
        let detail = try XCTUnwrap(V1Models.detail(got))
        XCTAssertEqual(detail.posts.map(\.id), [2, 3], "both posts, in channel 1 as their thread is")
        XCTAssertEqual(detail.posts.map(\.channelId), [1, 1])
        XCTAssertEqual(detail.posts.first?.body, "Three kinds:\n```python\nprint(1)\n```")
        XCTAssertEqual(detail.posts.last?.replyQuote?.id, 2, "the quote from the post on the same page")
        XCTAssertEqual(detail.posts.last?.replyQuote?.handle, "james")
    }

    /// Search as core answers it: its threads whole, so its posts take their channel from them.
    func testSearchsPostsTakeTheirThreadsChannel() throws {
        let got = try BoardV1.decode(Components.Schemas.SearchPostsResponse.self, from: Data(#"""
        {"posts": [{"id": {"value": "post_2"}, "thread": {"value": "thr_2"}, "author": {"value": "mem_1"},
                    "createdAt": "2026-10-24T11:47:23.756Z", "blocks": [{"text": {"markdown": "the relay"}}]}],
         "threads": [{"id": {"value": "thr_2"}, "channel": {"value": "ch_1"}, "title": "Code", "createdAt": "2026-10-24T11:47:23.756Z"}],
         "linked": {"members": [{"id": {"value": "mem_1"}, "kind": "KIND_PERSON", "handle": "james", "name": "James Briggs"}]}}
        """#.utf8))
        let found = V1Models.search(got)
        XCTAssertEqual(found.messages.map(\.id), [2])
        XCTAssertEqual(found.threads?.map(\.postIds), [[2]])
    }
}
