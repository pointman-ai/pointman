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
        [{"id": "linear", "name": "Linear", "version": "0.1.0", "settings": {}, "panes": [
            {"id": "team", "title": "Team", "format": "blocks", "opens": ["command"]},
            {"id": "board", "title": "Board", "format": "board", "opens": ["item", "link"]}]},
         {"id": "github", "name": "GitHub", "version": "0.2.0", "settings": {}, "panes": [
            {"id": "view", "title": "GitHub", "format": "blocks", "opens": ["link"]}]},
         {"id": "rota", "name": "Rota", "version": "0.10.0", "settings": {}}]
        """#
        let list = try JSONDecoder().decode([BoardV1.Extension].self, from: Data(json.utf8))
        let before = ExtensionPanes.onLink
        defer { ExtensionPanes.onLink = before }
        ExtensionPanes.learn(from: list)
        XCTAssertEqual(ExtensionPanes.onLink, ["linear": "board"], "github keeps its own panel")
    }
}
