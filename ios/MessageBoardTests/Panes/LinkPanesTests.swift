import XCTest
#if os(macOS)
@testable import Message_Board
#else
@testable import MessageBoard
#endif

/// A link an extension claims opens its pane (panes.md, "Opening a pane"): the extension whose
/// [[links]] match it, the pane of its [[panes]] that opens on a link, the link as the target.
final class LinkPanesTests: XCTestCase {
    static let rules = [ExtensionLinks.Rule(ext: "linear", name: "Linear", kind: "issue",
                                            match: "https://linear.app/{team}/issue/{ref}", show: ["title"])]

    func testALinkOpensItsExtensionsPane() {
        let url = URL(string: "https://linear.app/aurelio/issue/ALA-1893")!
        XCTAssertEqual(ExtensionPanes.request(for: url, rules: Self.rules, panes: ["linear": "board"]),
                       PaneRequest(ext: "linear", open: "board", target: .object(["url": .string(url.absoluteString)])))
        XCTAssertNil(ExtensionPanes.request(for: url, rules: Self.rules, panes: [:]), "no pane for links: as before")
        XCTAssertNil(ExtensionPanes.request(for: URL(string: "https://example.com/x")!, rules: Self.rules, panes: ["linear": "board"]))
    }

    func testTheListSaysWhichPaneOpensOnALink() throws {
        let json = #"""
        {"extensions": [
          {"id": {"value": "linear"}, "name": "Linear", "version": "0.1.0", "panes": [{"id": "team", "title": "Team", "format": "FORMAT_BLOCKS", "opens": ["OPENS_COMMAND"]}, {"id": "board", "title": "Board", "format": "FORMAT_BOARD", "opens": ["OPENS_ITEM", "OPENS_LINK"]}], "kind": "KIND_EXTENSION", "scope": {"all": true}, "runsIn": "RUNS_IN_NODE", "state": "STATE_AVAILABLE"},
          {"id": {"value": "github"}, "name": "GitHub", "version": "0.5.0", "panes": [{"id": "view", "title": "GitHub", "format": "FORMAT_BLOCKS", "opens": ["OPENS_COMMAND"]}], "kind": "KIND_EXTENSION", "scope": {"all": true}, "runsIn": "RUNS_IN_NODE", "state": "STATE_AVAILABLE"},
          {"id": {"value": "rota"}, "name": "Rota", "version": "0.10.0", "panes": [{"id": "accounts", "title": "Claude accounts", "format": "FORMAT_BLOCKS", "opens": ["OPENS_MENU"]}, {"id": "board", "title": "Rota board", "format": "FORMAT_BLOCKS", "opens": ["OPENS_MENU"]}], "kind": "KIND_EXTENSION", "scope": {"all": true}, "runsIn": "RUNS_IN_NODE", "state": "STATE_AVAILABLE", "nodes": [{"node": {"value": "node_1"}, "via": "VIA_STREAM", "state": "running"}]},
          {"id": {"value": "clock"}, "name": "Clock", "version": "0.1.0", "panes": [{"id": "clock", "title": "Clock", "format": "FORMAT_BLOCKS", "opens": ["OPENS_MENU"]}], "kind": "KIND_EXTENSION", "scope": {"all": true}, "runsIn": "RUNS_IN_NODE", "state": "STATE_AVAILABLE", "nodes": [{"node": {"value": "node_2"}, "via": "VIA_STREAM", "state": "off"}]}]}
        """#
        let list = BoardV1.Extension.listed(try BoardV1.decode(Components.Schemas.ListExtensionsResponse.self, from: Data(json.utf8)))
        let before = (ExtensionPanes.onLink, ExtensionPanes.menu)
        defer { (ExtensionPanes.onLink, ExtensionPanes.menu) = before }
        ExtensionPanes.learn(from: list)
        XCTAssertEqual(ExtensionPanes.onLink, ["linear": "board"], "a pane that opens only when asked for isn't a link's")
        XCTAssertEqual(ExtensionPanes.menu, [ExtensionPanes.MenuPane(ext: "rota", pane: "board", title: "Rota board")],
                       "only a running extension's panes that open by hand, and not the accounts the app lists itself")
        XCTAssertEqual(ExtensionPanes.menu.first?.spec.request()?.open, "board")
    }
}
