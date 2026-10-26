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

    /// A sign-in's page closes once its value is stored (James, Rota thread 8028), and only that one.
    func testASignInsPageClosesOnceItsDone() throws {
        let panels = Panels()
        panels.show(thread: 1)
        let link = "https://claude.ai/oauth/authorize?code=true&client_id=x&state=y"
        panels.openPage(try XCTUnwrap(URL(string: link)), from: 1)
        XCTAssertEqual(panels.count, 2)
        panels.closePages(showing: "https://example.com/other")
        XCTAssertEqual(panels.count, 2, "another page stays")
        panels.closePages(showing: try XCTUnwrap(URL(string: link)).absoluteString)
        XCTAssertEqual(panels.count, 1)
        XCTAssertEqual(panels.focusedPanel?.content?.kind, .thread, "back on the thread")
    }

    func testAPaneTakesTheFocus() {
        let panels = Panels()
        panels.show(thread: 1)
        let issue = { (n: Int) in
            PaneRequest(ext: "linear", open: "board", target: .object(["url": .string("https://linear.app/a/issue/ALA-\(n)")]))
        }
        panels.openPane(issue(1), from: 1)
        XCTAssertEqual(panels.focusedPanel?.content?.kind, .pane)
        panels.show(thread: 1)
        panels.openPane(issue(2), from: 1)
        XCTAssertEqual(panels.focusedPanel?.content?.kind, .pane, "reused, and focused again")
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

    /// An Inbox panel's strip and drag label say its list (MB-654: Pinned's said Inbox); the window's title doesn't change.
    func testAnInboxPanelsLabelIsItsList() {
        let model = AppModel()
        for list in PanelList.allCases {
            XCTAssertEqual(PanelTitles.label(.list(list), model: model), list.title)
            XCTAssertEqual(PanelTitles.title(.list(list), model: model), "Inbox", "the window's title as it was")
        }
        XCTAssertEqual(PanelTitles.label(.thread(1), model: model), PanelTitles.title(.thread(1), model: model))
        XCTAssertEqual(PanelTitles.label(nil, model: model), "New panel")
    }
}
