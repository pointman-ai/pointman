import XCTest
#if os(macOS)
@testable import Message_Board
#else
@testable import MessageBoard
#endif

/// The blocks Today added to blocks v2 (docs/dev/today.md, "Blocks added"): `ring`, `checklist`, and the
/// list's link, avatar, at, context, note, swipe, limit and style; the inputs they send; and what each input
/// does to a checklist before its owner answers. Shared with the Mac.
final class TodayBlocksTests: XCTestCase {
    private func json(_ s: String) -> JSONValue {
        try! JSONDecoder().decode(JSONValue.self, from: Data(s.utf8))
    }

    func testRingsChecklistsAndTheListsMoreDecode() throws {
        let (blocks, problems) = PaneBlocks.decode(json("""
        [{"id": "rings", "type": "stack", "axis": "h", "children": [
           {"id": "ring.needs_you", "type": "ring", "value": 2, "fill": 0.6667, "tone": "bad", "title": "Needs you",
            "detail": "decision, question", "link": "messageboard://inbox"},
           {"id": "ring.working", "type": "ring", "value": 1, "of": 3, "fill": 1.4, "tone": "info", "title": "Agents at work"}]},
         {"id": "todos", "type": "checklist", "reorder": true, "add": {"placeholder": "Add a todo"},
          "items": [{"id": "todo_1", "text": "Book the dentist", "done": false},
                    {"id": "todo_2", "text": "Read today.md", "done": true, "link": "messageboard://channel/7945"}]},
         {"id": "plain", "type": "checklist", "add": null, "items": []},
         {"id": "needs", "type": "list", "style": "cards", "limit": 3, "items": [
           {"id": "post_812", "title": "UI/UX", "subtitle": "which one?", "avatar": "boardsmith", "at": "2026-10-12T02:14:00Z",
            "icon": "hand.point.up.left.fill", "tone": "warn", "badge": "Decision", "context": "#board-eng", "note": "1. A   2. B",
            "link": "messageboard://channel/649?post=812", "swipe": [{"id": "done", "title": "Done", "tone": "good"}]}]},
         {"id": "future", "type": "list", "style": "tiles", "items": []}]
        """))
        XCTAssertEqual(problems, [])
        let byID = Dictionary(uniqueKeysWithValues: blocks.flatMap { b -> [(String, PaneBlock)] in
            if case .stack(let children, _, _) = b.kind { return [(b.id, b)] + children.map { ($0.id, $0) } }
            return [(b.id, b)]
        })
        XCTAssertTrue(try XCTUnwrap(byID["rings"]).isRingRow)
        XCTAssertEqual(byID["ring.needs_you"]?.kind, .ring(.init(value: "2", fill: 0.6667, tone: .needsYou, title: "Needs you",
                                                                  detail: "decision, question", link: "messageboard://inbox")))
        XCTAssertEqual(byID["ring.working"]?.kind, .ring(.init(value: "1", of: "3", fill: 1, tone: .working, title: "Agents at work")),
                       "a fill past 1 is a full ring; no detail is none")
        XCTAssertEqual(byID["todos"]?.kind, .checklist(.init(items: [
            .init(id: "todo_1", text: "Book the dentist", done: false),
            .init(id: "todo_2", text: "Read today.md", done: true, link: "messageboard://channel/7945")], add: "Add a todo", reorder: true)))
        XCTAssertEqual(byID["plain"]?.kind, .checklist(.init(items: [], add: nil, reorder: false)), "add: null is no field")
        guard case .list(let items, false, false, 3, .cards)? = byID["needs"]?.kind else { return XCTFail("cards") }
        XCTAssertEqual(items, [.init(id: "post_812", title: "UI/UX", subtitle: "which one?", badge: "Decision", icon: "hand.point.up.left.fill",
                                     tone: .warm, link: "messageboard://channel/649?post=812", avatar: "boardsmith",
                                     at: "2026-10-12T02:14:00Z", context: "#board-eng", note: "1. A   2. B",
                                     swipe: [.init(id: "done", title: "Done", tone: .done)])])
        guard case .list(_, _, _, nil, .rows)? = byID["future"]?.kind else { return XCTFail("a style it doesn't know is rows") }
    }

    func testTheirFaultsAreSaid() {
        let (blocks, problems) = PaneBlocks.decode(json("""
        [{"id": "r", "type": "ring", "value": 1, "title": "No fill"},
         {"id": "c", "type": "checklist", "items": [{"id": "a", "text": "x"}, {"id": "a", "text": "y"}]},
         {"id": "l", "type": "list", "limit": 0, "items": []},
         {"id": "s", "type": "list", "items": [{"id": "i", "title": "t", "swipe": [{"id": "a", "title": "A"}, {"id": "b", "title": "B"},
                                                                                  {"id": "c", "title": "C"}]}]},
         {"id": "add", "type": "checklist", "add": "yes", "items": []}]
        """))
        XCTAssertEqual(blocks, [])
        XCTAssertEqual(problems, ["r (ring): no fill", "c (checklist): item id a used twice", "l (list): limit must be 1 or more",
                                  "s (list): items[0]: 3 swipes: at most 2", "add (checklist): add must be {placeholder} or null"])
    }

    /// Inputs as today.md has them, `{kind, block, …}` (Today sends them without `block`, which goes beside).
    func testInputsGoAsTheContractSays() {
        XCTAssertEqual(PaneInput.check(block: "todos", item: "todo_1", done: true).event,
                       json(#"{"kind": "check", "block": "todos", "item": "todo_1"}"#))
        XCTAssertEqual(PaneInput.check(block: "todos", item: "todo_1", done: false).event,
                       json(#"{"kind": "uncheck", "block": "todos", "item": "todo_1"}"#))
        XCTAssertEqual(PaneInput.add(block: "todos", text: "Milk", after: "todo_2").event,
                       json(#"{"kind": "add", "block": "todos", "text": "Milk", "after": "todo_2"}"#))
        XCTAssertEqual(PaneInput.add(block: "todos", text: "Milk").event, json(#"{"kind": "add", "block": "todos", "text": "Milk"}"#))
        XCTAssertEqual(PaneInput.editText(block: "todos", item: "todo_1", text: "Oat milk").event,
                       json(#"{"kind": "edit", "block": "todos", "item": "todo_1", "text": "Oat milk"}"#))
        XCTAssertEqual(PaneInput.reorder(block: "todos", item: "todo_3", before: "todo_1").event,
                       json(#"{"kind": "move", "block": "todos", "item": "todo_3", "before": "todo_1"}"#))
        XCTAssertEqual(PaneInput.delete(block: "todos", item: "todo_1").event,
                       json(#"{"kind": "delete", "block": "todos", "item": "todo_1"}"#))
        XCTAssertEqual(PaneInput.swipe(block: "needs_you", item: "post_812", action: "done").event,
                       json(#"{"kind": "swipe", "block": "needs_you", "item": "post_812", "action": "done"}"#))
        XCTAssertEqual(PaneInput.swipe(block: "needs_you", item: "post_812", action: "done").block, "needs_you")
    }

    /// What a pane's checklist shows at once, before its owner answers.
    func testAChecklistShowsEachInputAtOnce() {
        let list = PaneBlock.Checklist(items: [.init(id: "a", text: "One", done: false), .init(id: "b", text: "Two", done: false),
                                               .init(id: "c", text: "Three", done: true)], add: "Add", reorder: true)
        func ids(_ c: PaneBlock.Checklist) -> [String] { c.items.map(\.id) }
        XCTAssertEqual(list.applying(.check(block: "t", item: "a", done: true)).items.map(\.done), [true, false, true], "ticked where it is")
        XCTAssertEqual(ids(list.applying(.add(block: "t", text: "Four"))), ["a", "b", "new:Four", "c"], "after the open ones")
        XCTAssertEqual(ids(list.applying(.add(block: "t", text: "Four", after: "a"))), ["a", "new:Four", "b", "c"])
        XCTAssertEqual(list.applying(.editText(block: "t", item: "b", text: "2")).items[1].text, "2")
        XCTAssertEqual(ids(list.applying(.reorder(block: "t", item: "b", before: "a"))), ["b", "a", "c"])
        XCTAssertEqual(ids(list.applying(.reorder(block: "t", item: "a", after: "b"))), ["b", "a", "c"])
        XCTAssertEqual(ids(list.applying(.delete(block: "t", item: "b"))), ["a", "c"])
        XCTAssertEqual(list.applying(.delete(block: "t", item: "zz")), list, "a row that isn't here changes nothing")
        XCTAssertEqual(list.applying(.tap(block: "t")), list)
    }
}
