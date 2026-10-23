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

    // MARK: what gets a banner (Banners; MB-547, James in thread 649 [16830])

    private func item(_ id: Int, why: String, alert: Bool?, unread: Bool = true) throws -> InboxItem {
        InboxItem(why: why, message: try message(id, by: "scene", authorId: 4), unread: unread, alert: alert)
    }

    /// Only what core marks `alert`: a mention, a DM, a post in your Needs you. Not an agent's reply to your post or a
    /// post in a side thread you follow, and nothing from a core that doesn't say; read or already notified, nothing.
    func testOnlyWhatCoreMarksAlertGetsABanner() throws {
        let page = [try item(20, why: "mention", alert: true), try item(19, why: "reply", alert: false),
                    try item(18, why: "side", alert: false), try item(17, why: "dm", alert: true),
                    try item(16, why: "needs", alert: true), try item(15, why: "mention", alert: true, unread: false),
                    try item(14, why: "reply", alert: nil), try item(9, why: "mention", alert: true)]
        XCTAssertEqual(Banners.posts(page, since: 10).map(\.id), [20, 17, 16])
    }

    /// A record blocked on you (a sign-in, a permission) or failed gets one banner as it is: new words or progress
    /// bring no other, a new kind or the record raised again does, and a done one gets none.
    func testARecordGetsOneBannerAsItIs() throws {
        let json = """
        {"needRecords": [
         {"id": {"value": "studio/sessions/scene/auth"}, "state": "STATE_BLOCKED", "kind": "KIND_AUTH", "app": "claude-code",
          "title": "Sign in to Claude", "version": "9", "alert": true, "updatedAt": "2026-10-21T07:00:00Z"},
         {"id": {"value": "studio/checks/render"}, "state": "STATE_DONE", "app": "cargo", "title": "cargo build", "version": "8",
          "updatedAt": "2026-10-21T06:59:00Z"},
         {"id": {"value": "nixos/terminals/term_9/root"}, "state": "STATE_ERROR", "app": "cargo", "title": "cargo test",
          "msg": "3 tests failed", "version": "7", "alert": true, "updatedAt": "2026-10-21T06:58:00Z"}]}
        """
        let records = (try BoardV1.decode(Components.Schemas.ListNeedRecordsResponse.self, from: Data(json.utf8)).needRecords ?? [])
            .compactMap { V1Models.needRecord($0, linked: .none) }
        XCTAssertEqual(records.map(\.alert), [true, false, true])
        let auth = "studio/sessions/scene/auth", failed = "nixos/terminals/term_9/root"
        XCTAssertEqual(Banners.records(records, told: [:]).map(\.id), [auth, failed])
        let told = Banners.told(records)
        XCTAssertEqual(Set(told.keys), [auth, failed])
        XCTAssertEqual(Banners.records(records, told: told), [])

        var reworded = records[0]
        reworded.msg = "the link's in the terminal"
        XCTAssertEqual(Banners.records([reworded], told: told), [])
        var asksMore = records[0]
        asksMore.kind = "permission"
        XCTAssertEqual(Banners.records([asksMore], told: told).map(\.id), [auth])
        XCTAssertEqual(Banners.records(records, told: Banners.told([records[2]])).map(\.id), [auth])   // raised again

        XCTAssertEqual(Banners.content(for: records[0]).title, "@scene on studio: sign in")
        XCTAssertEqual(Banners.content(for: records[0]).body, "Sign in to Claude")
        XCTAssertEqual(Banners.content(for: records[2]).title, "cargo on nixos: failed")
        XCTAssertEqual(Banners.content(for: records[2]).body, "cargo test · 3 tests failed")
    }
}
