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

    func testHeadlinesArePlain() {
        XCTAssertEqual(TodayState.headline("✅ **Inbox keeps Needs you on top** (abc123)\nmore"), "Inbox keeps Needs you on top (abc123)")
        XCTAssertEqual(TodayState.headline("@james which image generator for avatars?"), "which image generator for avatars?")
        XCTAssertEqual(TodayState.headline("@loupe, @patchbay: on it."), "on it.")
        XCTAssertEqual(TodayState.headline("The apps doc: https://github.com/jamescalam/message-board/blob/main/docs/dev/apps.md"),
                       "The apps doc: apps.md · message-board")
    }

    func testThemesUnlockAndStay() {
        let some = ThemeProgress(daysOnBoard: 18, daysInARow: 7, decisionsAnswered: 41)
        XCTAssertTrue(Look.pulse.open(nil, earned: []))                    // the free ones, always
        XCTAssertTrue(Look.dusk.open(some, earned: []))                    // 7 days in a row
        XCTAssertFalse(Look.aurora.open(some, earned: []))                 // 18 of 30 days
        XCTAssertFalse(Look.loft.open(some, earned: []))                   // 41 of 50 decisions
        XCTAssertTrue(Look.aurora.open(ThemeProgress(), earned: ["aurora"]), "once earned, it stays")
        XCTAssertFalse(Look.dusk.open(nil, earned: []), "not known yet: locked")
        XCTAssertEqual(ThemeProgress.earned("dusk,loft"), ["dusk", "loft"])
        XCTAssertEqual(ThemeProgress.earned(""), [])
    }
}
