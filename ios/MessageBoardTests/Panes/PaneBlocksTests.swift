import XCTest
#if os(macOS)
@testable import Message_Board
#else
@testable import MessageBoard
#endif

/// A pane with one block of every type (panes.md, "Blocks, version 2"), and one this app doesn't know.
enum PaneFixture {
    static func json(_ s: String) -> JSONValue {
        try! JSONDecoder().decode(JSONValue.self, from: Data(s.utf8))
    }

    /// the server's own first chart spec (chart-specs.json, in both test bundles)
    static func chart(_ bundle: Bundle) throws -> JSONValue {
        let url = try XCTUnwrap(bundle.url(forResource: "chart-specs", withExtension: "json"))
        guard case .array(let specs) = try JSONDecoder().decode(JSONValue.self, from: Data(contentsOf: url)) else {
            throw XCTSkip("chart-specs.json isn't a list")
        }
        return try XCTUnwrap(specs.first)
    }

    static func everyType(_ bundle: Bundle) throws -> JSONValue {
        guard case .array(var blocks) = json(every) else { fatalError() }
        blocks.insert(.object(["type": .string("chart"), "id": .string("loss"), "spec": try chart(bundle)]), at: 3)
        return .array(blocks)
    }

    static let every = """
    [
      {"type": "heading", "id": "title", "text": "PR 42 · Fix the keeper", "level": 1, "subtitle": "pointman-ai/pointman"},
      {"type": "stack", "id": "stats", "axis": "h", "gap": 8, "children": [
        {"type": "stat", "id": "adds", "label": "Added", "value": 120, "delta": "+12", "tone": "done"},
        {"type": "stat", "id": "dels", "label": "Removed", "value": 30.5, "tone": "needs_you"}]},
      {"type": "meter", "id": "five", "label": "5 hours", "value": 3.2, "max": 5, "tone": "warm", "note": "resets 14:30"},
      {"type": "tabs", "id": "tabs", "selected": "files", "tabs": [
        {"id": "talk", "title": "Conversation", "children": [
          {"type": "text", "id": "desc", "markdown": "Fixes **the keeper**.\\n\\n| a | b |\\n|---|---|\\n| 1 | 2 |"},
          {"type": "timeline", "id": "events", "events": [
            {"id": "e1", "at": "2026-10-08T10:00:00Z", "who": "james", "kind": "comment", "markdown": "Looks good"},
            {"id": "e2", "at": "2026-10-08T11:00:00Z", "who": "ci", "kind": "passed"}]}]},
        {"id": "files", "title": "Files", "children": [
          {"type": "diff", "id": "diff", "files": [{"path": "src/keeper.py", "status": "modified", "additions": 1, "deletions": 1,
            "patch": "@@ -1,2 +1,2 @@\\n-old = 1\\n+new = 2\\n same"}], "lines": [1, 2]},
          {"type": "code", "id": "code", "text": "def keep():\\n    return True", "language": "python", "path": "src/keeper.py",
           "lines": [2, 2], "start": 1}]}]},
      {"type": "table", "id": "checks", "columns": [{"id": "name", "title": "Check"}, "State"], "tap": true, "rows": [
        {"id": "r1", "name": "tests", "State": "passed"}, {"id": "r2", "cells": ["lint", "failed"]}]},
      {"type": "list", "id": "commits", "tap": true, "more": true, "items": [
        {"id": "c1", "title": "Fix the keeper", "subtitle": "abc1234", "badge": 3, "icon": "smallcircle.filled.circle", "tone": "working"}]},
      {"type": "image", "id": "shot", "file": "asset_1227", "alt": "A screenshot", "width": 320},
      {"type": "actions", "id": "review", "buttons": [
        {"id": "approve", "title": "Approve", "tone": "done"},
        {"id": "close", "title": "Close", "tone": "needs_you", "confirm": "Close PR 42?"}]},
      {"type": "form", "id": "add", "submit": "Add", "fields": [
        {"id": "name", "kind": "text", "label": "Name", "value": "work"},
        {"id": "token", "kind": "secret-ref", "label": "Token", "value": "rota.work"},
        {"id": "plan", "kind": "select", "label": "Plan", "choices": ["pro", {"value": "max", "title": "Max"}], "value": "max"},
        {"id": "on", "kind": "toggle", "label": "On", "value": true},
        {"id": "limit", "kind": "number", "label": "Limit", "value": 5}]},
      {"type": "credential", "id": "acct", "form": "account", "title": "Add a Claude account", "label": "work"},
      {"type": "empty", "id": "nothing", "title": "No reviews yet", "note": "Ask someone to look"},
      {"type": "sparkle", "id": "future", "glitter": 11}
    ]
    """
}

/// Panes (MB-342): blocks v2 decode from a `set` frame's content; a block that doesn't check is left
/// out and named in the problems, one the app doesn't know is drawn as empty.
final class PaneBlocksTests: XCTestCase {
    func decode(_ s: String) -> (blocks: [PaneBlock], problems: [String]) {
        PaneBlocks.decode(PaneFixture.json(s))
    }

    /// Every block in the tree, depth first, through stacks and tabs.
    func all(_ blocks: [PaneBlock]) -> [PaneBlock] {
        blocks.flatMap { b -> [PaneBlock] in
            switch b.kind {
            case .stack(let children, _, _): return [b] + all(children)
            case .tabs(let tabs, _): return [b] + tabs.flatMap { all($0.children) }
            default: return [b]
            }
        }
    }

    func testEveryTypeDecodes() throws {
        let (blocks, problems) = PaneBlocks.decode(try PaneFixture.everyType(Bundle(for: Self.self)))
        XCTAssertEqual(problems, [])
        let byID = Dictionary(uniqueKeysWithValues: all(blocks).map { ($0.id, $0) })
        XCTAssertEqual(Set(byID.values.map(\.type)),
                       ["stack", "tabs", "text", "heading", "stat", "meter", "table", "list", "chart", "code", "diff",
                        "image", "timeline", "actions", "form", "credential", "empty", "sparkle"])

        XCTAssertEqual(byID["title"]?.kind, .heading(text: "PR 42 · Fix the keeper", level: 1, subtitle: "pointman-ai/pointman"))
        guard case .stack(let stats, .h, let gap)? = byID["stats"]?.kind else { return XCTFail("stack") }
        XCTAssertEqual(stats.map(\.id), ["adds", "dels"])
        XCTAssertEqual(gap, 8)
        XCTAssertEqual(byID["adds"]?.kind, .stat(label: "Added", value: "120", delta: "+12", tone: .done))
        XCTAssertEqual(byID["dels"]?.kind, .stat(label: "Removed", value: 30.5.formatted(.number.precision(.fractionLength(0...2))),
                                                  delta: nil, tone: .needsYou))     // "30,5" where that's how it's written
        XCTAssertEqual(byID["five"]?.kind, .meter(label: "5 hours", value: 3.2, max: 5, tone: .warm, note: "resets 14:30"))

        guard case .tabs(let tabs, let selected)? = byID["tabs"]?.kind else { return XCTFail("tabs") }
        XCTAssertEqual(selected, "files")
        XCTAssertEqual(tabs.map(\.id), ["talk", "files"])
        XCTAssertEqual(tabs[0].children.map(\.id), ["desc", "events"])
        guard case .text(let markdown)? = byID["desc"]?.kind else { return XCTFail("text") }
        XCTAssertTrue(markdown.hasPrefix("Fixes **the keeper**."))
        guard case .timeline(let events)? = byID["events"]?.kind else { return XCTFail("timeline") }
        XCTAssertEqual(events.map(\.who), ["james", "ci"])
        XCTAssertEqual(events[1].kind, "passed")

        guard case .diff(let files, let lines)? = byID["diff"]?.kind else { return XCTFail("diff") }
        XCTAssertEqual(lines, [1, 2])
        XCTAssertEqual(files.first?.path, "src/keeper.py")
        XCTAssertEqual(files.first?.lines.map(\.kind), [.hunk, .removed, .added, .context], "split into lines once")
        XCTAssertEqual(byID["code"]?.kind, .code(.init(text: "def keep():\n    return True", language: "python",
                                                       path: "src/keeper.py", lines: 2...2, start: 1)))

        guard case .table(let columns, let rows, true)? = byID["checks"]?.kind else { return XCTFail("table") }
        XCTAssertEqual(columns.map(\.title), ["Check", "State"])
        XCTAssertEqual(rows, [.init(id: "r1", cells: ["tests", "passed"]), .init(id: "r2", cells: ["lint", "failed"])])
        XCTAssertEqual(byID["commits"]?.kind, .list(items: [.init(id: "c1", title: "Fix the keeper", subtitle: "abc1234", badge: "3",
                                                                  icon: "smallcircle.filled.circle", tone: .working)],
                                                    tap: true, more: true))
        guard case .chart(let spec)? = byID["loss"]?.kind else { return XCTFail("chart") }
        XCTAssertEqual(spec.title, "Loss by step")
        XCTAssertEqual(byID["shot"]?.kind, .image(file: "asset_1227", alt: "A screenshot", width: 320))
        guard case .actions(let buttons)? = byID["review"]?.kind else { return XCTFail("actions") }
        XCTAssertEqual(buttons.map(\.id), ["approve", "close"])
        XCTAssertEqual(buttons[1].confirm, "Close PR 42?")
        XCTAssertEqual(buttons[1].tone, .needsYou)

        guard case .form(let fields, let submit)? = byID["add"]?.kind else { return XCTFail("form") }
        XCTAssertEqual(submit, "Add")
        XCTAssertEqual(fields.map(\.kind), [.text, .secretRef, .select, .toggle, .number])
        XCTAssertEqual(fields[1].value, .string("rota.work"), "a secret-ref is a vault item's name")
        XCTAssertEqual(fields[2].choices, [.init(value: "pro", title: "pro"), .init(value: "max", title: "Max")])
        XCTAssertEqual(byID["acct"]?.kind, .credential(form: "account", title: "Add a Claude account", label: "work"),
                       "an extension's credentials form, opened in place")
        XCTAssertEqual(byID["nothing"]?.kind, .empty(title: "No reviews yet", note: "Ask someone to look"))
    }

    func testUnknownTypeIsDrawnAsEmptyNotAProblem() {
        let (blocks, problems) = decode(#"[{"type": "sparkle", "id": "s", "glitter": 11}]"#)
        XCTAssertEqual(blocks, [PaneBlock(id: "s", type: "sparkle", kind: .unknown("sparkle"))])
        XCTAssertEqual(problems, [])
    }

    func testBlocksThatDontCheckAreLeftOutAndSaid() {
        let (blocks, problems) = decode("""
        [
          {"type": "text", "id": "ok", "markdown": "fine"},
          {"type": "text", "markdown": "no id"},
          {"id": "notype", "markdown": "no type"},
          {"type": "text", "id": "nomd"},
          {"type": "text", "id": "ok", "markdown": "twice"},
          "a string",
          {"type": "heading", "id": "h", "text": 5},
          {"type": "meter", "id": "m", "label": "x", "value": 1, "max": 0},
          {"type": "actions", "id": "many", "buttons": [{"id": "1", "title": "a"}, {"id": "2", "title": "b"}, {"id": "3", "title": "c"},
            {"id": "4", "title": "d"}, {"id": "5", "title": "e"}, {"id": "6", "title": "f"}, {"id": "7", "title": "g"}]},
          {"type": "form", "id": "f", "fields": [{"id": "pw", "kind": "password"}]},
          {"type": "form", "id": "f2", "fields": [{"id": "s", "kind": "secret-ref", "value": {"plain": "sk-123"}}]},
          {"type": "credential", "id": "cr", "title": "Add one"},
          {"type": "table", "id": "t", "columns": ["a"], "rows": [{"a": 1}]},
          {"type": "list", "id": "l", "items": [{"id": "x", "title": "a"}, {"id": "x", "title": "b"}]},
          {"type": "chart", "id": "c", "spec": {"type": "line"}},
          {"type": "code", "id": "code", "text": "x", "lines": [5, 2]},
          {"type": "stack", "id": "st", "axis": "diagonal", "children": []},
          {"type": "image", "id": "img", "file": "asset_12", "width": 5e18}
        ]
        """)
        XCTAssertEqual(blocks.map(\.id), ["ok"])
        XCTAssertEqual(problems, [
            "blocks[1] (text): no id",
            "notype: no type",
            "nomd (text): no markdown",
            "ok (text): id used twice",
            "blocks[5]: not a block",
            "h (heading): text must be a string",
            "m (meter): max must be more than 0",
            "many (actions): 7 buttons: at most 6",
            "f (form): fields[0]: kind password isn't text, secret-ref, select, toggle or number",
            "f2 (form): fields[0]: a secret-ref's value is a vault item's name",
            "cr (credential): no form",
            "t (table): rows[0]: no id",
            "l (list): item id x used twice",
            "c (chart): spec isn't a chart/v1 spec",
            "code (code): lines must be [from, to]",
            "st (stack): axis must be v or h",
            "img (image): width must be 1 to 4096",
        ])
    }

    func testABadChildIsLeftOutItsParentKept() {
        let (blocks, problems) = decode("""
        [{"type": "tabs", "id": "tabs", "tabs": [{"id": "a", "title": "A", "children": [
           {"type": "stack", "id": "s", "children": [{"type": "stat", "id": "bad", "label": "x"}, {"type": "text", "id": "t", "markdown": "y"}]}]}]}]
        """)
        XCTAssertEqual(problems, ["bad (stat): no value"])
        guard case .tabs(let tabs, nil)? = blocks.first?.kind, case .stack(let children, .v, nil)? = tabs.first?.children.first?.kind else {
            return XCTFail("the tabs and stack stay")
        }
        XCTAssertEqual(children.map(\.id), ["t"])
    }

    func testContentThatIsntAListIsOneProblem() {
        let (blocks, problems) = PaneBlocks.decode(.object([:]))
        XCTAssertEqual(blocks, [])
        XCTAssertEqual(problems, ["blocks: not a list"])
    }

    func testTonesReadTheirNearestLook() {
        XCTAssertEqual(PaneTone(word: "needs_you"), .needsYou)
        XCTAssertEqual(PaneTone(word: "danger"), .needsYou)
        XCTAssertEqual(PaneTone(word: "success"), .done)
        XCTAssertEqual(PaneTone(word: "warning"), .warm)
        XCTAssertNil(PaneTone(word: "chartreuse"))
        let (blocks, problems) = decode(#"[{"type": "stat", "id": "s", "label": "x", "value": "1", "tone": "chartreuse"}]"#)
        XCTAssertEqual(problems, [], "a tone from a newer vocabulary is quiet, not a fault")
        XCTAssertEqual(blocks.first?.kind, .stat(label: "x", value: "1", delta: nil, tone: .quiet))
    }
}
