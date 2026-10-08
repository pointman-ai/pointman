import XCTest
#if os(macOS)
@testable import Message_Board
#else
@testable import MessageBoard
#endif

/// Panes (MB-342): a `patch` frame is RFC 6902's add, replace and remove on the content as core keeps
/// it (`{"blocks": …}`, `{"board": …}`), its paths through ids (`/b/<id>/…` a block anywhere under
/// `blocks`, `/i/<id>/…` a board's item), as core and the node apply them (shipwright, thread 5179
/// [5252]). Anything else, or one operation that doesn't apply, throws.
final class PanePatchTests: XCTestCase {
    let content = PaneFixture.json("""
    {"blocks": [
      {"type": "heading", "id": "title", "text": "PR 42"},
      {"type": "tabs", "id": "tabs", "selected": "talk", "tabs": [
        {"id": "talk", "title": "Conversation", "children": [
          {"type": "stack", "id": "row", "axis": "h", "children": [
            {"type": "stat", "id": "adds", "label": "Added", "value": 120},
            {"type": "stat", "id": "dels", "label": "Removed", "value": 30}]}]},
        {"id": "files", "title": "Files", "children": [
          {"type": "list", "id": "commits", "items": [{"id": "c1", "title": "one"}]}]}]}
    ]}
    """)

    let board = PaneFixture.json("""
    {"board": {"project": {"key": "ALA"}, "states": [{"name": "In QA", "category": "review"}],
     "items": [{"id": "lin_1", "title": "a", "state": "Todo"}, {"id": "lin_9f2", "title": "b", "state": "Todo"}]}}
    """)

    func patch(_ ops: String, _ root: JSONValue? = nil) throws -> JSONValue {
        try PanePatch.apply(PaneFixture.json(ops), to: root ?? content)
    }

    func at(_ doc: JSONValue, _ path: String) throws -> JSONValue? {
        var here = doc
        for t in try PanePatch.tokens(path, in: doc) {
            switch here {
            case .object(let o): guard let next = o[t] else { return nil }; here = next
            case .array(let a): guard let i = Int(t), a.indices.contains(i) else { return nil }; here = a[i]
            default: return nil
            }
        }
        return here
    }

    func ids(_ doc: JSONValue, _ path: String) throws -> [String] {
        guard case .array(let list)? = try at(doc, path) else { return [] }
        return list.compactMap { v -> String? in
            guard case .object(let o) = v else { return nil }
            return o["id"]?.string
        }
    }

    func testReplaceByBlockIDDeepInTabsAndStacks() throws {
        XCTAssertEqual(try PanePatch.tokens("/b/dels/value", in: content),
                       ["blocks", "1", "tabs", "0", "children", "0", "children", "1", "value"])
        XCTAssertEqual(try PanePatch.tokens("/b/commits/items/0/title", in: content),
                       ["blocks", "1", "tabs", "1", "children", "0", "items", "0", "title"])
        let out = try patch(#"[{"op": "replace", "path": "/b/dels/value", "value": 31}]"#)
        XCTAssertEqual(try at(out, "/blocks/1/tabs/0/children/0/children/1/value"), .number(31))
        XCTAssertEqual(PaneBlocks.decode(out).problems, [])
        XCTAssertEqual(try at(content, "/b/dels/value"), .number(30), "the content patched is a copy")
    }

    func testABlockOnItsOwnIsTheBlock() throws {
        let out = try patch("""
        [{"op": "replace", "path": "/b/adds", "value": {"type": "stat", "id": "adds2", "label": "Added", "value": 121}},
         {"op": "add", "path": "/b/dels", "value": {"type": "text", "id": "t", "markdown": "just before dels"}},
         {"op": "remove", "path": "/b/commits"}]
        """)
        XCTAssertEqual(try ids(out, "/b/row/children"), ["adds2", "t", "dels"])
        XCTAssertEqual(try ids(out, "/blocks/1/tabs/1/children"), [])
    }

    func testAddingChildrenFieldsAndTopLevelBlocks() throws {
        let out = try patch("""
        [{"op": "add", "path": "/b/row/children/-", "value": {"type": "stat", "id": "files", "label": "Files", "value": 4}},
         {"op": "add", "path": "/b/row/children/0", "value": {"type": "stat", "id": "first", "label": "First", "value": 1}},
         {"op": "add", "path": "/b/title/subtitle", "value": "a new member"},
         {"op": "add", "path": "/b/title/text", "value": "an existing one"},
         {"op": "add", "path": "/b/commits/items/-", "value": {"id": "c2", "title": "two"}},
         {"op": "add", "path": "/blocks/-", "value": {"type": "empty", "id": "end"}},
         {"op": "replace", "path": "/b/tabs/selected", "value": "files"}]
        """)
        XCTAssertEqual(try ids(out, "/b/row/children"), ["first", "adds", "dels", "files"])
        XCTAssertEqual(try at(out, "/b/title/subtitle"), .string("a new member"))
        XCTAssertEqual(try at(out, "/b/title/text"), .string("an existing one"))
        XCTAssertEqual(try at(out, "/b/commits/items/1/title"), .string("two"))
        XCTAssertEqual(try ids(out, "/blocks"), ["title", "tabs", "end"])
        XCTAssertEqual(try at(out, "/b/tabs/selected"), .string("files"))
        XCTAssertEqual(PaneBlocks.decode(out).problems, [])
    }

    func testOneRootBlockAsCoreFirstKeptIt() throws {
        let root = PaneFixture.json("""
        {"blocks": {"type": "stack", "id": "root", "children": [{"type": "text", "id": "t", "markdown": "x"}]}}
        """)
        XCTAssertEqual(try PanePatch.tokens("/b/t/markdown", in: root), ["blocks", "children", "0", "markdown"])
        XCTAssertEqual(try PanePatch.tokens("/b/root", in: root), ["blocks"])
        let out = try patch(#"[{"op": "replace", "path": "/b/t/markdown", "value": "y"}]"#, root)
        guard case .stack(let children, _, _)? = PaneBlocks.decode(out).blocks.first?.kind else { return XCTFail("a stack") }
        XCTAssertEqual(children.first?.kind, .text(markdown: "y"))
    }

    func testBoardItemsByID() throws {
        let out = try patch("""
        [{"op": "replace", "path": "/i/lin_9f2/state", "value": "In QA"},
         {"op": "add", "path": "/board/items/-", "value": {"id": "lin_3", "title": "c"}},
         {"op": "add", "path": "/i/lin_9f2", "value": {"id": "lin_2", "title": "before b"}},
         {"op": "remove", "path": "/i/lin_1"}]
        """, board)
        XCTAssertEqual(try ids(out, "/board/items"), ["lin_2", "lin_9f2", "lin_3"])
        XCTAssertEqual(try at(out, "/i/lin_9f2/state"), .string("In QA"))
        XCTAssertEqual(try PanePatch.tokens("/i/lin_3/title", in: out), ["board", "items", "2", "title"])
        XCTAssertThrowsError(try patch(#"[{"op": "replace", "path": "/i/lin_404/state", "value": "x"}]"#, board))
    }

    func testPlainPointersAndEscapes() throws {
        let out = try patch(#"[{"op": "add", "path": "/blocks/0/a~1b", "value": 1}, {"op": "add", "path": "/blocks/0/c~0d", "value": 2}]"#)
        guard case .object(let title)? = try at(out, "/blocks/0") else { return XCTFail("title") }
        XCTAssertEqual(title["a/b"], .number(1))
        XCTAssertEqual(title["c~d"], .number(2))
        XCTAssertEqual(try patch(#"[{"op": "replace", "path": "", "value": {"blocks": []}}]"#), .object(["blocks": .array([])]))
    }

    func testMoveCopyAndTestAreRefusedWhole() {
        for op in [#"{"op": "move", "from": "/b/adds", "path": "/b/commits"}"#,
                   #"{"op": "copy", "from": "/b/adds/label", "path": "/b/title/subtitle"}"#,
                   #"{"op": "test", "path": "/b/adds/value", "value": 120}"#] {
            XCTAssertThrowsError(try patch("[\(op)]"), op)
            XCTAssertThrowsError(try patch(#"[{"op": "replace", "path": "/b/adds/value", "value": 1}, "# + op + "]")) {
                XCTAssertTrue(($0 as? PanePatch.Failure)?.why.hasPrefix("operation 1:") == true, "\($0)")
            }
        }
    }

    func testBadPatchesThrow() {
        let bad = [
            #"{"op": "replace", "path": "/b/nope/value", "value": 1}"#,                // not a list
            #"[{"op": "replace", "path": "/b/nope/value", "value": 1}]"#,              // no such block
            #"[{"op": "replace", "path": "/b/adds/missing", "value": 1}]"#,            // replace needs something there
            #"[{"op": "remove", "path": "/b/adds/missing"}]"#,
            #"[{"op": "add", "path": "/b/row/children/9", "value": 1}]"#,              // past the end
            #"[{"op": "add", "path": "/b/row/children/01", "value": 1}]"#,             // not RFC 6901's index
            #"[{"op": "add", "path": "/b/adds/value/x", "value": 1}]"#,                // into a number
            #"[{"op": "add", "path": "/b/adds/label"}]"#,                              // no value
            #"[{"op": "add", "path": "/nothing/here", "value": 1}]"#,                  // a plain pointer through nothing
            #"[{"op": "frobnicate", "path": "/blocks/0"}]"#,
            #"[{"op": "add", "path": "blocks", "value": 1}]"#,                         // not a pointer
            #"[{"op": "remove", "path": ""}]"#,                                        // the whole content
            #"[{"path": "/blocks/0"}]"#,
        ]
        for ops in bad {
            XCTAssertThrowsError(try patch(ops), ops)
        }
    }

    func testAFailureSaysWhichOperation() {
        XCTAssertThrowsError(try patch(#"[{"op": "replace", "path": "/b/adds/value", "value": 1}, {"op": "remove", "path": "/b/nope"}]"#)) {
            XCTAssertEqual(($0 as? PanePatch.Failure)?.why, "operation 1: no block nope")
        }
    }
}
