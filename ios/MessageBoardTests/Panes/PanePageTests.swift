import XCTest
#if os(macOS)
@testable import Message_Board
#else
@testable import MessageBoard
#endif

/// Panes (MB-342): a `page` pane loads only its own pane's paths from core, and its one way out is an input.
final class PanePageTests: XCTestCase {
    let api = API(baseURL: URL(string: "https://board.example")!, token: "mbt_secret")

    func testOnlyItsOwnPaneThroughCore() {
        let start = PanePageSandbox.url(pane: "pane_12", path: "/index.html")!
        XCTAssertEqual(start.absoluteString, "pointman-pane://pane_12/index.html")
        XCTAssertEqual(PanePageSandbox.coreURL(start, pane: "pane_12", api: api)?.absoluteString,
                       "https://board.example/v1/panes/pane_12/page/index.html")
        let up = URL(string: "pointman-pane://pane_12/../../v1/stream?x=1")!
        XCTAssertEqual(PanePageSandbox.coreURL(up, pane: "pane_12", api: api)?.absoluteString,
                       "https://board.example/v1/panes/pane_12/page/v1/stream?x=1", "no climbing out of the pane's paths")
        XCTAssertNil(PanePageSandbox.coreURL(URL(string: "pointman-pane://pane_13/index.html")!, pane: "pane_12", api: api))
        XCTAssertNil(PanePageSandbox.coreURL(URL(string: "https://evil.example/")!, pane: "pane_12", api: api))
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
