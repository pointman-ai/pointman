import XCTest
@testable import Message_Board

/// A panel you open takes the focus (James, 649 [6610]: a page or a diff opened from a thread left it on the
/// thread): one opened beside the thread, and one that's reused for the next link.
@MainActor
final class PanelFocusTests: XCTestCase {
    override func setUp() { UserDefaults.standard.removeObject(forKey: Panels.key) }
    override func tearDown() { UserDefaults.standard.removeObject(forKey: Panels.key) }

    func testAPageFromAThreadTakesTheFocus() throws {
        let panels = Panels()
        panels.show(thread: 1)
        panels.openPage(try XCTUnwrap(URL(string: "https://example.com/a")), from: 1)
        XCTAssertEqual(panels.count, 2)
        XCTAssertEqual(panels.focusedPanel?.content?.kind, .page)
        panels.show(thread: 1)                                            // back to the thread
        panels.openPage(try XCTUnwrap(URL(string: "https://example.com/b")), from: 1)
        XCTAssertEqual(panels.count, 2, "the thread's page panel takes the next page")
        XCTAssertEqual(panels.focusedPanel?.content?.url, "https://example.com/b")
    }

    func testADiffAndAPaneTakeTheFocus() throws {
        let panels = Panels()
        panels.show(thread: 1)
        panels.openGitHub(try XCTUnwrap(URL(string: "https://github.com/pointman-ai/pointman/pull/1")), from: 1)
        XCTAssertEqual(panels.focusedPanel?.content?.kind, .github)
        panels.show(thread: 1)
        panels.openGitHub(try XCTUnwrap(URL(string: "https://github.com/pointman-ai/pointman/pull/2")), from: 1)
        XCTAssertEqual(panels.focusedPanel?.content?.kind, .github, "reused, and focused again")
        XCTAssertEqual(panels.count, 2)
    }

    func testATerminalTakesTheFocus() {
        let panels = Panels()
        panels.show(thread: 1)
        panels.placeTerminal("a")
        XCTAssertEqual(panels.focusedPanel?.content?.session, "a")
        panels.show(thread: 1)
        panels.split(.h, content: PanelContent(kind: .terminal))
        panels.show(thread: 1)
        panels.placeTerminal("b")                                         // into the empty terminal panel
        XCTAssertEqual(panels.focusedPanel?.content?.session, "b")
    }
}
