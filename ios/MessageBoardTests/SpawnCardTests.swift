import XCTest
@testable import MessageBoard

/// A /spawn or /despawn post draws its card again (MB-285; James, thread 649 [4406]): /v1 posts carry `spawn`
/// (core's SpawnOut), and the app reads it as the card's SpawnInfo.
final class SpawnCardTests: XCTestCase {
    private func post(_ spawn: String?, kind: String = "spawn") throws -> Message {
        let json = """
        {"id": "post_901", "thread": "thr_868", "channel": "ch_5", "kind": "\(kind)",
         "author": {"id": "mem_2", "handle": "loupe", "name": "Loupe", "kind": "agent"},
         "text": "/spawn helper codex studio", "created_at": "2026-10-18T06:30:00Z"\(spawn.map { ", \"spawn\": \($0)" } ?? "")}
        """
        return try XCTUnwrap(V1Models.message(try JSONDecoder().decode(BoardV1.Post.self, from: Data(json.utf8))))
    }

    func testASpawnPostCarriesItsCard() throws {
        let m = try post("""
        {"handle": "helper", "type": "codex", "label": "Codex CLI", "machine": "studio", "dir": "~/Documents/x",
         "status": "ready", "by": "loupe", "task": "Check the tests", "note": null}
        """)
        let card = try XCTUnwrap(m.spawn)
        XCTAssertEqual(card, SpawnInfo(handle: "helper", type: "codex", label: "Codex CLI", machine: "studio",
                                       dir: "~/Documents/x", status: "ready", by: "loupe", note: nil, task: "Check the tests"))
    }

    func testOnlyWhatCoreSendsAndOnlyOnASpawnPost() throws {
        let failed = try XCTUnwrap(try post(#"{"handle": "helper", "status": "failed", "note": "no such machine"}"#).spawn)
        XCTAssertEqual(failed.status, "failed")
        XCTAssertEqual(failed.note, "no such machine")
        XCTAssertNil(failed.machine)
        XCTAssertNil(try post(nil).spawn, "no card: the post's text is drawn")
        XCTAssertNil(try post(#"{"handle": "helper", "status": "ready"}"#, kind: "message").spawn, "a card only on a spawn post")
    }
}
