import XCTest
@testable import MessageBoard

/// Links in posts: file links drawn short ("↗ name at 1:21"), and what tapping one opens.
@MainActor
final class LinkTests: XCTestCase {
    /// A post as the lists preview it (Inbox, the thread list, a profile, search): its words, without Markdown's marks or a
    /// code block's fences and language (macaudit, thread 9175: "## Heading two", and "swift struct ZoomBox…").
    /// A table copies as rows of tab-separated cells, as a spreadsheet copies and pastes them (thread 649 [10049]): each
    /// cell as it reads (a link its words, no Markdown), all of it or a picked corner-to-corner block (row 0 the header).
    func testATableCopiesAsTabSeparatedRows() {
        let body = "Before\n\n| Name | Colour |\n|---|---|\n| **Cobalt** | [blue](https://example.com/blue) |\n| Ochre | Yellow |\n\nAfter"
        let tables = PostSegments.tables(body)
        XCTAssertEqual(tables.count, 1)
        XCTAssertEqual(PostSegments.tsv(tables), "Name\tColour\nCobalt\tblue\nOchre\tYellow")
        XCTAssertEqual(tables[0].tsv(rows: 1...2, columns: 1...1), "blue\nYellow")
        XCTAssertEqual(tables[0].tsv(rows: 0...0), "Name\tColour")
        XCTAssertTrue(PostSegments.tables("No table | here").isEmpty)

        let cells = TableCells()
        cells.frames = [.init(row: 0, column: 0): CGRect(x: 0, y: 0, width: 50, height: 20),
                        .init(row: 0, column: 1): CGRect(x: 50, y: 0, width: 50, height: 20),
                        .init(row: 1, column: 0): CGRect(x: 0, y: 20, width: 50, height: 20),
                        .init(row: 1, column: 1): CGRect(x: 50, y: 20, width: 50, height: 20)]
        XCTAssertEqual(cells.cell(near: CGPoint(x: 70, y: 30)), .init(row: 1, column: 1))
        XCTAssertEqual(cells.cell(near: CGPoint(x: -40, y: 90)), .init(row: 1, column: 0), "past the edge: the nearest")
        cells.picked = .init(from: .init(row: 1, column: 1), to: .init(row: 0, column: 0))
        XCTAssertTrue(cells.isPicked(.init(row: 0, column: 1)), "every cell between the corners, whichever way the drag went")
        cells.picked = .init(from: .init(row: 1, column: 1), to: .init(row: 1, column: 0))
        XCTAssertFalse(cells.isPicked(.init(row: 0, column: 0)))
        cells.pickAll()
        XCTAssertEqual(cells.picked, .init(from: .init(row: 0, column: 0), to: .init(row: 1, column: 1)))
    }

    func testAPreviewIsPlainWords() {
        XCTAssertEqual(BoardSearch.flatten("## Heading two\n\n> A quote with **bold** and `code`.\n\n- one\n- two"),
                       "Heading two A quote with bold and code. one two")
        XCTAssertEqual(BoardSearch.flatten("The zoom box:\n\n```swift\nstruct ZoomBox {}\n```\n\nand more"),
                       "The zoom box: struct ZoomBox {} and more")
    }

    /// A post's headings and quotes, which inline-only Markdown left as typed: a heading's line in bold, a quote's behind
    /// a bar; a # or > inside a line stays as it is (macaudit, thread 9175).
    func testHeadingsAndQuotesAreDrawnNotTyped() {
        XCTAssertEqual(PostBlocks.inline("## Heading two\n> A quote\n>tight\nplain #1 and > not\n   ### Third ###\n#hashtag"),
                       "**Heading two**\n\u{2502} A quote\n\u{2502} tight\nplain #1 and > not\n**Third**\n#hashtag")
        var text = AttributedString("\u{2502} quoted\nnot \u{2502} here")
        PostBlocks.quiet(&text)
        XCTAssertEqual(text.runs.filter { $0.foregroundColor != nil }.count, 1, "only the bar at a line's start")
    }

    /// A file link's moment past what an Int holds trapped as the post was drawn, for everyone who opened its
    /// thread (iobugs, thread 7376); one that isn't a number at all is only a link.
    func testAFileLinksMomentNeverCrashes() {
        for t in ["1e19", "-1e19", "1e400", "nan", "inf"] {
            let text = MessageText.linkify("see pointman://asset/5?t=\(t)", titles: [5: "city.png"])
            XCTAssertTrue(text.hasPrefix("see [↗ city.png"), text)
        }
        XCTAssertEqual(MessageText.linkify("pointman://asset/5?t=81.4", titles: [5: "city.png"]),
                       "[↗ city.png at 1:21](pointman://asset/5?t=81.4)")
        XCTAssertEqual(Fmt.timecode(1e19), "–")
        XCTAssertEqual(Fmt.timecode(3725), "1:02:05")
    }

    /// Tapping one seeks only to a moment the player can: not NaN, infinite or before the start.
    func testAFileLinkSeeksOnlyToARealMoment() {
        for t in ["nan", "inf", "-3", "1e400"] {
            XCTAssertEqual(AppModel.route(for: URL(string: "pointman://asset/5?t=\(t)")!), .asset(5, seek: nil, version: nil), t)
        }
        XCTAssertEqual(AppModel.route(for: URL(string: "pointman://asset/5?t=12.5&v=3")!), .asset(5, seek: 12.5, version: 3))
    }

    /// A todo's links read as a post's do (James, thread 649 [9103]): a thread's as its name and the post, a web
    /// page's as a link, and a tap on the text opens the todo's own link, else the first in its text.
    func testATodosLinksReadAsAPostsDo() {
        let text = TodoText.attributed("reply to pointman://thread/7991?post=8894 and https://pointman.ai", model: nil)
        let plain = String(text.characters)
        XCTAssertEqual(plain, "reply to ↗ thread 7991\u{00A0}·\u{00A0}[8894] and https://pointman.ai", plain)
        XCTAssertEqual(text.runs.compactMap(\.link).map(\.absoluteString),
                       ["pointman://thread/7991?post=8894", "https://pointman.ai"])
        XCTAssertEqual(TodoText.link(nil, in: text)?.absoluteString, "pointman://thread/7991?post=8894")
        XCTAssertEqual(TodoText.link("pointman://item/MB-12", in: text)?.absoluteString, "pointman://item/MB-12")
        XCTAssertNil(TodoText.link(nil, in: TodoText.attributed("buy milk", model: nil)))
    }

    /// A link to a post ("[8885]") is looked up for its thread first. When core doesn't answer, it says so and
    /// opens nothing, never a thread by the post's number (shipwright, thread 1018 [8900]).
    func testAPostLinkNeverOpensAThreadByItsNumber() async throws {
        let model = AppModel(api: API(baseURL: URL(string: "http://127.0.0.1:9")!, token: ""))   // nothing listens
        model.openLink(.thread(8885, focus: 8885), in: .board)
        for _ in 0..<100 where model.notice == nil { try await Task.sleep(for: .milliseconds(100)) }
        XCTAssertEqual(model.notice?.hasPrefix("Couldn't open post 8885"), true, model.notice ?? "no notice")
        XCTAssertTrue(model.paths.values.allSatisfy(\.isEmpty), "\(model.paths)")
        XCTAssertNil(model.detailRoot)
    }

    /// A doc's link at the repo's name since 7 Oct opens as its page in the app: the apps still matched
    /// jamescalam/message-board, so links in posts since opened on GitHub (iobugs, thread 7376).
    func testADocLinkAtTheRepoOpensAsItsPage() {
        Docs.pages = [:]
        defer { Docs.pages = [:] }
        XCTAssertEqual(Docs.page(for: URL(string: "https://github.com/pointman-ai/pointman/blob/main/docs/dev/apps.md")!)?.absoluteString,
                       "https://spacesheep.dev/@james/message-board-apps")
        XCTAssertNil(Docs.page(for: URL(string: "https://github.com/jamescalam/message-board/blob/main/docs/dev/apps.md")!))
    }

    /// A web address written without https:// is a link (James, thread 1018 [9947]: "spacesheep.dev/settings/api-keys"
    /// was plain text), and a file, a setting, an event, a folder, code or a URL's own path stay as they are.
    func testABareWebAddressIsALink() {
        func links(_ text: String) -> [String] {
            MessageText.attributed(text, links: [], tasks: []).runs.compactMap { $0.link?.absoluteString }
        }
        XCTAssertEqual(links("Add it at spacesheep.dev/settings/api-keys."), ["https://spacesheep.dev/settings/api-keys"])
        XCTAssertEqual(links("docs.pointman.ai/cli/ and linear.app/pointman/issue/MB-1, then"),
                       ["https://docs.pointman.ai/cli/", "https://linear.app/pointman/issue/MB-1"])
        XCTAssertEqual(links("(see github.com/pointman-ai/pointman)"), ["https://github.com/pointman-ai/pointman"])
        for plain in ["Format.swift and app.today on today.updated", "Pointman.app/Contents/MacOS/Pointman",
                      "ios/MessageBoard.xcodeproj/project.pbxproj", "mb-panelrota.git/HEAD", "~/.config/pointman/app.toml",
                      "`spacesheep.dev/settings`", "0.13.0/notes"] {
            XCTAssertEqual(links(plain), [], plain)
        }
        XCTAssertEqual(links("james@example.com/x"), ["mailto:james@example.com"], "the address, as the parser links it")
        XCTAssertEqual(links("https://spacesheep.dev/a?next=docs.pointman.ai/b"), ["https://spacesheep.dev/a?next=docs.pointman.ai/b"])
        XCTAssertEqual(links("[the keys](https://spacesheep.dev/settings/api-keys)"), ["https://spacesheep.dev/settings/api-keys"])
    }
}
