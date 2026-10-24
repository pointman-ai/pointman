import HTTPTypes
import OpenAPIRuntime
import XCTest
@testable import MessageBoard

/// needs-ui-review's repros of markSeen's failure at bb708926 (thread 7940 [9372], ss-oai's [9381]: carried into the
/// fix): a seen lost after signing in to another board, and after an event cleared the record. An old completion
/// changes nothing on the new board (its list, seen state, notice, cache, or what it asks), and core's newer list
/// wins over the app's own copy. The control: the new board's own list once its GET answers.
@MainActor
final class NeedsRecordsRaceTests: XCTestCase {
    private let doneID = "agents/shipwright/deploy"

    private func event(_ json: [String: Any]) throws -> BoardV1.Event {
        var all: [String: Any] = ["at": "2026-10-13T09:00:00Z", "cursor": "ev_1", "workspace": "ws_1"]
        all.merge(json) { _, new in new }
        return try JSONDecoder().decode(BoardV1.Event.self, from: JSONSerialization.data(withJSONObject: all))
    }

    private var coreList: [Any] { (try? JSONSerialization.jsonObject(with: Data(NeedsRecordsTests.core.utf8))) as? [Any] ?? [] }

    /// DiskCache writes on its own queue: what's on disk once it has caught up (or 2 s on)
    private func cached(_ api: API?, has id: String) async throws -> [String] {
        var ids: [String] = []
        for _ in 0..<40 {
            ids = DiskCache(api: api)?.needsRecords()?.map(\.id) ?? []
            if ids.contains(id) { break }
            try await Task.sleep(for: .milliseconds(50))
        }
        return ids
    }

    private func board() -> (URL, String) {
        (URL(string: "https://review-\(UUID().uuidString.lowercased()).example")!, "mb_\(UUID().uuidString)")
    }

    /// A on screen, X (A's done record) dismissed, its POST slow and then lost; meanwhile the phone pairs with B,
    /// whose records GET fails (offline). Does A's X end up in B's Needs you and B's disk cache?
    func testFailedSeenAfterBoardSwitch() async throws {
        let (urlA, tokenA) = board(), (urlB, tokenB) = board()
        let apiA = API(baseURL: urlA, token: tokenA)
        let coreA = ReviewCore(records: NeedsRecordsTests.typed, seenDelay: 0.8, seenFails: true)
        BoardV1.answer(apiA, with: coreA)
        let coreB = ReviewCore(records: "{}")
        coreB.recordsFail = true
        BoardV1.answer(API(baseURL: urlB, token: tokenB), with: coreB)

        let model = AppModel(api: apiA)
        await model.loadNeedsRecords()
        let done = try XCTUnwrap(model.needsRecords.first { $0.id == doneID })

        let seeing = Task { await model.markSeen(done) }
        try await Task.sleep(for: .milliseconds(150))
        let pairing = Task { try await model.pair(url: urlB, token: tokenB, name: "review") }
        for _ in 0..<60 where model.api?.token != tokenB { try await Task.sleep(for: .milliseconds(25)) }
        XCTAssertEqual(model.api?.token, tokenB, "paired with B while A's seen was on its way")
        XCTAssertTrue(model.needsRecords.isEmpty, "B starts with none")
        await seeing.value

        let shown = model.needsRecords.map(\.id)
        let kept = try await cached(model.api, has: doneID)
        print("REVIEW-RACE switch: on \(model.api?.baseURL.host ?? "-") shown \(shown) cached \(kept) notice \(model.notice ?? "-")")
        print("REVIEW-RACE switch: B was asked \(coreB.sent)")
        XCTAssertFalse(coreB.sent.contains { $0.hasSuffix("/needRecords") }, "A's late failure asks nothing of B")
        XCTAssertNil(model.notice, "nor says anything on B")
        XCTAssertFalse(shown.contains(doneID), "board A's record shows on board B")
        XCTAssertFalse(kept.contains(doneID), "board A's record is in board B's disk cache")
        pairing.cancel()
    }

    /// X dismissed; core takes it off (the seen landed but its answer was lost, or the program went on) and says so in
    /// an event; then the POST fails and the follow-up GET fails too (offline). Does X come back?
    func testFailedSeenAfterAnEventClearedIt() async throws {
        let (url, token) = board()
        let api = API(baseURL: url, token: token)
        let core = ReviewCore(records: NeedsRecordsTests.typed, seenDelay: 0.8, seenFails: true)
        BoardV1.answer(api, with: core)
        let model = AppModel(api: api)
        await model.loadNeedsRecords()
        let done = try XCTUnwrap(model.needsRecords.first { $0.id == doneID })
        core.recordsFail = true

        let seeing = Task { await model.markSeen(done) }
        try await Task.sleep(for: .milliseconds(150))
        let without = coreList.filter { ($0 as? [String: Any])?["id"] as? String != doneID }
        model.apply([try event(["type": "needs_you.changed", "cursor": "ev_2", "needs_records": without])])
        XCTAssertFalse(model.needsRecords.contains { $0.id == doneID }, "core's newest list doesn't have it")
        await seeing.value

        let shown = model.needsRecords.map(\.id)
        let kept = try await cached(api, has: doneID)
        print("REVIEW-RACE event: shown \(shown) cached \(kept) notice \(model.notice ?? "-")")
        XCTAssertFalse(shown.contains(doneID), "a record core's newest event cleared is back")
        XCTAssertFalse(kept.contains(doneID), "and kept on disk")
    }

    /// Control: the same as the switch, but B's GET works. The follow-up GET replaces the list.
    func testControlSwitchWithWorkingGet() async throws {
        let (urlA, tokenA) = board(), (urlB, tokenB) = board()
        let apiA = API(baseURL: urlA, token: tokenA)
        BoardV1.answer(apiA, with: ReviewCore(records: NeedsRecordsTests.typed, seenDelay: 0.8, seenFails: true))
        BoardV1.answer(API(baseURL: urlB, token: tokenB), with: ReviewCore(records: "{}"))
        let model = AppModel(api: apiA)
        await model.loadNeedsRecords()
        let done = try XCTUnwrap(model.needsRecords.first { $0.id == doneID })
        let seeing = Task { await model.markSeen(done) }
        try await Task.sleep(for: .milliseconds(150))
        let pairing = Task { try await model.pair(url: urlB, token: tokenB, name: "review") }
        for _ in 0..<60 where model.api?.token != tokenB { try await Task.sleep(for: .milliseconds(25)) }
        await seeing.value
        print("REVIEW-RACE control: shown \(model.needsRecords.map(\.id))")
        XCTAssertTrue(model.needsRecords.isEmpty, "B's own (empty) list, once its GET answers")
        pairing.cancel()
    }

    // MARK: every way records come (ss-oai, [9388]): a page of events and the fallback refresh, across a sign-in

    private let otherList = #"[{"id": "nixos/health/disk", "state": "error", "title": "Disk nearly full", "version": 2, "updated_at": "2026-10-13T09:10:00Z"}]"#
    /// the same, as the typed ListNeedRecords answers it (events keep /v1's until TYPES-6)
    private let otherTyped = #"{"needRecords": [{"id": {"value": "nixos/health/disk"}, "state": "STATE_ERROR", "title": "Disk nearly full", "version": "2", "updatedAt": "2026-10-13T09:10:00Z"}]}"#

    /// A page of needs_you.changed with these records, as GET …/events answers
    private func page(_ records: [Any], next: String) -> String {
        let event: [String: Any] = ["type": "needs_you.changed", "at": "2026-10-13T09:20:00Z", "cursor": next, "workspace": "ws_1",
                                    "needs_records": records]
        return String(data: try! JSONSerialization.data(withJSONObject: ["items": [event], "next": next]), encoding: .utf8)!
    }

    private func until(_ what: String, seconds: Double = 5, _ done: () -> Bool) async throws {
        let end = Date().addingTimeInterval(seconds)
        while !done() {
            guard Date() < end else { return XCTFail("waited for \(what)") }
            try await Task.sleep(for: .milliseconds(20))
        }
    }

    private func cleanUp() {
        UserDefaults.standard.removeObject(forKey: "serverURL")
        UserDefaults.standard.removeObject(forKey: "deviceName")
        UserDefaults.standard.removeObject(forKey: "MBLiveEvents")
        Keychain.delete("token")
    }

    /// Board A's page of events, on its way while the app signs in to board B, comes after the sign-in: none of it
    /// is taken (its records, its cursor), and B's events start from B's own launch.
    func testAnEventPageFromTheBoardBeforeIsDropped() async throws {
        defer { cleanUp() }
        let (urlA, tokenA) = board(), (urlB, tokenB) = board()
        let a = API(baseURL: urlA, token: tokenA)
        let coreA = BoardCore(name: "a", records: NeedsRecordsTests.typed, pages: [page(coreList, next: "a_2")], held: ["/events"])
        let coreB = BoardCore(name: "b", records: otherTyped, held: ["/needRecords"])
        BoardV1.answer(a, with: coreA)
        BoardV1.answer(API(baseURL: urlB, token: tokenB), with: coreB)
        let model = AppModel(api: a)
        let following = Task { await model.followEvents() }
        try await until("A's events asked for") { coreA.sent.contains { $0.contains("/events?after=a_1") } }
        try await model.pair(url: urlB, token: tokenB, name: "race")
        coreA.release("/events")                                            // A's page comes now, on B
        try await Task.sleep(for: .milliseconds(400))
        XCTAssertFalse(model.needsRecords.contains { $0.id == doneID }, "A's records in B's list")
        XCTAssertEqual(model.needsYou, 0)
        try await until("B's own launch and records asked for") { coreB.sent.contains { $0.hasSuffix("/needRecords") } }
        let cachedEarly = DiskCache(api: model.api)?.needsRecords()?.map(\.id) ?? []
        XCTAssertFalse(cachedEarly.contains(doneID), "A's records in B's cache")
        coreB.release("/needRecords")
        try await until("B's records") { model.needsRecords.map(\.id) == ["nixos/health/disk"] }
        try await until("B's events") { coreB.sent.contains { $0.contains("/events?") } }
        let asked = coreB.sent.filter { $0.contains("/events?") }
        print("RACE events on B: \(asked)")
        XCTAssertTrue(asked.allSatisfy { $0.contains("after=b_1") }, "B's events from B's launch, never A's cursor: \(asked)")
        let kept = try await cached(model.api, has: doneID)
        XCTAssertFalse(kept.contains(doneID), "A's records kept in B's cache: \(kept)")
        following.cancel()
    }

    /// With live events off, the board's refresh brings the records: board A's, on their way while the app signs in
    /// to board B, come after it and are dropped.
    func testAFallbackRefreshFromTheBoardBeforeIsDropped() async throws {
        defer { cleanUp() }
        UserDefaults.standard.set(false, forKey: "MBLiveEvents")
        let (urlA, tokenA) = board(), (urlB, tokenB) = board()
        let a = API(baseURL: urlA, token: tokenA)
        let coreA = BoardCore(name: "a", records: NeedsRecordsTests.typed, held: ["/needRecords"])
        BoardV1.answer(a, with: coreA)
        BoardV1.answer(API(baseURL: urlB, token: tokenB), with: BoardCore(name: "b", records: otherTyped))
        let model = AppModel(api: a)
        let refreshing = Task { await model.refreshBoard() }
        try await until("A's records asked for") { coreA.sent.contains { $0.hasSuffix("/needRecords") } }
        try await model.pair(url: urlB, token: tokenB, name: "race")
        await model.loadNeedsRecords()
        XCTAssertEqual(model.needsRecords.map(\.id), ["nixos/health/disk"])
        coreA.release("/needRecords")
        await refreshing.value
        XCTAssertEqual(model.needsRecords.map(\.id), ["nixos/health/disk"], "A's answer came after B's list")
        XCTAssertEqual(model.needsYou, 1)
        let kept = try await cached(model.api, has: doneID)
        XCTAssertFalse(kept.contains(doneID), "A's records kept in B's cache: \(kept)")
    }

    /// The same, held earlier (ss-oai, [9392]): board A's refresh waits on its members, the app signs in to board B
    /// meanwhile, and only then asks A for the records. They're still A's, asked by A's refresh: dropped.
    func testAFallbackRefreshHeldBeforeItsRecordsIsDropped() async throws {
        defer { cleanUp() }
        UserDefaults.standard.set(false, forKey: "MBLiveEvents")
        let (urlA, tokenA) = board(), (urlB, tokenB) = board()
        let a = API(baseURL: urlA, token: tokenA)
        let coreA = BoardCore(name: "a", records: NeedsRecordsTests.typed, held: ["/members"])
        BoardV1.answer(a, with: coreA)
        BoardV1.answer(API(baseURL: urlB, token: tokenB), with: BoardCore(name: "b", records: otherTyped))
        let model = AppModel(api: a)
        XCTAssertTrue(model.members.isEmpty, "the refresh waits for the members first")
        let refreshing = Task { await model.refreshBoard() }
        try await until("A's members asked for") { coreA.sent.contains { $0.hasSuffix("/members") } }
        XCTAssertFalse(coreA.sent.contains { $0.hasSuffix("/needRecords") }, "A's records not asked for yet")
        try await model.pair(url: urlB, token: tokenB, name: "race")
        await model.loadNeedsRecords()
        XCTAssertEqual(model.needsRecords.map(\.id), ["nixos/health/disk"])
        coreA.release("/members")
        await refreshing.value
        XCTAssertTrue(coreA.sent.contains { $0.hasSuffix("/needRecords") }, "A's refresh went on to ask for its records")
        XCTAssertEqual(model.needsRecords.map(\.id), ["nixos/health/disk"], "A's records, asked after B's list")
        XCTAssertEqual(model.needsYou, 1)
        let kept = try await cached(model.api, has: doneID)
        XCTAssertFalse(kept.contains(doneID), "A's records kept in B's cache: \(kept)")
    }

    /// The fallback refresh's records, overtaken by an event core sent while they were on their way: the event's
    /// list stays.
    func testANewerEventDefeatsTheFallbackRefresh() async throws {
        defer { cleanUp() }
        UserDefaults.standard.set(false, forKey: "MBLiveEvents")
        let (url, token) = board()
        let api = API(baseURL: url, token: token)
        let core = BoardCore(name: "a", records: NeedsRecordsTests.typed, held: ["/needRecords"])
        BoardV1.answer(api, with: core)
        let model = AppModel(api: api)
        let refreshing = Task { await model.refreshBoard() }
        try await until("the records asked for") { core.sent.contains { $0.hasSuffix("/needRecords") } }
        model.apply([try event(["type": "needs_you.changed", "cursor": "a_2", "needs_records": Array(coreList.prefix(1))])])
        core.release("/needRecords")
        await refreshing.value
        XCTAssertEqual(model.needsRecords.map(\.id), ["mac-m4/terminals/term_42/id/build"], "the event's list, newer")
    }
}

/// A board for the events and refresh tests: you, your workspace and its launch (cursor `<name>_1`), the channels,
/// agents and inbox a refresh asks for, the records, and pages of events, in order (then it waits). A path holding one of
/// `held` waits until the test releases it.
private final class BoardCore: ClientTransport, @unchecked Sendable {
    private let lock = NSLock()
    private var log: [String] = []
    private var holding: Set<String>
    private var pages: [String]
    private let name: String
    private let records: String
    var sent: [String] { lock.withLock { log } }

    init(name: String, records: String, pages: [String] = [], held: Set<String> = []) {
        self.name = name
        self.records = records
        self.pages = pages
        holding = held
    }

    func release(_ part: String) { _ = lock.withLock { holding.remove(part) } }

    func send(_ request: HTTPRequest, body: HTTPBody?, baseURL: URL, operationID: String) async throws -> (HTTPResponse, HTTPBody?) {
        let full = baseURL.path + (request.path ?? "")
        let path = String(full.prefix { $0 != "?" })
        lock.withLock { log.append(full) }
        while let part = lock.withLock({ holding.first { path.hasSuffix($0) } }) {
            _ = part
            try await Task.sleep(for: .milliseconds(10))
        }
        let ok = { (json: String) in
            (HTTPResponse(status: .ok, headerFields: [.contentType: "application/json"]), HTTPBody(Data(json.utf8)))
        }
        switch path {
        case "/v1/me":
            return ok(#"{"id": "mem_9", "handle": "james", "name": "James", "kind": "human", "workspaces": [{"id": "ws_1", "slug": "aurelio", "name": "Aurelio", "role": "owner"}]}"#)
        case let p where p.hasSuffix("/launch"): return ok(#"{"cursor": "\#(name)_1"}"#)
        case let p where p.hasSuffix("/needRecords"): return ok(records)
        case let p where p.hasSuffix("/channels"): return ok("{}")
        case let p where p.hasSuffix("/agents"): return ok("{}")       // ListAgents, beside the members, which a refresh may hold
        case let p where p.hasSuffix("/inbox"): return ok("{}")
        case let p where p.hasSuffix("/events"):
            if let next = lock.withLock({ pages.isEmpty ? nil : pages.removeFirst() }) { return ok(next) }
            try await Task.sleep(for: .seconds(60))                          // nothing new: the long poll waits
            return ok(#"{"items": [], "next": "\#(name)_9"}"#)
        default:
            return (HTTPResponse(status: .notFound, headerFields: [.contentType: "application/json"]),
                    HTTPBody(Data(#"{"error": {"code": "not_found", "message": "no such route"}}"#.utf8)))
        }
    }
}

/// Core for these tests: you and your workspace, the records (or offline), and a seen that's slow and then lost.
private final class ReviewCore: ClientTransport, @unchecked Sendable {
    private let lock = NSLock()
    private var log: [String] = []
    private var failing = false
    private let records: String
    private let seenDelay: Double
    private let seenFails: Bool
    var sent: [String] { lock.withLock { log } }
    var recordsFail: Bool {
        get { lock.withLock { failing } }
        set { lock.withLock { failing = newValue } }
    }

    init(records: String, seenDelay: Double = 0, seenFails: Bool = false) {
        self.records = records
        self.seenDelay = seenDelay
        self.seenFails = seenFails
    }

    func send(_ request: HTTPRequest, body: HTTPBody?, baseURL: URL, operationID: String) async throws -> (HTTPResponse, HTTPBody?) {
        let path = baseURL.path + (request.path ?? "")
        lock.withLock { log.append("\(request.method.rawValue) \(path)") }
        let ok = { (status: Int, json: String) in
            (HTTPResponse(status: .init(code: status), headerFields: [.contentType: "application/json"]), HTTPBody(Data(json.utf8)))
        }
        if path.hasSuffix("/needRecords:acknowledge") {
            if seenDelay > 0 { try await Task.sleep(for: .seconds(seenDelay)) }
            if seenFails { throw URLError(.timedOut) }
            return ok(200, "{}")
        }
        if path.hasSuffix("/needRecords") {
            if recordsFail { throw URLError(.notConnectedToInternet) }
            return ok(200, records)
        }
        if path == "/v1/me" {
            return ok(200, #"{"id": "mem_9", "handle": "james", "name": "James", "kind": "human", "workspaces": [{"id": "ws_1", "slug": "aurelio", "name": "Aurelio", "role": "owner"}]}"#)
        }
        return ok(404, #"{"error": {"code": "not_found", "message": "no such route"}}"#)
    }
}
