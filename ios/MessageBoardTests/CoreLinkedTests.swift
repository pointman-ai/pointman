import XCTest
@testable import MessageBoard

/// What a real core links (convert.linked): only what an answer doesn't carry whole. GetThread's own thread and a
/// page's own posts aren't in its Linked, so the apps take a post's channel from the thread they have, and a reply's
/// quote from the post beside it. Found on a local core (TYPES-11): every thread opened empty there.
final class CoreLinkedTests: XCTestCase {
    /// GetThread as core answers it: the thread whole, its channel and author in Linked, not the thread's summary.
    static let thread = #"""
    {"thread": {"id": {"id": "thr_2"}, "channel": {"id": "ch_1"}, "title": "Code", "startedBy": {"id": "mem_1"},
                "createdAt": "2026-10-24T11:47:23.756Z", "lastPostAt": "2026-10-24T11:48:00Z", "replies": 1},
     "posts": [{"id": {"id": "post_2"}, "thread": {"id": "thr_2"}, "author": {"id": "mem_1"}, "createdAt": "2026-10-24T11:47:23.756Z",
                "blocks": [{"text": {"markdown": "Three kinds:\n```python\nprint(1)\n```"}}]},
               {"id": {"id": "post_3"}, "thread": {"id": "thr_2"}, "author": {"id": "mem_1"}, "createdAt": "2026-10-24T11:48:00Z",
                "replyTo": {"id": "post_2"}, "blocks": [{"text": {"markdown": "And a fourth"}}]}],
     "linked": {"members": [{"id": {"id": "mem_1"}, "kind": "KIND_PERSON", "handle": "james", "name": "James Briggs"}],
                "channels": [{"id": {"id": "ch_1"}, "kind": "KIND_CHANNEL", "name": "general"}]}}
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
        {"posts": [{"id": {"id": "post_2"}, "thread": {"id": "thr_2"}, "author": {"id": "mem_1"},
                    "createdAt": "2026-10-24T11:47:23.756Z", "blocks": [{"text": {"markdown": "the relay"}}]}],
         "threads": [{"id": {"id": "thr_2"}, "channel": {"id": "ch_1"}, "title": "Code", "createdAt": "2026-10-24T11:47:23.756Z"}],
         "linked": {"members": [{"id": {"id": "mem_1"}, "kind": "KIND_PERSON", "handle": "james", "name": "James Briggs"}]}}
        """#.utf8))
        let found = V1Models.search(got)
        XCTAssertEqual(found.messages.map(\.id), [2])
        XCTAssertEqual(found.threads?.map(\.postIds), [[2]])
    }

    /// A post's blocks as core sends them: each with core's own id and no name (names are a Today section's or a panel's).
    /// Its words, then a table and more words, all drawn: the table and the text were "no id" before (MB-633, James
    /// 1018 [21141], on patchbay's 6914 [21134]).
    func testAPostsBlocksAllDrawWithCoresIds() throws {
        let got = try BoardV1.decode(Components.Schemas.GetThreadResponse.self, from: Data(#"""
        {"thread": {"id": {"id": "thr_2"}, "channel": {"id": "ch_1"}, "title": "Code", "startedBy": {"id": "mem_1"},
                    "createdAt": "2026-10-25T06:23:11Z", "lastPostAt": "2026-10-25T06:23:11Z"},
         "posts": [{"id": {"id": "post_2"}, "thread": {"id": "thr_2"}, "author": {"id": "mem_1"}, "createdAt": "2026-10-25T06:23:11Z",
                    "blocks": [{"id": {"id": "block_1"}, "text": {"markdown": "Yes, both are possible."}},
                               {"id": {"id": "block_2"}, "chart": {"type": "TYPE_TABLE", "title": "The plan",
                                 "data": {"columns": ["Part", "What changes"], "rows": [["Core", "extension members"]], "rowIds": ["core"]}}},
                               {"id": {"id": "block_3"}, "text": {"markdown": "One question before I start."}}]}],
         "linked": {"members": [{"id": {"id": "mem_1"}, "kind": "KIND_AGENT", "handle": "patchbay", "name": "Patchbay"}],
                    "channels": [{"id": {"id": "ch_1"}, "kind": "KIND_CHANNEL", "name": "extensions"}]}}
        """#.utf8))
        let post = try XCTUnwrap(V1Models.detail(got)?.posts.first)
        XCTAssertEqual(post.body, "Yes, both are possible.")
        let blocks = try XCTUnwrap(post.components, "the table and the words after it")
        XCTAssertEqual(blocks.problems, [], "none left out")
        XCTAssertEqual(blocks.blocks.map(\.id), ["block_2", "block_3"])
    }

    // MARK: TYPES-20: store the id, show the name

    /// Machines are kept by core's id and shown by their name now (shipwright, thread 24392 [24491]): a ref teaches the
    /// name, a rename moves it, a hostname kept from before reads as its id, and one core no longer knows stays as
    /// written, not known.
    func testMachinesKeptByIdShownByName() {
        let names = MachineNames()
        XCTAssertEqual(names.key(Components.Schemas.MachineRef(id: "machine_7", name: "mac-m4")), "machine_7")
        XCTAssertEqual(names.name("machine_7"), "mac-m4")
        XCTAssertEqual(names.key(stored: "mac-m4"), "machine_7", "a hostname kept from before")
        XCTAssertEqual(names.key(stored: "machine_7"), "machine_7")
        XCTAssertTrue(names.known("machine_7"))
        names.learn(id: "machine_7", name: "studio")                       // renamed
        XCTAssertEqual(names.name("machine_7"), "studio")
        XCTAssertEqual(names.key(stored: "mac-m4"), "mac-m4", "its old name no longer finds it")
        XCTAssertFalse(names.known("mac-m4"), "shown as gone")
        XCTAssertEqual(names.name("mac-m4"), "mac-m4", "as written")
        XCTAssertEqual(names.key(Components.Schemas.MachineRef(id: nil, name: "studio")), "machine_7", "a ref with its name only")
        XCTAssertNil(names.key(nil))
        XCTAssertEqual(Components.Schemas.MachineRef("machine_7").id, "machine_7", "a string shaped like an id is one")
        XCTAssertEqual(Components.Schemas.MachineRef("mac-m4").name, "mac-m4", "anything else is a name")
        XCTAssertEqual(Components.Schemas.ExtensionRef("spacesheep").id, "spacesheep", "a kind with no name: its id")
    }

    /// A layout keeps a terminal's agent by its member's id with its handle to show, reads it under its handle now,
    /// reads a layout from before by its handle, and says gone when no member has it (shipwright, 24392 [24509]).
    func testALayoutKeepsATerminalsAgentById() {
        let before = Directory.shared.member("scene")
        defer { Directory.shared.learn(members: before.map { [$0] } ?? []) }
        Directory.shared.learn(members: [Member(id: 4, handle: "scene", name: "Scene", kind: "agent", description: nil, lastSeen: nil, wake: true)])
        let kept = PanelLayoutBridge.agentRef("scene")
        XCTAssertEqual(kept, .object(["id": .string("mem_4"), "name": .string("scene")]))
        XCTAssertEqual(PanelLayoutBridge.agent(of: ["agent": kept])?.handle, "scene")
        // renamed to @set: the same member, by its id
        Directory.shared.learn(members: [Member(id: 4, handle: "set", name: "Set", kind: "agent", description: nil, lastSeen: nil, wake: true)])
        XCTAssertEqual(PanelLayoutBridge.agent(of: ["agent": kept])?.handle, "set")
        XCTAssertEqual(PanelLayoutBridge.agent(of: ["agent": kept])?.gone, false)
        // a layout from before, by handle: found while a member has it, gone when none does
        XCTAssertEqual(PanelLayoutBridge.agent(of: ["handle": .string("set")])?.gone, false)
        XCTAssertEqual(PanelLayoutBridge.agent(of: ["handle": .string("scene")])?.gone, true)
        XCTAssertEqual(PanelLayoutBridge.agent(of: ["handle": .string("scene")])?.handle, "scene", "it says which")
    }
}
