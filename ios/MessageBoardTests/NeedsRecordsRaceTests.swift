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
        let coreA = ReviewCore(records: NeedsRecordsTests.core, seenDelay: 0.8, seenFails: true)
        BoardV1.answer(apiA, with: coreA)
        let coreB = ReviewCore(records: "[]")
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
        XCTAssertFalse(coreB.sent.contains { $0.hasSuffix("/needs-you/records") }, "A's late failure asks nothing of B")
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
        let core = ReviewCore(records: NeedsRecordsTests.core, seenDelay: 0.8, seenFails: true)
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
        BoardV1.answer(apiA, with: ReviewCore(records: NeedsRecordsTests.core, seenDelay: 0.8, seenFails: true))
        BoardV1.answer(API(baseURL: urlB, token: tokenB), with: ReviewCore(records: "[]"))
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
        if path.hasSuffix("/seen") {
            if seenDelay > 0 { try await Task.sleep(for: .seconds(seenDelay)) }
            if seenFails { throw URLError(.timedOut) }
            return (HTTPResponse(status: .noContent), nil)
        }
        if path.hasSuffix("/needs-you/records") {
            if recordsFail { throw URLError(.notConnectedToInternet) }
            return ok(200, records)
        }
        if path == "/v1/me" {
            return ok(200, #"{"id": "mem_9", "handle": "james", "name": "James", "kind": "human", "workspaces": [{"id": "ws_1", "slug": "aurelio", "name": "Aurelio", "role": "owner"}]}"#)
        }
        return ok(404, #"{"error": {"code": "not_found", "message": "no such route"}}"#)
    }
}
