import XCTest
@testable import MessageBoard

/// Today's words (Support/Today.swift): what needs you, who's working, and each line of the day so far.
final class TodayTests: XCTestCase {
    func testRingsCountWhatTheySay() {
        var day = TodayState()
        XCTAssertEqual(day.needsDetail, "nothing")
        XCTAssertEqual(day.busy, 0)
        day.machines = 2
        day.machinesOnline = 1
        XCTAssertEqual(day.machinesOnline, 1)
    }

    /// Requests (MB-73) count on their own.
    func testNeedsSaysWhatKind() throws {
        func need(_ kind: String, _ id: Int) throws -> NeedsYouItem {
            let m: [String: Any] = ["id": id, "channel_id": 1, "thread_id": 1, "body": "?", "kind": "message", "meta": [:],
                                    "created_at": 0, "deleted": false, "reply_count": 0, "attachments": [],
                                    "attachment_count": 0, "reactions": [], "mentions": []]
            return NeedsYouItem(kind: kind, message: try API.decoder.decode(Message.self, from: JSONSerialization.data(withJSONObject: m)),
                                thread: ThreadRef(id: 1, title: nil), channel: ChannelBrief(id: 1, name: "general", kind: "channel"))
        }
        var day = TodayState()
        day.needs = [try need("decision", 1), try need("request", 2)]
        XCTAssertEqual(day.needsDetail, "decision, request")
        day.needs += [try need("request", 3), try need("question", 4)]
        XCTAssertEqual(day.needsDetail, "1 decision, 2 requests, 1 question")
        XCTAssertEqual(try need("request", 5).label, "Request")
    }

    func testHeadlinesArePlain() {
        XCTAssertEqual(TodayState.headline("✅ **Inbox keeps Needs you on top** (abc123)\nmore"), "Inbox keeps Needs you on top (abc123)")
        XCTAssertEqual(TodayState.headline("@james which image generator for avatars?"), "which image generator for avatars?")
        XCTAssertEqual(TodayState.headline("@loupe, @patchbay: on it."), "on it.")
        XCTAssertEqual(TodayState.headline("The apps doc: https://github.com/jamescalam/message-board/blob/main/docs/dev/apps.md"),
                       "The apps doc: apps.md · message-board")
    }

    /// MB-27: a result can lead with @mentions or bold before its ✅; other posts aren't results.
    func testResultsAreFoundHoweverTheyStart() {
        XCTAssertTrue(TodayState.isResult("✅ Fixed: the box"))
        XCTAssertTrue(TodayState.isResult("@james ✅ the Mac's node is on main"))
        XCTAssertTrue(TodayState.isResult("**✅ Fixed:** a sent reply"))
        XCTAssertTrue(TodayState.isResult("@james, @pm: ✅ done"))
        XCTAssertFalse(TodayState.isResult("On it (loupe): ✅ later"), "a ✅ further along isn't a result")
        XCTAssertFalse(TodayState.isResult("@james which one? ✅"))
        XCTAssertFalse(TodayState.isResult(""))
    }

    /// MB-27: tasks closed since midnight count, newest first; dropped ones and older ones don't.
    func testClosedTasksSinceMidnight() throws {
        let midnight = Calendar.current.startOfDay(for: .now).timeIntervalSince1970
        func task(_ ref: String, _ category: String, closed: Double?) throws -> BoardV1.Item {
            let at = closed.map { ISO8601DateFormatter().string(from: Date(timeIntervalSince1970: $0)) }
            let json: [String: Any] = ["id": "item_\(ref)", "ref": ref, "level": "task", "kind": "task", "title": ref,
                                       "state": category == "done" ? "Done" : "Canceled", "category": category,
                                       "rank": "a", "ready": false, "revision": 1, "created_at": "2026-10-01T00:00:00Z",
                                       "updated_at": "2026-10-01T00:00:00Z", "closed_at": at as Any]
            return try JSONDecoder().decode(BoardV1.Item.self, from: JSONSerialization.data(withJSONObject: json.compactMapValues { $0 is NSNull ? nil : $0 }))
        }
        let items = [try task("MB-1", "done", closed: midnight + 60), try task("MB-2", "done", closed: midnight + 600),
                     try task("MB-3", "dropped", closed: midnight + 120), try task("MB-4", "done", closed: midnight - 60)]
        XCTAssertEqual(TodayState.closedToday(items, since: midnight).map(\.ref), ["MB-2", "MB-1"])
    }

    func testThemesUnlockAndStay() throws {
        let some = ThemeProgress(daysOnBoard: 18, daysInARow: 7, decisionsAnswered: 41)
        let themes = ThemeRegistry.shared
        let pulse = try XCTUnwrap(themes.theme("pulse")), dusk = try XCTUnwrap(themes.theme("dusk"))
        let aurora = try XCTUnwrap(themes.theme("aurora")), loft = try XCTUnwrap(themes.theme("loft"))
        XCTAssertTrue(pulse.open(nil, earned: []))                         // the free ones, always
        XCTAssertTrue(dusk.open(some, earned: []))                         // 7 days in a row
        XCTAssertFalse(aurora.open(some, earned: []))                      // 18 of 30 days
        XCTAssertFalse(loft.open(some, earned: []))                        // 41 of 50 decisions
        XCTAssertTrue(aurora.open(ThemeProgress(), earned: ["aurora"]), "once earned, it stays")
        XCTAssertFalse(dusk.open(nil, earned: []), "not known yet: locked")
        XCTAssertEqual(ThemeProgress.earned("dusk,loft"), ["dusk", "loft"])
        XCTAssertEqual(ThemeProgress.earned(""), [])
    }

    /// MB-58: Machines lists the agents that arrived (joined or spawned), newest first; one that
    /// registered itself says so, and an older day says which day.
    func testNewAgentsAreArrivalsNewestFirst() throws {
        let json = #"""
        [{"at": "2026-10-05T10:00:00+00:00", "what": "renamed", "agent": "cairn", "old": "pm"},
         {"at": "2026-10-05T11:00:00+00:00", "what": "spawned", "agent": "docs-oct5", "by": "gtm", "how": "/spawn", "machine": "M4 Max", "thread": "thr_2850"},
         {"at": "2026-10-05T09:00:00+00:00", "what": "joined", "agent": "youtube-22", "by": "youtube-22", "how": "session", "folder": "~/Documents/youtube"},
         {"at": "2026-10-05T12:00:00+00:00", "what": "despawned", "agent": "docs-oct5", "by": "gtm"}]
        """#
        let all = try JSONDecoder().decode([TelemetryEvent].self, from: Data(json.utf8))
        let new = NewAgentsSection.arrivals(all)
        XCTAssertEqual(new.map(\.agent), ["docs-oct5", "youtube-22"])
        XCTAssertEqual(AgentEventRow.headline(new[0]), "@docs-oct5 was spawned")
        XCTAssertEqual(AgentEventRow.headline(new[1]), "@youtube-22 joined on its own")
        XCTAssertEqual(AgentEventRow.detail(new[0]), "by @gtm · /spawn · M4 Max")
        XCTAssertEqual(AgentEventRow.detail(new[1]), "~/Documents/youtube")
    }

}
