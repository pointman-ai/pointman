import XCTest
@testable import MessageBoard

/// A /spawn or /despawn post draws its card again (MB-285; James, channel 649 [4406]): a typed post carries a Spawn
/// block, and the app reads it as the card's SpawnInfo, with who spawned it as the post's author.
final class SpawnCardTests: XCTestCase {
    private func post(_ spawn: [String: Any]?) throws -> Message {
        let p = Typed.post(901, channel: 868, author: 2, text: "/spawn helper codex studio", blocks: spawn.map { [["spawn": $0]] } ?? [])
        let linked = Typed.linked(members: [Typed.loupe, Typed.member(7, "helper")], channels: [Typed.channelSummary(868)])
        return try XCTUnwrap(V1Models.message(try BoardV1.decode(V1Models.TypedPost.self, from: Typed.json(p)), activity: nil,
                                              linked: Linked(try BoardV1.decode(Components.Schemas.Linked.self, from: Typed.json(linked)))))
    }

    func testASpawnPostCarriesItsCard() throws {
        let m = try post(["agent": Typed.id("mem", 7), "harness": "codex", "machine": ["name": "studio"], "folder": "~/Documents/x",
                          "state": "STATE_READY", "task": "Check the tests"])
        XCTAssertEqual(m.kind, "spawn")
        let card = try XCTUnwrap(m.spawn)
        // TYPES-11: the Spawn block has no label yet (its harness's words and model, "Codex CLI"): the card says its harness
        XCTAssertEqual(card, SpawnInfo(handle: "helper", type: "codex", label: nil, machine: "studio",
                                       dir: "~/Documents/x", status: "ready", by: "loupe", note: nil, task: "Check the tests"))
    }

    func testOnlyWhatCoreSendsAndOnlyOnASpawnPost() throws {
        let failed = try XCTUnwrap(try post(["agent": Typed.id("mem", 7), "state": "STATE_FAILED", "note": "no such machine"]).spawn)
        XCTAssertEqual(failed.status, "failed")
        XCTAssertEqual(failed.note, "no such machine")
        XCTAssertNil(failed.machine)
        let plain = try post(nil)
        XCTAssertNil(plain.spawn, "no card: the post's text is drawn")
        XCTAssertEqual(plain.kind, "message")
        XCTAssertEqual(plain.body, "/spawn helper codex studio")
    }

    // MARK: live state (MB-1152's Spawn.live)

    func testLiveComesFromTheBlockAndIsAbsentWhenUnspecified() throws {
        let working = try XCTUnwrap(try post(["agent": Typed.id("mem", 7), "state": "STATE_READY", "live": "LIVE_NEEDS_YOU"]).spawn)
        XCTAssertEqual(working.live, "needs_you")
        XCTAssertEqual(working.look.text, "Needs you")
        let old = try XCTUnwrap(try post(["agent": Typed.id("mem", 7), "state": "STATE_READY"]).spawn)
        XCTAssertNil(old.live, "an older core: no live")
        XCTAssertEqual(old.look.text, "Ready", "drawn from its state alone, as today")
    }

    func testEachLiveStateHasItsLook() {
        func look(_ status: String, _ live: String? = nil) -> SpawnLook {
            SpawnInfo(handle: "gtmcontent", status: status, live: live).look
        }
        XCTAssertEqual(look("ready", "working").text, "Working")
        XCTAssertEqual(look("ready", "working").dot, .pulse)
        XCTAssertEqual(look("ready", "needs_you").dot, .solid)
        XCTAssertEqual(look("ready", "online").dot, .solid)
        XCTAssertEqual(look("ready", "idle").dot, .ring)
        XCTAssertEqual(look("ready", "offline").dot, .ring)
        XCTAssertTrue(look("ready", "offline").muted)
        XCTAssertEqual(look("despawned").dot, .none)
        XCTAssertTrue(look("despawned").muted)
        XCTAssertTrue(look("despawned").despawned, "its weight and face come from the flag, not the word")
        XCTAssertFalse(look("ready", "offline").despawned)
        XCTAssertEqual(look("failed").text, "Couldn't start")
        XCTAssertEqual(look("spawning").text, "Spawning…")
        XCTAssertEqual(SpawnInfo(handle: "x", status: "setup", setup: .init(approvals: nil, who: ["@james"])).look.text, "Waiting on @james")
    }

    // MARK: the roster (SPEC §2)

    private static let loupe = Member(id: 2, handle: "loupe", name: "Loupe", kind: "agent", description: nil, lastSeen: nil, wake: nil)
    private static let james = Member(id: 9, handle: "james", name: "James", kind: "human", description: nil, lastSeen: nil, wake: nil)

    private func spawn(_ id: Int, _ handle: String, by: Member = loupe, at: Double, inThread: Int? = nil, replies: Int = 0,
                       machine: String = "mac-m4", task: String? = nil) -> Message {
        let info = SpawnInfo(handle: handle, type: "claude", label: "Claude Code", machine: machine, dir: "~/agents/\(handle)",
                             status: "ready", by: by.handle, task: task, live: "working")
        var meta: [String: JSONValue] = [:]
        meta["spawn"] = try! JSONDecoder().decode(JSONValue.self, from: JSONEncoder().encode(info))
        var m = Message(id: id, channelId: 649, author: by, body: "", kind: "spawn", meta: meta, createdAt: at, editedAt: nil,
                        deleted: false, attachments: [], attachmentCount: 0, reactions: [], mentions: [])
        m.inThread = inThread
        if replies > 0 { m.thread = ThreadInfo(count: replies, lastAt: nil, lastId: nil, people: [], unread: 0) }
        return m
    }

    private func said(_ id: Int, by: Member = james, at: Double, inThread: Int? = nil) -> Message {
        var m = Message(id: id, channelId: 649, author: by, body: "words", kind: "message", meta: [:], createdAt: at, editedAt: nil,
                        deleted: false, attachments: [], attachmentCount: 0, reactions: [], mentions: [])
        m.inThread = inThread
        return m
    }

    func testConsecutiveSpawnsByOneAuthorWithinTenMinutesAreOneRoster() {
        let posts = [spawn(1, "a", at: 0), spawn(2, "b", at: 300), said(3, by: Self.loupe, at: 320, inThread: 1), spawn(4, "c", at: 900),
                     spawn(5, "d", at: 1600),                       // 11:40 after c: a roster of its own
                     said(6, at: 1700), spawn(7, "e", at: 1710),    // a top-level post between: a new roster
                     spawn(8, "f", by: Self.james, at: 1720)]       // someone else's: a new roster
        let rows = PostEntry.rows(posts, firstUnread: 4)
        XCTAssertEqual(rows.map(\.id), [1, 3, 5, 6, 7, 8], "the run's later spawns go in its first's roster; a reply shown in the channel comes after it")
        XCTAssertEqual(rows[0].roster?.map(\.id), [1, 2, 4])
        XCTAssertTrue(rows[0].firstUnread, "its first unread is in the roster: the new-posts line goes above it")
        XCTAssertTrue(rows[0].showHeader, "a roster has its author's line")
        XCTAssertEqual(rows[2].roster?.map(\.id), [5], "one spawn alone is a roster of one")
        XCTAssertNil(rows[3].roster)
        XCTAssertEqual(rows[4].roster?.map(\.id), [7])
        XCTAssertEqual(rows[5].roster?.map(\.id), [8])
        XCTAssertTrue(rows[3].showHeader, "the post after a roster has its header back")
    }

    func testAJumpToALaterSpawnLandsOnItsRoster() {
        let posts = [said(1, at: 0), spawn(2, "a", at: 10), spawn(3, "b", at: 20), said(4, by: Self.loupe, at: 25, inThread: 2),
                     spawn(5, "c", at: 30), said(6, at: 40)]
        XCTAssertEqual(PostEntry.drawn(3, in: posts), 2, "a later spawn has no row: its roster's")
        XCTAssertEqual(PostEntry.drawn(5, in: posts), 2)
        XCTAssertEqual(PostEntry.drawn(2, in: posts), 2)
        XCTAssertEqual(PostEntry.drawn(4, in: posts), 4, "a reply shown in the channel keeps its own row")
        XCTAssertEqual(PostEntry.drawn(6, in: posts), 6)
        XCTAssertEqual(PostEntry.drawn(99, in: posts), 99, "one not loaded yet: itself")
    }

    func testASpawnInAThreadIsNotARoster() {
        let rows = PostEntry.rows([said(1, at: 0), spawn(2, "a", at: 10, inThread: 1)], firstUnread: nil)
        XCTAssertNil(rows[1].roster)
    }

    func testTheHeaderCountsInWordsToNineThenDigits() {
        XCTAssertEqual(SpawnRoster.header(1), "spawned an agent")
        XCTAssertEqual(SpawnRoster.header(2), "spawned two agents")
        XCTAssertEqual(SpawnRoster.header(6), "spawned six agents")
        XCTAssertEqual(SpawnRoster.header(9), "spawned nine agents")
        XCTAssertEqual(SpawnRoster.header(10), "spawned 10 agents")
        XCTAssertEqual(SpawnRoster.header(24), "spawned 24 agents")
    }

    func testWhatTheyShareGoesInTheHeaderElseEachRowSaysItsOwn() throws {
        let same = [spawn(1, "a", at: 0, task: "Read BRIEF.md first\nthen more"), spawn(2, "b", at: 1)].compactMap(\.spawn)
        let infos = same.map { var i = $0; i.dir = "~/agents/sgtm-198"; return i }
        let shared = try XCTUnwrap(SpawnRoster.shared(infos))
        XCTAssertEqual(shared, "Claude Code on mac-m4 · ~/agents/sgtm-198")
        XCTAssertEqual(SpawnRoster.second(infos[0], shared: shared)?.text, "Read BRIEF.md first", "its task's first line")
        XCTAssertEqual(SpawnRoster.second(infos[0], shared: shared)?.task, true)
        XCTAssertNil(SpawnRoster.second(infos[1], shared: shared), "no task: no second line")
        let mixed = [spawn(1, "a", at: 0), spawn(2, "b", at: 1, machine: "nixos")].compactMap(\.spawn)
        XCTAssertNil(SpawnRoster.shared(mixed))
        XCTAssertEqual(SpawnRoster.second(mixed[1], shared: nil)?.text, "Claude Code on nixos · ~/agents/b")
    }

    func testThreeFoldedThenPagesOfTen() {
        XCTAssertEqual(SpawnRoster.shown(6, open: false, page: 0), 0..<3)
        XCTAssertEqual(SpawnRoster.shown(2, open: false, page: 0), 0..<2)
        XCTAssertEqual(SpawnRoster.shown(6, open: true, page: 0), 0..<6)
        XCTAssertEqual(SpawnRoster.shown(24, open: true, page: 0), 0..<10)
        XCTAssertEqual(SpawnRoster.shown(24, open: true, page: 2), 20..<24)
        XCTAssertEqual(SpawnRoster.shown(24, open: true, page: 9), 20..<24, "past the end: the last page")
        XCTAssertEqual(SpawnRoster.pages(24), 3)
        XCTAssertEqual(SpawnRoster.range(0..<10, of: 24), "1–10 of 24")
        XCTAssertEqual(SpawnRoster.range(20..<24, of: 24), "21–24 of 24")
    }

    /// A List block with `limit` and `page` (EXT-231) pages with the roster's maths, folded to its own `limit` and in
    /// pages of its own `page`: limit 3 and page 10 is the roster's own.
    func testAListPagesWithItsOwnLimitAndPage() {
        for n in [0, 1, 3, 4, 10, 11, 24, 100] {
            for p in 0..<12 {
                XCTAssertEqual(SpawnRoster.shown(n, open: p % 2 == 0, page: p / 2, folded: 3, size: 10),
                               SpawnRoster.shown(n, open: p % 2 == 0, page: p / 2), "\(n) rows, page \(p / 2)")
            }
        }
        XCTAssertEqual(SpawnRoster.shown(24, open: false, page: 0, folded: 5, size: 7), 0..<5)
        XCTAssertEqual(SpawnRoster.shown(24, open: true, page: 0, folded: 5, size: 7), 0..<7)
        XCTAssertEqual(SpawnRoster.shown(24, open: true, page: 3, folded: 5, size: 7), 21..<24)
        XCTAssertEqual(SpawnRoster.shown(24, open: true, page: -1, folded: 5, size: 7), 0..<7, "before the start: the first page")
        XCTAssertEqual(SpawnRoster.shown(0, open: true, page: 2, folded: 3, size: 10), 0..<0, "nothing: no rows, no crash")
        XCTAssertEqual(SpawnRoster.pages(24, size: 7), 4)
        XCTAssertEqual(SpawnRoster.pages(21, size: 7), 3)
        XCTAssertEqual(SpawnRoster.pages(0, size: 7), 1)
        XCTAssertEqual(SpawnRoster.pages(100, size: 100), 1)
    }

    func testVoiceOverReadsTheAgentItsStateAndReplies() throws {
        let info = try XCTUnwrap(spawn(1, "gtmcontent", at: 0).spawn)
        XCTAssertEqual(SpawnRoster.spoken(info, replies: 4), "gtmcontent, Working, 4 replies")
        XCTAssertEqual(SpawnRoster.spoken(info, replies: 1), "gtmcontent, Working, 1 reply")
        XCTAssertEqual(SpawnRoster.spoken(info, replies: 0), "gtmcontent, Working")
    }
}
