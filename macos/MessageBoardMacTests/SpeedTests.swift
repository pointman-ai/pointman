import AppKit
import SwiftUI
import XCTest
@testable import Message_Board

/// MB-307/MB-310: requests tallied by route, and a sent post shown once.
@MainActor
final class SpeedTests: XCTestCase {
    func testRoutesFoldTheirIds() {
        let route = { (s: String) in Requests.route(URL(string: "https://board.example" + s)) }
        XCTAssertEqual(route("/v1/workspaces/ws_1/threads/thr_649/posts?after=3"), "/v1/workspaces/{id}/threads/{id}/posts")
        XCTAssertEqual(route("/v1/workspaces/ws_1/posts/post_31877/actions/2"), "/v1/workspaces/{id}/posts/{id}/actions/{id}")
        XCTAssertEqual(route("/v1/workspaces/ws_1/telemetry"), "/v1/workspaces/{id}/telemetry")
        XCTAssertEqual(route("/api/threads/2255"), "/api/threads/{id}")
        XCTAssertEqual(route("/v1/workspaces/ws_1/machines/mac_m4"), "/v1/workspaces/{id}/machines/mac_m4")
    }

    private func message(_ id: Int, by author: Int, _ body: String) -> Message {
        let json: [String: Any] = ["id": id, "channel_id": 3, "thread_id": 5, "author": ["id": author, "handle": "james", "name": "James", "kind": "human"],
                                   "body": body, "kind": "message", "meta": [:], "created_at": 1_791_400_000, "deleted": false,
                                   "reply_count": 0, "attachments": [], "attachment_count": 0, "reactions": [], "mentions": []]
        return try! API.decoder.decode(Message.self, from: JSONSerialization.data(withJSONObject: json))
    }

    func testYourPostArrivingFirstLeavesTheOutbox() {
        let model = AppModel(api: API(baseURL: URL(string: "http://127.0.0.1:9")!, token: ""))
        model.me = try! API.decoder.decode(Member.self, from: JSONSerialization.data(withJSONObject:
            ["id": 9, "handle": "james", "name": "James", "kind": "human"]))
        _ = model.queue("on it", files: [], in: 5)
        _ = model.queue("on it", files: [], in: 5)
        let other = model.queue("something else", files: [], in: 5)
        model.settleOutbox(5, with: [message(1, by: 7, "on it")])            // someone else's: stays
        XCTAssertEqual(model.outbox[5]?.count, 3)
        model.settleOutbox(5, with: [message(2, by: 9, "on it\n")])          // yours, from the stream: one goes
        XCTAssertEqual(model.outbox[5]?.map(\.body), ["on it", "something else"])
        XCTAssertEqual(model.outbox[5]?.last?.id, other)
    }
}

/// MB-308: which posts of a real thread are slow to draw. Local only: it reads a copy of a thread's
/// disk cache at /tmp/loupe-649.json (skipped where there's none).
@MainActor
final class RealThreadDrawTests: XCTestCase {
    func testWhichPostsAreSlowToDraw() throws {
        let path = ProcessInfo.processInfo.environment["MB_THREAD_JSON"] ?? "/tmp/loupe-649.json"
        guard let data = FileManager.default.contents(atPath: path) else { throw XCTSkip("no \(path)") }
        let detail = try JSONDecoder().decode(ThreadDetail.self, from: data)
        let model = AppModel()
        let posts = Array(detail.posts.suffix(50))
        _ = PostFixtures.timeToDraw(Array(posts.prefix(3)), lazy: true, model: model)        // warm up
        var each: [(Double, Message)] = []
        for m in posts { each.append((PostFixtures.timeToDraw([m], lazy: false, model: model), m)) }
        for (ms, m) in each.sorted(by: { $0.0 > $1.0 }).prefix(8) {
            print(String(format: "DRAW %.0f ms post %d: %@", ms, m.id, PerfDrawn.thread(m.id, [m])))
        }
        print(String(format: "DRAW all 50, lazy: %.0f ms", PostFixtures.timeToDraw(posts, lazy: true, model: model)))
    }
}
