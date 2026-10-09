import XCTest
#if os(macOS)
@testable import Message_Board
#else
@testable import MessageBoard
#endif

/// Pickers by keyboard (James, 5179 [5994]): what typing finds, in what order, and where ↑/↓ land.
final class KeyPickerTests: XCTestCase {
    private let rows = [
        KeyPick(id: "MB", title: "Message Board", mark: .key("MB"), also: "MB"),
        KeyPick(id: "SR", title: "semantic-router", mark: .key("SR"), also: "SR"),
        KeyPick(id: "SSE", title: "Spacesheep: search engineering", detail: "linear", mark: .key("SSE"), also: "SSE"),
        KeyPick(id: "file", title: "File", unavailable: "from a post's file"),
        KeyPick(id: "+add", title: "Add a project board", mark: .symbol("plus"), action: true),
    ]

    func testTypingFindsByTitleKeyAndDetailBestFirst() {
        XCTAssertEqual(KeyPicks.filtered(rows, "").map(\.id), rows.map(\.id))                 // nothing typed: as listed
        XCTAssertEqual(KeyPicks.filtered(rows, "se").map(\.id), ["SR", "SSE"])                 // a word's start beats inside
        XCTAssertEqual(KeyPicks.filtered(rows, "spa").map(\.id), ["SSE"])
        XCTAssertEqual(KeyPicks.filtered(rows, "mb").map(\.id), ["MB"])                        // by its key
        XCTAssertEqual(KeyPicks.filtered(rows, "linear").map(\.id), ["SSE"])                   // by what's beside it
        XCTAssertEqual(KeyPicks.filtered(rows, "board").map(\.id), ["MB", "+add"])             // actions stay last
        XCTAssertEqual(KeyPicks.filtered(rows, "zzz"), [])
    }

    func testArrowsSkipWhatCantBePicked() {
        XCTAssertEqual(KeyPicks.step(rows, from: -1, by: 1), 0)
        XCTAssertEqual(KeyPicks.step(rows, from: 2, by: 1), 4)                                 // over File
        XCTAssertEqual(KeyPicks.step(rows, from: 4, by: -1), 2)
        XCTAssertNil(KeyPicks.step(rows, from: 4, by: 1))                                      // the end stays put
        XCTAssertNil(KeyPicks.step(rows, from: 0, by: -1))
    }

    func testTheProjectChooserListsProjectsThenAdd() {
        let list = [ConnectedProject(key: "MB", name: "Message Board", source: .native),
                    ConnectedProject(key: "ALA", name: "Acmestudio", source: .ext(name: "linear", open: "board", target: .object([:])))]
        let picks = ProjectChooser.rows(list)
        XCTAssertEqual(picks.map(\.id), ["MB", "ALA", ProjectChooser.add])
        XCTAssertEqual(picks[1].detail, "linear")
        XCTAssertTrue(picks[2].action)
        XCTAssertEqual(KeyPicks.filtered(picks, "ala").map(\.id), ["ALA"])
    }
}
