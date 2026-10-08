import XCTest
#if os(macOS)
@testable import Message_Board
#else
@testable import MessageBoard
#endif

/// Panes (MB-342): a `page` pane loads only its own pane's paths from core, and its one way out is an input.
final class PanePageTests: XCTestCase {
    func testOnlyItsOwnPanesFiles() {
        let start = PanePageSandbox.url(pane: "pane_12", path: "/index.html")!
        XCTAssertEqual(start.absoluteString, "pointman-pane://pane_12/index.html")
        XCTAssertEqual(PanePageSandbox.path(start, pane: "pane_12"), "index.html")
        XCTAssertEqual(PanePageSandbox.path(URL(string: "pointman-pane://pane_12/../../etc/passwd")!, pane: "pane_12"),
                       "etc/passwd", "no climbing out of the pane's folder")
        XCTAssertEqual(PanePageSandbox.path(URL(string: "pointman-pane://pane_12/")!, pane: "pane_12"), "index.html")
        XCTAssertNil(PanePageSandbox.path(URL(string: "pointman-pane://pane_13/index.html")!, pane: "pane_12"))
        XCTAssertNil(PanePageSandbox.path(URL(string: "https://evil.example/")!, pane: "pane_12"))
    }

    func testNavigationStaysInThePane() {
        XCTAssertTrue(PanePageSandbox.allows(URL(string: "pointman-pane://pane_12/b.html"), pane: "pane_12"))
        XCTAssertFalse(PanePageSandbox.allows(URL(string: "pointman-pane://pane_13/"), pane: "pane_12"))
        XCTAssertFalse(PanePageSandbox.allows(URL(string: "https://board.example/v1/stream"), pane: "pane_12"))
        XCTAssertFalse(PanePageSandbox.allows(nil, pane: "pane_12"))
        let csp = PanePageSandbox.policy(pane: "pane_12")
        XCTAssertTrue(csp.hasPrefix("default-src pointman-pane://pane_12;"))
        XCTAssertTrue(csp.contains("connect-src pointman-pane://pane_12;"))
    }

    func testPostMessageBecomesAnInput() {
        XCTAssertEqual(PanePageSandbox.input(["kind": "tap", "block": "render", "value": NSNull()]), .tap(block: "render"))
        XCTAssertEqual(PanePageSandbox.input(["kind": "select", "block": "frame", "value": "12"]), .select(block: "frame", value: "12"))
        XCTAssertEqual(PanePageSandbox.input(["kind": "submit", "block": "f", "value": ["n": 3]]),
                       .submit(block: "f", values: ["n": .number(3)]))
        XCTAssertNil(PanePageSandbox.input(["kind": "eval", "block": "x"]))
        XCTAssertNil(PanePageSandbox.input(["kind": "tap"]))
        XCTAssertNil(PanePageSandbox.input("tap"))
    }
}
