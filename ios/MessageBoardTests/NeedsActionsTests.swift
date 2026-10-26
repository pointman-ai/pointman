import HTTPTypes
import OpenAPIRuntime
import UserNotifications
import XCTest
@testable import MessageBoard

/// Mark Complete and Dismiss on Needs-you items (MB-616; James, thread 649 [18966]): each act's call (a post's done
/// with its reason; a done record's seen; any other record's dismiss), the Undo window before it, a failure putting it
/// back with core's words, a core without dismiss, and the banners' actions.
@MainActor
final class NeedsActionsTests: XCTestCase {
    private static let records = """
    {"needRecords": [
     {"id": {"value": "mac-m4/sessions/scene/permission"}, "state": "STATE_BLOCKED", "kind": "KIND_PERMISSION",
      "app": "claude-code", "title": "Bash", "msg": "rm -rf build?", "version": "6", "updatedAt": "2026-10-23T08:59:00Z"},
     {"id": {"value": "agents/shipwright/deploy"}, "state": "STATE_DONE", "title": "Deploy", "msg": "core is on 09d26b1a",
      "version": "4", "updatedAt": "2026-10-23T08:57:00Z"}
    ]}
    """

    private func post(_ id: Int, at: Double = 100) throws -> NeedsYouItem {
        let message: [String: Any] = ["id": id, "channel_id": 3, "thread_id": 649, "body": "@james which one?",
                                      "author": ["id": 4, "handle": "boardsmith", "name": "Boardsmith", "kind": "agent"],
                                      "kind": "message", "meta": [:], "created_at": at, "deleted": false, "reply_count": 0,
                                      "attachments": [], "attachment_count": 0, "reactions": [], "mentions": ["james"]]
        return try API.decoder.decode(NeedsYouItem.self, from: JSONSerialization.data(withJSONObject: [
            "kind": "question", "message": message, "thread": ["id": 649, "title": "UI/UX"],
            "channel": ["id": 3, "name": "board-eng", "kind": "channel"]]))
    }

    /// A model on a stand-in core with two posts and two records in its Needs you, its Undo `wait` long.
    private func makeModel(_ core: Core, wait: Duration = .milliseconds(150)) async throws -> AppModel {
        let api = API(baseURL: URL(string: "https://needs-\(UUID().uuidString).example")!, token: "mb_\(UUID().uuidString)")
        BoardV1.answer(api, with: core)
        let model = AppModel(api: api)
        model.needsUndoFor = wait
        model.keepNeedsYou([try post(1, at: 100), try post(2, at: 50)])
        await model.loadNeedsRecords()
        XCTAssertEqual(model.needsYou, 4)
        return model
    }

    /// Waits up to 3 s for `done`.
    private func until(_ what: String, _ done: () -> Bool) async throws {
        for _ in 0..<60 where !done() { try await Task.sleep(for: .milliseconds(50)) }
        XCTAssertTrue(done(), "waited for \(what)")
    }

    private func body(_ sent: Core.Sent?) throws -> [String: AnyHashable]? {
        guard let data = sent?.body, !data.isEmpty else { return nil }
        return try JSONSerialization.jsonObject(with: data) as? [String: AnyHashable]
    }

    // MARK: each act's call

    /// Mark Complete on a post: off the lists and the badge at once, then done with `complete`; it stays off.
    func testMarkCompleteOnAPostSendsDoneWithItsReason() async throws {
        let core = Core(records: Self.records)
        let model = try await makeModel(core)
        model.needs(.complete, .post(1))
        XCTAssertEqual(model.shownNeeds(model.needsYouCache ?? []).map(\.id), [2], "off at once")
        XCTAssertEqual(model.needsYou, 3, "and off the badge")
        XCTAssertEqual(model.needsPosts, 1, "and Today's")
        XCTAssertTrue(core.acts.isEmpty, "nothing yet: Undo is offered")
        try await until("the done") { !core.acts.isEmpty && model.needsPending.isEmpty }
        let sent = try XCTUnwrap(core.acts.first)
        XCTAssertEqual(sent.method, "POST")
        XCTAssertEqual(sent.path, Typed.path("/needsYou:clear"))
        XCTAssertEqual(try body(sent), ["post": ["value": "post_1"], "reason": "REASON_COMPLETE"])
        XCTAssertEqual(model.needsYouCache?.map(\.id), [2], "off core's list as the app has it")
        XCTAssertEqual(model.needsYou, 3)
        model.keepNeedsYou([try post(1, at: 100), try post(2, at: 50)])
        XCTAssertEqual(model.shownNeeds(model.needsYouCache ?? []).map(\.id), [2], "a list core sent before it took it")
        XCTAssertNil(model.notice)
    }

    /// Dismiss on a post: the same call, saying `dismissed`.
    func testDismissOnAPostSaysDismissed() async throws {
        let core = Core(records: Self.records)
        let model = try await makeModel(core)
        model.needs(.dismissed, .post(2))
        try await until("the done") { !core.acts.isEmpty && model.needsPending.isEmpty }
        XCTAssertEqual(core.acts.map(\.path), [Typed.path("/needsYou:clear")])
        XCTAssertEqual(try body(core.acts.first), ["post": ["value": "post_2"], "reason": "REASON_DISMISSED"])
        XCTAssertEqual(model.needsYou, 3)
    }

    /// Records against posts: a done record's either act is a seen, a blocked one's a dismiss, each with the version
    /// shown and its id one part of the path; a post's is a done. Each stays off once core has taken it, until a newer
    /// version.
    func testRecordsAgainstPosts() async throws {
        let core = Core(records: Self.records)
        let model = try await makeModel(core)
        let blocked = try XCTUnwrap(model.needsRecords.first { $0.state == "blocked" })
        let done = try XCTUnwrap(model.needsRecords.first(where: \.isDone))
        model.needs(.complete, .record(done))
        model.needs(.dismissed, .record(blocked))
        model.needs(.complete, .post(1))
        XCTAssertTrue(model.shownNeeds(model.needsRecords).isEmpty)
        XCTAssertEqual(model.needsYou, 1)
        try await until("three calls") { core.acts.count == 3 && model.needsPending.isEmpty }
        let paths = Set(core.acts.map(\.path))
        XCTAssertEqual(paths, [Typed.path("/needRecords:acknowledge"), Typed.path("/needRecords:dismiss"), Typed.path("/needsYou:clear")])
        XCTAssertEqual(try body(core.acts.first { $0.path.hasSuffix(":acknowledge") }),
                       ["record": ["value": "agents/shipwright/deploy"], "version": "4"])
        XCTAssertEqual(try body(core.acts.first { $0.path.hasSuffix(":dismiss") }),
                       ["record": ["value": "mac-m4/sessions/scene/permission"], "version": "6"])
        XCTAssertTrue(model.needsRecords.isEmpty, "both off as core has them")
        XCTAssertEqual(model.needsYou, 1)

        await model.loadNeedsRecords()                                     // core's answer from before it took them
        XCTAssertTrue(model.needsRecords.isEmpty)
        core.records = Self.records.replacingOccurrences(of: #""version": "6""#, with: #""version": "7""#)
        await model.loadNeedsRecords()
        XCTAssertEqual(model.needsRecords.map(\.id), [blocked.id], "it changed: shown again")
        XCTAssertEqual(model.needsYou, 2)
    }

    // MARK: the Undo window

    /// Nothing goes while Undo is offered; Undo puts it back, and nothing goes at all.
    func testUndoInTheWindowPutsItBackAndSendsNothing() async throws {
        let core = Core(records: Self.records)
        let model = try await makeModel(core, wait: .milliseconds(400))
        model.needs(.dismissed, .post(1))
        let pending = try XCTUnwrap(model.needsPending.first)
        XCTAssertTrue(pending.undoable)
        try await Task.sleep(for: .milliseconds(150))
        XCTAssertTrue(core.acts.isEmpty, "inside the window")
        model.undoNeeds(pending)
        XCTAssertEqual(model.shownNeeds(model.needsYouCache ?? []).map(\.id), [1, 2], "back at once")
        XCTAssertEqual(model.needsYou, 4)
        try await Task.sleep(for: .milliseconds(600))
        XCTAssertTrue(core.acts.isEmpty, "undone: nothing went")
        XCTAssertTrue(model.needsPending.isEmpty)
    }

    /// The call goes once the window's over, not before; a second act on the same item while it waits is nothing;
    /// once the call's on its way, Undo is too late.
    func testTheCallGoesWhenTheWindowsOver() async throws {
        let core = Core(records: Self.records, actWait: 0.4)
        let model = try await makeModel(core, wait: .milliseconds(500))
        model.needs(.complete, .post(1))
        model.needs(.dismissed, .post(1))
        XCTAssertEqual(model.needsPending.count, 1, "one act at a time")
        let pending = try XCTUnwrap(model.needsPending.first)
        try await Task.sleep(for: .milliseconds(250))
        XCTAssertTrue(core.acts.isEmpty, "half way")
        try await until("the done") { !core.acts.isEmpty }
        XCTAssertEqual(try body(core.acts.first)?["reason"], "REASON_COMPLETE", "the first act's")
        XCTAssertEqual(model.needsPending.first?.going, true, "on its way")
        model.undoNeeds(pending)
        XCTAssertEqual(model.shownNeeds(model.needsYouCache ?? []).map(\.id), [2], "too late to undo")
        try await until("its answer") { model.needsPending.isEmpty }
        XCTAssertEqual(model.shownNeeds(model.needsYouCache ?? []).map(\.id), [2], "it went")
    }

    /// From a banner: no Undo, the call at once.
    func testFromABannerItGoesAtOnce() async throws {
        let core = Core(records: Self.records)
        let model = try await makeModel(core, wait: .seconds(30))
        model.needs(.dismissed, .post(2), undo: false)
        XCTAssertFalse(try XCTUnwrap(model.needsPending.first).undoable)
        try await until("the done") { !core.acts.isEmpty && model.needsPending.isEmpty }
        XCTAssertEqual(try body(core.acts.first)?["reason"], "REASON_DISMISSED")
    }

    // MARK: failures

    /// Core doesn't take it: it's back where it was, the badge too, and the app says why in core's words.
    func testAFailurePutsItBackWithCoresWords() async throws {
        let core = Core(records: Self.records, actStatus: 409)
        let model = try await makeModel(core)
        let blocked = try XCTUnwrap(model.needsRecords.first { $0.state == "blocked" })
        model.needs(.dismissed, .record(blocked))
        XCTAssertEqual(model.needsYou, 3)
        try await until("the answer") { model.needsPending.isEmpty }
        XCTAssertEqual(model.shownNeeds(model.needsRecords).map(\.id), model.needsRecords.map(\.id))
        XCTAssertTrue(model.needsRecords.contains { $0.id == blocked.id }, "back")
        XCTAssertEqual(model.needsYou, 4)
        XCTAssertEqual(model.notice, "Couldn't dismiss it: version: newer than the record's")

        model.notice = nil
        model.needs(.complete, .post(1))
        try await until("the answer") { model.needsPending.isEmpty && model.notice != nil }
        XCTAssertEqual(model.shownNeeds(model.needsYouCache ?? []).map(\.id), [1, 2], "back")
        XCTAssertEqual(model.notice, "Couldn't mark it complete: version: newer than the record's")
    }

    /// Gone from core already (its own 404): it stays off, and nothing's said.
    func testGoneAlreadyStaysGone() async throws {
        let core = Core(records: Self.records, actStatus: 404)
        let model = try await makeModel(core)
        model.needs(.complete, .post(1))
        try await until("the answer") { model.needsPending.isEmpty }
        XCTAssertEqual(model.shownNeeds(model.needsYouCache ?? []).map(\.id), [2])
        XCTAssertNil(model.notice)
    }

    /// A core before release 45 has no dismiss (its route's 404): the record's back, the app says so, and from then on
    /// a blocked or failed record's menu says it can't be dismissed yet. A post and a done record still can.
    func testACoreWithoutDismissSaysSo() async throws {
        let core = Core(records: Self.records, dismissRoute: false)
        let model = try await makeModel(core)
        let blocked = try XCTUnwrap(model.needsRecords.first { $0.state == "blocked" })
        let done = try XCTUnwrap(model.needsRecords.first(where: \.isDone))
        XCTAssertTrue(model.canAct(on: .record(blocked)), "not known yet")
        model.needs(.dismissed, .record(blocked))
        try await until("the answer") { model.needsPending.isEmpty }
        XCTAssertTrue(model.needsRecords.contains { $0.id == blocked.id }, "back")
        XCTAssertTrue(model.recordDismissMissing)
        XCTAssertFalse(model.canAct(on: .record(blocked)))
        XCTAssertEqual(model.notice, "This board can't dismiss blocked or failed ones yet: it needs updating.")
        let sent = core.acts.count
        model.needs(.complete, .record(blocked))
        XCTAssertTrue(model.needsPending.isEmpty, "nothing to do")
        XCTAssertEqual(core.acts.count, sent)
        XCTAssertTrue(model.canAct(on: .record(done)))
        XCTAssertTrue(model.canAct(on: .post(1)))
    }

    // MARK: where it shows

    /// A post's own menu in a thread offers the acts only while it's in your Needs you.
    func testAPostsMenuOffersThemWhileItsInNeedsYou() async throws {
        let core = Core(records: Self.records)
        let model = try await makeModel(core)
        XCTAssertEqual(model.needsItem(post: 1), .post(1))
        XCTAssertNil(model.needsItem(post: 99))
        model.needs(.dismissed, .post(1))
        XCTAssertNil(model.needsItem(post: 1), "on its way off")
    }

    /// Today's Waiting on you cards are posts by id; any other id isn't one.
    func testTodaysCardsArePosts() {
        XCTAssertEqual(NeedsTarget(card: "post_18966"), .post(18966))
        XCTAssertNil(NeedsTarget(card: "todo_3"))
        XCTAssertEqual(NeedsTarget(entry: "post_12"), .post(12))
        XCTAssertNotNil(NeedsTarget(entry: "record:mac-m4/x"))
        XCTAssertNil(NeedsTarget(entry: "approval:apr_1"))
    }

    /// The Mac's keys: ⌘↩ and ⌘⌫ in the needs place.
    func testTheKeys() {
        XCTAssertEqual(Keys.shared.action("needs.complete")?.defaults.map(\.description), ["cmd+enter"])
        XCTAssertEqual(Keys.shared.action("needs.dismiss")?.defaults.map(\.description), ["cmd+delete"])
        XCTAssertEqual(Keys.shared.action("needs.dismiss")?.place, "needs")
        XCTAssertEqual(NeedsAct(key: "needs.complete"), .complete)
        XCTAssertEqual(NeedsAct(key: "needs.dismiss"), .dismissed)
        XCTAssertNil(NeedsAct(key: "list.done"))
    }

    // MARK: banners

    /// A banner's two actions stand for the act on its post or its record, at the version it showed.
    func testABannersActions() {
        let record = NeedRecord(id: "mac-m4/sessions/scene/permission", state: "blocked", version: 6, updatedAt: 1)
        let info = NeedsBanner.info(record) as [AnyHashable: Any]
        let picked = NeedsBanner.act(action: "needs-dismissed", info: info)
        XCTAssertEqual(picked?.0, .dismissed)
        XCTAssertEqual(picked?.1, .record(id: record.id, version: 6, done: false))
        let onPost = NeedsBanner.act(action: "needs-complete", info: ["message_id": NSNumber(value: 18966), "thread_id": 649])
        XCTAssertEqual(onPost?.0, .complete)
        XCTAssertEqual(onPost?.1, .post(18966))
        XCTAssertNil(NeedsBanner.act(action: "reply", info: info))
        XCTAssertEqual(info["need"] as? String, record.id, "tapping it still opens Needs you")
    }

    /// Tapping a record's banner opens what it's about (MB-660): its button's board link (a terminal), else its thread;
    /// a web page stays on its button, and with neither it's Needs you still. Its acts' keys stay.
    func testABannerOpensWhatItsAbout() {
        var record = NeedRecord(id: "mac-m4/sessions/scene/permission", state: "blocked", version: 6, updatedAt: 1)
        XCTAssertNil(BackgroundRefresh.info(record)["link"])
        XCTAssertNil(BackgroundRefresh.info(record)["thread_id"], "Needs you")
        XCTAssertEqual(BackgroundRefresh.info(record)["need"] as? String, record.id)
        record.thread = 649
        XCTAssertEqual(BackgroundRefresh.info(record)["thread_id"] as? Int, 649)
        record.action = NeedAction(label: "Sign in", open: "https://github.com/login/device")
        XCTAssertNil(BackgroundRefresh.info(record)["link"], "a page opens from its button")
        XCTAssertEqual(BackgroundRefresh.info(record)["thread_id"] as? Int, 649)
        record.action = NeedAction(label: "Open the terminal", open: "pointman://terminal/term_42")
        XCTAssertEqual(BackgroundRefresh.info(record)["link"] as? String, "pointman://terminal/term_42")
        XCTAssertNil(BackgroundRefresh.info(record)["thread_id"], "its button's link, as the button opens it")
        let info = BackgroundRefresh.info(record) as [AnyHashable: Any]
        XCTAssertEqual(NeedsBanner.act(action: "needs-complete", info: info)?.1, .record(id: record.id, version: 6, done: false))
    }

    /// The iPhone's categories: a post in Needs you has Reply, Mark Complete and Dismiss; a record both; a post that
    /// isn't in it only Reply.
    func testTheCategories() throws {
        let all = NotificationActions.categories(existing: [], adding: [])
        let post = try XCTUnwrap(all.first { $0.identifier == NeedsBanner.postCategory })
        XCTAssertEqual(post.actions.map(\.title), ["Reply", "Mark Complete", "Dismiss"])
        let record = try XCTUnwrap(all.first { $0.identifier == NeedsBanner.recordCategory })
        XCTAssertEqual(record.actions.map(\.identifier), ["needs-complete", "needs-dismissed"])
        XCTAssertEqual(all.first { $0.identifier == NotificationActions.postCategory }?.actions.map(\.title), ["Reply"])
    }
}

/// A stand-in core: the records, and each act's answer (done, seen, dismiss), every act's request kept.
private final class Core: ClientTransport, @unchecked Sendable {
    struct Sent { let method: String; let path: String; let body: Data }
    private let lock = NSLock()
    private var log: [Sent] = []
    private var _records: String
    private let actStatus: Int
    private let dismissRoute: Bool
    /// how long an act's answer takes (seconds)
    private let actWait: Double
    /// the acts' requests (done, seen, dismiss), oldest first
    var acts: [Sent] { lock.withLock { log.filter { !$0.path.hasSuffix("/needRecords") && $0.path != Typed.mePath } } }
    var records: String {
        get { lock.withLock { _records } }
        set { lock.withLock { _records = newValue } }
    }

    /// `dismissRoute` false: a core before release 45, which answers dismiss as a route it hasn't got
    init(records: String, actStatus: Int = 204, dismissRoute: Bool = true, actWait: Double = 0) {
        _records = records
        self.actStatus = actStatus
        self.dismissRoute = dismissRoute
        self.actWait = actWait
    }

    func send(_ request: HTTPRequest, body: HTTPBody?, baseURL: URL, operationID: String) async throws -> (HTTPResponse, HTTPBody?) {
        let data = body == nil ? Data() : try await Data(collecting: body!, upTo: 1 << 20)
        let path = baseURL.path + (request.path ?? "")
        lock.withLock { log.append(Sent(method: request.method.rawValue, path: path, body: data)) }
        let act = path.hasSuffix("/needsYou:clear") || path.hasSuffix("/needRecords:acknowledge") || path.hasSuffix("/needRecords:dismiss")
        if act, actWait > 0 { try await Task.sleep(for: .seconds(actWait)) }
        let (status, answer): (Int, String) = switch path {
        case Typed.mePath: (200, #"{"me": {"id": {"value": "mem_9"}, "handle": "james", "name": "James", "kind": "KIND_PERSON", "workspaces": [{"id": {"value": "ws_1"}, "slug": "aurelio", "name": "Aurelio", "role": "ROLE_OWNER"}]}}"#)
        case let p where p.hasSuffix("/needRecords"): (200, records)
        case let p where p.hasSuffix(":dismiss") && !dismissRoute: (404, #"{"error": {"code": "not_found", "message": "Not Found"}}"#)
        case _ where act && actStatus == 204: (200, "{}")
        case _ where act && actStatus == 404: (404, #"{"error": {"code": "not_found", "message": "no such record of yours"}}"#)
        case _ where act: (actStatus, #"{"error": {"code": "conflict", "message": "version: newer than the record's"}}"#)
        default: (404, #"{"error": {"code": "not_found", "message": "no such route"}}"#)
        }
        return (HTTPResponse(status: .init(code: status), headerFields: [.contentType: "application/json"]), HTTPBody(Data(answer.utf8)))
    }
}
