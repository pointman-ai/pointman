import XCTest
@testable import MessageBoard

/// An agent's estimate in its posts (Support/Estimate.swift): "14 of ~40 min" on its working row.
final class EstimateTests: XCTestCase {
    /// An estimate is a run's: past a week it isn't one. "about 10000000000000000000 min" made the row's Int()
    /// trap every second it was drawn (iobugs, channel 7376).
    func testAnEstimateIsAWeekAtMost() {
        XCTAssertEqual(Estimate.minutes(in: "About 40 min"), 40)
        XCTAssertEqual(Estimate.minutes(in: "around 20–30 min"), 30)
        XCTAssertEqual(Estimate.minutes(in: "~2 hours"), 120)
        XCTAssertNil(Estimate.minutes(in: "about 10000000000000000000 min"))
        XCTAssertNil(Estimate.minutes(in: "about \(String(repeating: "9", count: 400)) min"), "past a Double too")
        XCTAssertNil(Estimate.minutes(in: "about 200 hours"))
    }
}
