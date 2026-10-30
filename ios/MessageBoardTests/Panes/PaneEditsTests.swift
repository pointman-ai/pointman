import XCTest
#if os(macOS)
@testable import Message_Board
#else
@testable import MessageBoard
#endif

/// Pane edits (TYPES-12): every case in proto/fixtures/panes/edits.json, the cases core's pane_edits.py and the node
/// pass too. A case with `after` gives that content, as protobuf's JSON writes it; a `refused` one throws, saying which
/// edit and why.
final class PaneEditsTests: XCTestCase {
    struct Fixture: Decodable { let cases: [Case] }

    struct Case: Decodable {
        let title: String
        let content: Components.Schemas.PaneContent
        let edits: [Components.Schemas.PaneEdit]
        let after: Components.Schemas.PaneContent?
        let refused: Bool?
    }

    /// The fixture, as the test bundle carries it: never from the checkout, which on a Mac in ~/Documents asks for
    /// access (MB-740).
    func cases() throws -> [Case] {
        let fixtures = try XCTUnwrap(Bundle(for: Self.self).url(forResource: "fixtures", withExtension: nil),
                                     "no fixtures/ in the test bundle")
        let data = try Data(contentsOf: fixtures.appending(path: "panes/edits.json"))
        return try BoardV1.decode(Fixture.self, from: data).cases
    }

    /// A content as protobuf's JSON, keys sorted: what the wire would carry.
    func json(_ content: Components.Schemas.PaneContent) throws -> String {
        String(decoding: try BoardV1.protoEncoder.encode(content), as: UTF8.self)
    }

    func testEveryCase() throws {
        let cases = try cases()
        XCTAssertFalse(cases.isEmpty)
        for c in cases {
            if let after = c.after {
                XCTAssertNil(c.refused, c.title)
                XCTAssertEqual(try json(PaneEdits.apply(c.content, c.edits)), try json(after), c.title)
            } else {
                XCTAssertEqual(c.refused, true, c.title)
                XCTAssertThrowsError(try PaneEdits.apply(c.content, c.edits), c.title) { error in
                    XCTAssert(error is PaneEdits.Refused, "\(c.title): \(error)")
                }
            }
        }
    }

    func testARefusalSaysWhichEditAndWhy() throws {
        let c = try XCTUnwrap(try cases().first { $0.title.hasPrefix("all or none") })
        XCTAssertThrowsError(try PaneEdits.apply(c.content, c.edits)) { error in
            XCTAssertEqual(error as? PaneEdits.Refused, PaneEdits.Refused(why: "edit 2: no block 'nope'"))
        }
    }
}
