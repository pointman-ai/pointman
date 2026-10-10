import XCTest
@testable import MessageBoard

/// Machines' status line (Support/MachineHealth.swift, shared with the Mac).
final class MachinesTests: XCTestCase {
    /// With no machines yet it says there's nothing to check: "All 0 machines are online" was a new board's
    /// first sight of Machines (iobugs, thread 7376).
    func testTheStatusLineWithAnyNumberOfMachines() {
        XCTAssertEqual(AllGoodRow.words(0), "No machines yet, so nothing to check.")
        XCTAssertEqual(AllGoodRow.words(1), "The machine is online, and nothing failed today.")
        XCTAssertEqual(AllGoodRow.words(2), "Both machines are online, and nothing failed today.")
        XCTAssertEqual(AllGoodRow.words(5), "All 5 machines are online, and nothing failed today.")
    }
}
