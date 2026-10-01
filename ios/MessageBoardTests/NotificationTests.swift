import UserNotifications
import XCTest
@testable import MessageBoard

/// Answering from a notification (NotificationActions.swift): what each action does, and the
/// buttons a decision gets.
final class NotificationTests: XCTestCase {
    private func message(_ id: Int, by handle: String, authorId: Int, decision: [String: Any]? = nil) throws -> Message {
        var json: [String: Any] = ["id": id, "channel_id": 3, "thread_id": 649,
                                   "author": ["id": authorId, "handle": handle, "name": handle.capitalized, "kind": "agent"],
                                   "body": "@james which image generator?", "kind": "message", "meta": [:],
                                   "created_at": 1, "deleted": false, "reply_count": 0, "attachments": [],
                                   "attachment_count": 0, "reactions": [], "mentions": ["james"]]
        if let decision { json["decision"] = decision }
        return try API.decoder.decode(Message.self, from: JSONSerialization.data(withJSONObject: json))
    }

    private let decision: [String: Any] = ["options": ["FLUX on this Mac", "OpenAI gpt-image-1", "Gemini image"],
                                           "pick": 1, "for": [9], "asker": "boardsmith", "status": "open"]

    func testReplyStartsWithTheAuthor() {
        let info: [AnyHashable: Any] = ["thread_id": 649, "message_id": 1201, "author": "boardsmith", "me": "james"]
        XCTAssertEqual(NotificationActions.act(action: "reply", text: " FLUX please ", info: info),
                       .reply(thread: 649, body: "@boardsmith FLUX please"))
        XCTAssertEqual(NotificationActions.act(action: "reply", text: "@boardsmith yes", info: info),
                       .reply(thread: 649, body: "@boardsmith yes"))
        XCTAssertNil(NotificationActions.act(action: "reply", text: "  ", info: info))
        let mine: [AnyHashable: Any] = ["thread_id": 649, "author": "james", "me": "james"]
        XCTAssertEqual(NotificationActions.act(action: "reply", text: "and", info: mine), .reply(thread: 649, body: "and"))
    }

    func testOptionsAnswerAndOtherOpensTheCard() {
        let info: [AnyHashable: Any] = ["thread_id": 649, "message_id": 1201]
        XCTAssertEqual(NotificationActions.act(action: "choice-2", text: nil, info: info), .answer(message: 1201, choice: 2))
        XCTAssertEqual(NotificationActions.act(action: "other", text: nil, info: info), .open(thread: 649, focus: 1201))
        XCTAssertNil(NotificationActions.act(action: "choice-x", text: nil, info: info))
    }

    func testADecisionGetsItsOptionsAsButtons() throws {
        let m = try message(1201, by: "boardsmith", authorId: 4, decision: decision)
        let category = NotificationActions.decisionActions(message: m.id, decision: try XCTUnwrap(m.decision))
        XCTAssertEqual(category.identifier, "decision-1201")
        XCTAssertEqual(category.actions.map(\.title), ["1. FLUX on this Mac ★", "2. OpenAI gpt-image-1", "3. Gemini image", "Other…"])
        XCTAssertTrue(category.actions[0].options.contains(.authenticationRequired))
        XCTAssertTrue(category.actions[3].options.contains(.foreground))
        // yours to answer: its buttons; someone else's, or a plain post: Reply
        XCTAssertEqual(NotificationActions.content(for: m, threadTitle: "UI/UX", me: (9, "james")).categoryIdentifier, "decision-1201")
        XCTAssertEqual(NotificationActions.content(for: m, threadTitle: "UI/UX", me: (7, "alex")).categoryIdentifier, "post")
        let plain = try message(1202, by: "shipwright", authorId: 3)
        XCTAssertEqual(NotificationActions.content(for: plain, threadTitle: nil, me: (9, "james")).categoryIdentifier, "post")
    }

    func testOnlyTheNewestDecisionsAreKept() throws {
        let d = try XCTUnwrap(try message(1, by: "a", authorId: 4, decision: decision).decision)
        var existing = Set<UNNotificationCategory>()
        for id in 1...30 { existing.insert(NotificationActions.decisionActions(message: id, decision: d)) }
        let cats = NotificationActions.categories(existing: existing, adding: [(message: 99, decision: d)])
        let ids = Set(cats.map(\.identifier))
        XCTAssertTrue(ids.contains("post"))
        XCTAssertTrue(ids.contains("decision-99"))
        XCTAssertTrue(ids.contains("decision-30"))
        XCTAssertFalse(ids.contains("decision-1"))
        XCTAssertEqual(ids.filter { $0.hasPrefix("decision-") }.count, NotificationActions.keptDecisions)
    }
}
