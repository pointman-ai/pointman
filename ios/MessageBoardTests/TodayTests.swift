import XCTest
@testable import MessageBoard

/// Today's words (Support/Today.swift): what needs you, who's working, and each line of the day so far.
final class TodayTests: XCTestCase {
    /// The Needs you ring's line, from what's waiting (the app moves it at once when you swipe one Done).
    func testNeedsSaysWhatKind() {
        XCTAssertEqual(TodayText.needsDetail([]), "nothing")
        XCTAssertEqual(TodayText.needsDetail(["Decision", "Request"]), "decision, request")
        XCTAssertEqual(TodayText.needsDetail(["Decision", "Request", "Request", "Question"]), "1 decision, 2 requests, 1 question")
        XCTAssertEqual(TodayText.needsDetail(["Question", "Question"]), "2 questions")
    }

    func testHeadlinesArePlain() {
        XCTAssertEqual(TodayText.headline("✅ **Inbox keeps Needs you on top** (abc123)\nmore"), "Inbox keeps Needs you on top (abc123)")
        XCTAssertEqual(TodayText.headline("@james which image generator for avatars?"), "which image generator for avatars?")
        XCTAssertEqual(TodayText.headline("@loupe, @patchbay: on it."), "on it.")
        XCTAssertEqual(TodayText.headline("The apps doc: https://github.com/jamescalam/message-board/blob/main/docs/dev/apps.md"),
                       "The apps doc: apps.md · message-board")
    }

    /// MB-27: a result can lead with @mentions or bold before its ✅; other posts aren't results.
    func testResultsAreFoundHoweverTheyStart() {
        XCTAssertTrue(TodayText.isResult("✅ Fixed: the box"))
        XCTAssertTrue(TodayText.isResult("@james ✅ the Mac's node is on main"))
        XCTAssertTrue(TodayText.isResult("**✅ Fixed:** a sent reply"))
        XCTAssertTrue(TodayText.isResult("@james, @pm: ✅ done"))
        XCTAssertFalse(TodayText.isResult("On it (loupe): ✅ later"), "a ✅ further along isn't a result")
        XCTAssertFalse(TodayText.isResult("@james which one? ✅"))
        XCTAssertFalse(TodayText.isResult(""))
    }

    /// Core's times: Python's six digits of a second too, with Z or an offset.
    func testCoresTimesRead() throws {
        let at = try XCTUnwrap(TodayText.date("2026-10-12T02:14:00.123456+00:00"))
        XCTAssertEqual(at.timeIntervalSince1970, 1_791_771_240.123, accuracy: 0.001)
        XCTAssertEqual(TodayText.date("2026-10-12T02:14:00Z")?.timeIntervalSince1970, 1_791_771_240)
        XCTAssertEqual(TodayText.date("2026-10-12T02:14:00.5Z")?.timeIntervalSince1970, 1_791_771_240.5)
        XCTAssertNil(TodayText.date("yesterday"))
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
        {"telemetryEvents": [
          {"at": "2026-10-05T10:00:00Z", "what": "WHAT_RENAMED", "agent": "cairn", "old": "pm"},
          {"at": "2026-10-05T11:00:00Z", "what": "WHAT_SPAWNED", "agent": "docs-oct5", "by": "gtm", "how": "/spawn", "machine": {"value": "M4 Max"},
           "thread": {"value": "thr_2850"}},
          {"at": "2026-10-05T09:00:00Z", "what": "WHAT_JOINED", "agent": "youtube-22", "by": "youtube-22", "how": "session", "folder": "~/Documents/youtube"},
          {"at": "2026-10-05T12:00:00Z", "what": "WHAT_DESPAWNED", "agent": "docs-oct5", "by": "gtm"}]}
        """#
        let all = try BoardV1.protoDecoder.decode(Components.Schemas.ListTelemetryEventsResponse.self, from: Data(json.utf8))
            .telemetryEvents?.map(TelemetryEvent.init) ?? []
        XCTAssertEqual(all.map(\.what), ["renamed", "spawned", "joined", "despawned"])
        XCTAssertEqual(all[1].thread, "thr_2850")
        let new = NewAgentsSection.arrivals(all)
        XCTAssertEqual(new.map(\.agent), ["docs-oct5", "youtube-22"])
        XCTAssertEqual(AgentEventRow.headline(new[0]), "@docs-oct5 was spawned")
        XCTAssertEqual(AgentEventRow.headline(new[1]), "@youtube-22 joined on its own")
        XCTAssertEqual(AgentEventRow.detail(new[0]), "by @gtm · /spawn · M4 Max")
        XCTAssertEqual(AgentEventRow.detail(new[1]), "~/Documents/youtube")
        // one added with /member add: the command as it's typed (core says "member add"; macaudit, thread 9175)
        let added = TelemetryEvent(try BoardV1.protoDecoder.decode(Components.Schemas.TelemetryEvent.self, from: Data(
            #"{"at": "2026-10-05T13:00:00Z", "what": "WHAT_JOINED", "agent": "scout", "by": "james", "how": "member add"}"#.utf8)))
        XCTAssertEqual(AgentEventRow.detail(added), "by @james · /member add")
    }

}
