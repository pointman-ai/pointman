import XCTest
@testable import Message_Board

/// As many terminals as you open (James, thread 4841 [4843]): each terminal panel holds its own, and
/// one opened elsewhere gets a panel of its own.
@MainActor
final class TerminalPanelsTests: XCTestCase {
    override func setUp() { UserDefaults.standard.removeObject(forKey: Panels.key) }
    override func tearDown() { UserDefaults.standard.removeObject(forKey: Panels.key) }

    func testATerminalOpenedElsewhereGetsAPanel() {
        let panels = Panels()
        panels.show(thread: 1)
        panels.split(.h, content: PanelContent(kind: .terminal))          // an empty terminal panel, its opener
        panels.placeTerminal("a")                                          // takes the empty one
        XCTAssertEqual(panels.count, 2)
        XCTAssertEqual(panels.tree.leaves.compactMap(\.content?.session), ["a"])
        panels.placeTerminal("b")                                          // a second: a panel of its own
        XCTAssertEqual(panels.count, 3)
        XCTAssertEqual(Set(panels.tree.leaves.compactMap(\.content?.session)), ["a", "b"])
        panels.placeTerminal("a")                                          // already shown: nothing changes
        XCTAssertEqual(panels.count, 3)
    }
}
