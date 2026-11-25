import XCTest
@testable import MessageBoard

/// A /spawn or /despawn post draws its card again (MB-285; James, channel 649 [4406]): a typed post carries a Spawn
/// block, and the app reads it as the card's SpawnInfo, with who spawned it as the post's author.
final class SpawnCardTests: XCTestCase {
    private func post(_ spawn: [String: Any]?) throws -> Message {
        let p = Typed.post(901, channel: 868, author: 2, text: "/spawn helper codex studio", blocks: spawn.map { [["spawn": $0]] } ?? [])
        let linked = Typed.linked(members: [Typed.loupe, Typed.member(7, "helper")], channels: [Typed.channelSummary(868, oldChannel: 5)])
        return try XCTUnwrap(V1Models.message(try BoardV1.decode(V1Models.TypedPost.self, from: Typed.json(p)), activity: nil,
                                              linked: Linked(try BoardV1.decode(Components.Schemas.Linked.self, from: Typed.json(linked)))))
    }

    func testASpawnPostCarriesItsCard() throws {
        let m = try post(["agent": Typed.id("mem", 7), "client": "codex", "machine": ["name": "studio"], "folder": "~/Documents/x",
                          "state": "STATE_READY", "task": "Check the tests"])
        XCTAssertEqual(m.kind, "spawn")
        let card = try XCTUnwrap(m.spawn)
        // TYPES-11: the Spawn block has no label yet (its client's words and model, "Codex CLI"): the card says its client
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
}
