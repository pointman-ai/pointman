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

/// Posts with components (blocks version 2 on any post; James, thread 649 [16405]), as a stand-in core sends them.
enum PostFixture {
    static let at = "2026-10-21T02:40:00Z"

    static func author(_ handle: String, _ name: String, kind: String = "agent") -> String {
        #"{"id": "mem_\#(handle.count)", "handle": "\#(handle)", "name": "\#(name)", "kind": "\#(kind)"}"#
    }

    /// A post in thread 649, its blocks (a JSON list) at `version`.
    static func post(_ id: Int, by: String, _ text: String, minute: Int, blocks: String? = nil, version: Int? = PostComponents.version) -> String {
        let extra = blocks.map { #", "blocks": \#($0)"# + (version.map { #", "blocks_version": \#($0)"# } ?? "") } ?? ""
        return #"{"id": "post_\#(id)", "thread": "thr_649", "channel": "ch_3", "author": \#(by), "text": "\#(text)", "created_at": "2026-10-21T02:\#(String(format: "%02d", minute)):00Z"\#(extra)}"#
    }

    static let thread = #"{"id": "thr_649", "channel": "ch_3", "title": "UI/UX", "created_at": "2026-10-21T02:00:00Z", "replies": 2, "last_post_at": "\#(at)"}"#

    /// a chart/v1 spec as core keeps a checked one: p50 post latency by hour
    static let latency = #"{"spec_version": "1.0", "type": "line", "title": "Post latency, p50", "description": null, "data": {"columns": ["hour", "ms"], "rows": [["20:00", 212], ["21:00", 198], ["22:00", 240], ["23:00", 186], ["00:00", 171], ["01:00", 164], ["02:00", 158]]}, "encoding": {"x": {"field": "hour", "type": "ordinal", "label": null, "format": null, "timezone": null, "time_unit": null}, "y": {"field": "ms", "type": "quantitative", "label": "ms", "format": null, "timezone": null, "time_unit": null}, "series": null, "size": null, "label": null, "x2": null, "z": null}, "tooltip": null, "palette": "categorical", "options": {"stacked": false, "normalized": false, "grouped": false, "legend": false, "sorted_by": null, "sort_direction": "asc"}, "focus": null, "valence": null, "annotations": []}"#

    /// An agent's status report: a heading, three stats, a table and a chart.
    static let report = """
    [
      {"type": "heading", "id": "title", "text": "Release 18 is live", "level": 2, "subtitle": "core and both nodes, 02:40 UTC"},
      {"type": "stack", "id": "stats", "axis": "h", "children": [
        {"type": "stat", "id": "tests", "label": "Tests passed", "value": "1,284", "delta": "+36", "tone": "good"},
        {"type": "stat", "id": "deploy", "label": "Deploy took", "value": "4m 12s", "delta": "38s faster", "tone": "good"},
        {"type": "stat", "id": "errors", "label": "Errors, 1 h", "value": 3, "delta": "+2", "tone": "warn"}]},
      {"type": "table", "id": "parts", "columns": ["Part", "Version", "State"], "rows": [
        {"id": "core", "cells": ["core", "e722cf1a", "live"]},
        {"id": "mac", "cells": ["mac-m4 node", "0.11.4", "live"]},
        {"id": "nixos", "cells": ["nixos node", "0.11.4", "live"]},
        {"id": "apps", "cells": ["apps", "202610210056", "TestFlight"]}]},
      {"type": "chart", "id": "latency", "spec": \(latency)}
    ]
    """

    static let reportText = "Release 18 is live on core and both nodes: 1,284 tests passed, 3 errors in the last hour."

    /// Every display block in one post (the stack's three stats too), a table too wide for a phone, a list longer than
    /// its fold, and one type this app doesn't know.
    static let every = """
    [
      {"type": "heading", "id": "h", "text": "Every component", "level": 1, "subtitle": "blocks version 2 in a post"},
      {"type": "stack", "id": "row", "axis": "h", "gap": 8, "children": [
        {"type": "stat", "id": "s1", "label": "Open", "value": 12, "tone": "info"},
        {"type": "stat", "id": "s2", "label": "Done", "value": 40, "delta": "+5", "tone": "good"},
        {"type": "stat", "id": "s3", "label": "Blocked", "value": 2, "tone": "bad"}]},
      {"type": "text", "id": "t", "markdown": "Words as a post's: **bold**, `code` and [a link](https://pointman.ai)."},
      {"type": "meter", "id": "m", "label": "5 hours", "value": 3.2, "max": 5, "tone": "warn", "note": "resets 05:30"},
      {"type": "ring", "id": "r", "value": 7, "of": "10", "fill": 0.7, "tone": "good", "title": "Tasks", "detail": "3 to go", "link": "pointman://item/MB-1"},
      {"type": "table", "id": "wide", "tap": true, "columns": ["Agent", "Machine", "Branch", "Commit", "Tests", "Load", "Note"], "rows": [
        {"id": "a", "cells": ["chatblocks", "mac-m4", "loupe/chatblocks", "1a2b3c4d", "2,410", "38", "core, MCP and prompting"]},
        {"id": "b", "cells": ["blockpost", "mac-m4", "loupe/blockpost", "5e6f7a8b", "61", "41", "the apps' half, drawn here"]}]},
      {"type": "list", "id": "l", "tap": true, "more": true, "items": [
        {"id": "i1", "title": "Pushed loupe/blockpost", "subtitle": "5e6f7a8b", "icon": "arrow.up.circle", "tone": "good", "link": "https://github.com/pointman-ai/pointman/commit/5e6f7a8b", "swipe": [{"id": "done", "title": "Done"}]},
        {"id": "i2", "title": "Renders", "badge": 4}, {"id": "i3", "title": "Mac, day"}, {"id": "i4", "title": "Mac, night"},
        {"id": "i5", "title": "iPhone, day"}, {"id": "i6", "title": "iPhone, night"}, {"id": "i7", "title": "Decoding"},
        {"id": "i8", "title": "Phone fit"}, {"id": "i9", "title": "Previews"}, {"id": "i10", "title": "Keys"},
        {"id": "i11", "title": "Spec regen"}, {"id": "i12", "title": "Report"}]},
      {"type": "chart", "id": "c", "spec": \(latency)},
      {"type": "code", "id": "code", "text": "let blocks = message.components\\nPostComponentsView(components: blocks)", "language": "swift"},
      {"type": "diff", "id": "d", "files": [{"path": "ios/MessageBoard/Models/Board.swift", "status": "modified", "additions": 1, "deletions": 0,
        "patch": "@@ -391,2 +391,3 @@\\n     var blocks: [PostBlock]? = nil\\n+    var components: PostComponents? = nil\\n     var question: SessionQuestion? = nil"}]},
      {"type": "image", "id": "img", "file": "https://pointman.ai/missing.png", "alt": "A picture that isn't there"},
      {"type": "timeline", "id": "tl", "events": [
        {"id": "e1", "at": "2026-10-21T02:30:00Z", "who": "loupe", "kind": "comment", "markdown": "Looks good."},
        {"id": "e2", "at": "2026-10-21T02:35:00Z", "who": "ci", "kind": "passed"}]},
      {"type": "empty", "id": "e", "title": "No reviews yet", "note": "Ask someone to look"},
      {"type": "sparkle", "id": "future", "glitter": 11}
    ]
    """

    // MARK: typed (TYPES-11)

    /// `report`'s blocks as a typed post carries them: core's typed/blocks.py `block_pb` of each (a chart, a stat and a
    /// table as Chart, the heading as Text).
    static let typedReport = """
    [
      {"name": "title", "text": {"markdown": "Release 18 is live", "heading": {"level": 2, "subtitle": "core and both nodes, 02:40 UTC"}}},
      {"name": "stats", "layout": {"stack": {"children": [{"name": "tests", "chart": {"type": "TYPE_STAT", "title": "Tests passed", "data": {"columns": ["value", "delta"], "rows": [["1,284", "+36"]]}, "encoding": {"y": {"field": "value", "type": "FIELD_TYPE_NOMINAL"}}, "tone": "TONE_GOOD"}}, {"name": "deploy", "chart": {"type": "TYPE_STAT", "title": "Deploy took", "data": {"columns": ["value", "delta"], "rows": [["4m 12s", "38s faster"]]}, "encoding": {"y": {"field": "value", "type": "FIELD_TYPE_NOMINAL"}}, "tone": "TONE_GOOD"}}, {"name": "errors", "chart": {"type": "TYPE_STAT", "title": "Errors, 1 h", "data": {"columns": ["value", "delta"], "rows": [[3.0, "+2"]]}, "encoding": {"y": {"field": "value", "type": "FIELD_TYPE_QUANTITATIVE"}}, "tone": "TONE_WARN"}}], "horizontal": true}}},
      {"name": "parts", "chart": {"type": "TYPE_TABLE", "data": {"columns": ["Part", "Version", "State"], "rows": [["core", "e722cf1a", "live"], ["mac-m4 node", "0.11.4", "live"], ["nixos node", "0.11.4", "live"], ["apps", "202610210056", "TestFlight"]], "rowIds": ["core", "mac", "nixos", "apps"]}}},
      {"name": "latency", "chart": {"type": "TYPE_LINE", "title": "Post latency, p50", "data": {"columns": ["hour", "ms"], "rows": [["20:00", 212.0], ["21:00", 198.0], ["22:00", 240.0], ["23:00", 186.0], ["00:00", 171.0], ["01:00", 164.0], ["02:00", 158.0]]}, "encoding": {"x": {"field": "hour", "type": "FIELD_TYPE_ORDINAL"}, "y": {"field": "ms", "type": "FIELD_TYPE_QUANTITATIVE", "label": "ms"}}, "palette": "PALETTE_CATEGORICAL", "options": {}}}
    ]
    """

    /// `every`'s blocks, typed by core's `block_pb`: those its families can't hold whole (the ring's string `of`, the
    /// list's number badge, the diff, the image by link, the unknown sparkle) stay Custom, kept whole.
    static let typedEvery = """
    [
      {"name": "h", "text": {"markdown": "Every component", "heading": {"level": 1, "subtitle": "blocks version 2 in a post"}}},
      {"name": "row", "layout": {"stack": {"children": [{"name": "s1", "chart": {"type": "TYPE_STAT", "title": "Open", "data": {"columns": ["value"], "rows": [[12.0]]}, "encoding": {"y": {"field": "value", "type": "FIELD_TYPE_QUANTITATIVE"}}, "tone": "TONE_INFO"}}, {"name": "s2", "chart": {"type": "TYPE_STAT", "title": "Done", "data": {"columns": ["value", "delta"], "rows": [[40.0, "+5"]]}, "encoding": {"y": {"field": "value", "type": "FIELD_TYPE_QUANTITATIVE"}}, "tone": "TONE_GOOD"}}, {"name": "s3", "chart": {"type": "TYPE_STAT", "title": "Blocked", "data": {"columns": ["value"], "rows": [[2.0]]}, "encoding": {"y": {"field": "value", "type": "FIELD_TYPE_QUANTITATIVE"}}, "tone": "TONE_BAD"}}], "horizontal": true, "gap": 8.0}}},
      {"name": "t", "text": {"markdown": "Words as a post's: **bold**, `code` and [a link](https://pointman.ai)."}},
      {"name": "m", "chart": {"type": "TYPE_STAT", "title": "5 hours", "data": {"columns": ["value", "note"], "rows": [[3.2, "resets 05:30"]]}, "encoding": {"y": {"field": "value", "type": "FIELD_TYPE_QUANTITATIVE"}, "label": {"field": "note", "type": "FIELD_TYPE_NOMINAL"}}, "options": {"max": 5.0}, "tone": "TONE_WARN"}},
      {"name": "r", "custom": {"type": "ring", "value": {"@type": "type.googleapis.com/google.protobuf.Struct", "value": {"tone": "good", "fill": 0.7, "link": "pointman://item/MB-1", "detail": "3 to go", "title": "Tasks", "of": "10", "value": 7.0}}}},
      {"name": "wide", "chart": {"type": "TYPE_TABLE", "data": {"columns": ["Agent", "Machine", "Branch", "Commit", "Tests", "Load", "Note"], "rows": [["chatblocks", "mac-m4", "loupe/chatblocks", "1a2b3c4d", "2,410", "38", "core, MCP and prompting"], ["blockpost", "mac-m4", "loupe/blockpost", "5e6f7a8b", "61", "41", "the apps' half, drawn here"]], "rowIds": ["a", "b"]}, "tap": true}},
      {"name": "l", "custom": {"type": "list", "value": {"@type": "type.googleapis.com/google.protobuf.Struct", "value": {"more": true, "items": [{"icon": "arrow.up.circle", "subtitle": "5e6f7a8b", "link": "https://github.com/pointman-ai/pointman/commit/5e6f7a8b", "title": "Pushed loupe/blockpost", "swipe": [{"title": "Done", "id": "done"}], "id": "i1", "tone": "good"}, {"title": "Renders", "id": "i2", "badge": 4.0}, {"title": "Mac, day", "id": "i3"}, {"title": "Mac, night", "id": "i4"}, {"title": "iPhone, day", "id": "i5"}, {"title": "iPhone, night", "id": "i6"}, {"title": "Decoding", "id": "i7"}, {"title": "Phone fit", "id": "i8"}, {"title": "Previews", "id": "i9"}, {"title": "Keys", "id": "i10"}, {"title": "Spec regen", "id": "i11"}, {"title": "Report", "id": "i12"}], "tap": true}}}},
      {"name": "c", "chart": {"type": "TYPE_LINE", "title": "Post latency, p50", "data": {"columns": ["hour", "ms"], "rows": [["20:00", 212.0], ["21:00", 198.0], ["22:00", 240.0], ["23:00", 186.0], ["00:00", 171.0], ["01:00", 164.0], ["02:00", 158.0]]}, "encoding": {"x": {"field": "hour", "type": "FIELD_TYPE_ORDINAL"}, "y": {"field": "ms", "type": "FIELD_TYPE_QUANTITATIVE", "label": "ms"}}, "palette": "PALETTE_CATEGORICAL", "options": {}}},
      {"name": "code", "code": {"source": {"text": "let blocks = message.components\\nPostComponentsView(components: blocks)", "language": "swift"}}},
      {"name": "d", "custom": {"type": "diff", "value": {"@type": "type.googleapis.com/google.protobuf.Struct", "value": {"files": [{"deletions": 0.0, "status": "modified", "path": "ios/MessageBoard/Models/Board.swift", "patch": "@@ -391,2 +391,3 @@\\n     var blocks: [PostBlock]? = nil\\n+    var components: PostComponents? = nil\\n     var question: SessionQuestion? = nil", "additions": 1.0}]}}}},
      {"name": "img", "custom": {"type": "image", "value": {"@type": "type.googleapis.com/google.protobuf.Struct", "value": {"alt": "A picture that isn't there", "file": "https://pointman.ai/missing.png"}}}},
      {"name": "tl", "list": {"style": "STYLE_TIMELINE", "items": [{"id": "e1", "markdown": "Looks good.", "who": {"value": "mem_5"}, "at": "2026-10-21T02:30:00Z", "badge": "comment"}, {"id": "e2", "who": {"value": "mem_2"}, "at": "2026-10-21T02:35:00Z", "badge": "passed"}]}},
      {"name": "e", "empty": {"title": "No reviews yet", "note": "Ask someone to look"}},
      {"name": "future", "custom": {"type": "sparkle", "value": {"@type": "type.googleapis.com/google.protobuf.Struct", "value": {"glitter": 11.0}}}}
    ]
    """

    /// A typed post in thread 649 by `handle`: its words first, then `blocks` (a JSON list of typed Blocks).
    static func typedPost(_ id: Int, by handle: String, _ text: String, minute: Int, blocks: String? = nil) throws -> [String: Any] {
        let more = try blocks.map { try JSONSerialization.jsonObject(with: Data($0.utf8)) as? [[String: Any]] ?? [] } ?? []
        return Typed.post(id, thread: 649, author: handle.count, text: text, blocks: more,
                          at: "2026-10-21T02:\(String(format: "%02d", minute)):00Z")
    }

    /// What a typed answer about thread 649 links: its author, and the thread in #3.
    static func typedLinked(_ handle: String, _ name: String) -> [String: Any] {
        Typed.linked(members: [Typed.member(handle.count, handle, name: name), Typed.member(5, "loupe"), Typed.member(2, "ci")],
                     threads: [Typed.threadSummary(649)])
    }

}

/// A post's components (James, thread 649 [16405]): every display block read from a stand-in core and drawn under the
/// post's text, which stays its summary; taps only follow links; other versions are left alone; kept in the cache.
final class PostComponentsTests: XCTestCase {
    /// A post as /v1's events still carry it (until TYPES-6).
    private func decoded(_ post: String) throws -> Message {
        try XCTUnwrap(V1Models.message(try JSONDecoder().decode(BoardV1.Post.self, from: Data(post.utf8))))
    }

    /// A typed post as /next sends it, with what it links.
    private func typed(_ post: [String: Any], by handle: String, _ name: String) throws -> Message {
        try XCTUnwrap(V1Models.message(try BoardV1.decode(V1Models.TypedPost.self, from: Typed.json(post)), activity: nil,
                                       linked: Linked(try BoardV1.decode(Components.Schemas.Linked.self,
                                                                         from: Typed.json(PostFixture.typedLinked(handle, name))))))
    }

    /// Every block in the tree, depth first, through stacks.
    private func all(_ blocks: [PaneBlock]) -> [PaneBlock] {
        blocks.flatMap { b -> [PaneBlock] in
            if case .stack(let children, _, _) = b.kind { return [b] + all(children) }
            return [b]
        }
    }

    func testEveryDisplayBlockFromAStandInCore() async throws {
        let api = API(baseURL: URL(string: "https://components-\(UUID().uuidString).example")!, token: "mb_test")
        let me = #"{"me": {"id": {"value": "mem_1"}, "handle": "james", "name": "James", "kind": "KIND_PERSON", "workspaces": [{"id": {"value": "ws_1"}, "slug": "aurelio", "name": "Aurelio", "role": "ROLE_OWNER"}]}}"#
        let post = try PostFixture.typedPost(901, by: "blockpost", "Every component, under its summary.", minute: 40,
                                             blocks: PostFixture.typedEvery)
        BoardV1.answer(api, with: StubTransport { method, path, _ in
            if path.hasSuffix("/me") { return (200, Data(me.utf8)) }
            if method == "GET", path == Typed.path("/posts/post_901") {
                return (200, Typed.json(["post": post, "linked": PostFixture.typedLinked("blockpost", "Blockpost")]))
            }
            return (404, Data(#"{"error": {"code": "not_found", "message": "Not Found"}}"#.utf8))
        })
        let m = try await api.message(901)
        XCTAssertEqual(m.body, "Every component, under its summary.", "the text stays: previews, notifications and agents read it")
        XCTAssertNil(m.blocks, "not an extension's answer")
        let components = try XCTUnwrap(m.components)
        XCTAssertEqual(components.problems, [])
        let blocks = all(components.blocks)
        XCTAssertEqual(blocks.map(\.type), ["heading", "stack", "stat", "stat", "stat", "text", "meter", "ring", "table", "list", "chart",
                                            "code", "diff", "image", "timeline", "empty", "sparkle"])
        let byID = Dictionary(uniqueKeysWithValues: blocks.map { ($0.id, $0) })
        XCTAssertEqual(byID["h"]?.kind, .heading(text: "Every component", level: 1, subtitle: "blocks version 2 in a post"))
        XCTAssertEqual(byID["s2"]?.kind, .stat(label: "Done", value: "40", delta: "+5", tone: .done))
        XCTAssertEqual(byID["r"]?.kind, .ring(.init(value: "7", of: "10", fill: 0.7, tone: .done, title: "Tasks", detail: "3 to go",
                                                    link: "pointman://item/MB-1")), "a ring opens its link")
        guard case .table(let columns, let rows, let tap)? = byID["wide"]?.kind else { return XCTFail("table") }
        XCTAssertEqual(columns.count, 7)
        XCTAssertEqual(rows.map(\.id), ["a", "b"])
        XCTAssertFalse(tap, "nobody answers a tapped row")
        guard case .list(let items, let listTap, let more, let limit, _)? = byID["l"]?.kind else { return XCTFail("list") }
        XCTAssertEqual(items.count, 12)
        XCTAssertFalse(listTap)
        XCTAssertFalse(more, "nobody sends more rows: no spinner at the end")
        XCTAssertEqual(limit, PostComponents.listLimit, "a long list folds, then Show all")
        XCTAssertEqual(items.first?.link, "https://github.com/pointman-ai/pointman/commit/5e6f7a8b", "a row opens its link")
        XCTAssertEqual(items.first?.swipe, [], "nobody answers a swipe")
        guard case .chart(let spec)? = byID["c"]?.kind else { return XCTFail("chart") }
        XCTAssertEqual(spec.title, "Post latency, p50")
        guard case .diff(let files, _)? = byID["d"]?.kind else { return XCTFail("diff") }
        XCTAssertEqual(files.first?.lines.map(\.kind), [.hunk, .context, .added, .context])
        XCTAssertEqual(byID["future"]?.kind, .unknown("sparkle"), "drawn as empty, naming its type, as panes do")
    }

    /// A list's own `limit` wins; a short list has none; the blocks only panes use are named, not drawn.
    func testListsFoldAndPanesOwnBlocksAreNamed() throws {
        let m = try typed(try PostFixture.typedPost(902, by: "blockpost", "Two.", minute: 41, blocks: """
            [{"name": "short", "list": {"style": "STYLE_ROWS", "items": [{"id": "a", "title": "A"}]}},
             {"name": "mine", "list": {"style": "STYLE_ROWS", "items": [{"id": "a", "title": "A"}], "limit": 3}},
             {"name": "go", "input": {"actions": {"buttons": [{"id": "ok", "title": "OK"}]}}},
             {"name": "f", "input": {"form": {"fields": [{"id": "n", "kind": "KIND_TEXT"}]}}}]
            """), by: "blockpost", "Blockpost")
        let blocks = try XCTUnwrap(m.components?.blocks)
        guard case .list(_, _, _, let short, _) = blocks[0].kind, case .list(_, _, _, let mine, _) = blocks[1].kind else { return XCTFail("lists") }
        XCTAssertNil(short)
        XCTAssertEqual(mine, 3)
        XCTAssertEqual(blocks[2].kind, .empty(title: "Can't show this in a post", note: "“actions” blocks work in panes."))
        XCTAssertEqual(blocks[3].kind, .empty(title: "Can't show this in a post", note: "“form” blocks work in panes."))
    }

    /// A typed post with nothing past its words has none.
    func testATypedPostWithOnlyWordsHasNone() throws {
        let m = try typed(try PostFixture.typedPost(910, by: "rota", "Plain", minute: 46), by: "rota", "Rota")
        XCTAssertNil(m.components)
        XCTAssertNil(m.blocks)
        XCTAssertEqual(m.body, "Plain")
    }

    /// (/v1's posts, which events carry until TYPES-6) Version 1 is an extension's answer, drawn in place of its text
    /// as before; a version this app doesn't know, or none, draws the text alone.
    func testOnlyVersionTwoIsComponents() throws {
        let by = PostFixture.author("rota", "Rota")
        let v1 = try decoded(PostFixture.post(903, by: by, "Usage", minute: 42, blocks: #"[{"type": "text", "markdown": "**3** of 5"}]"#, version: 1))
        XCTAssertEqual(v1.blocks, [.text("**3** of 5")])
        XCTAssertNil(v1.components)
        XCTAssertNil(try decoded(PostFixture.post(904, by: by, "Later", minute: 43, blocks: PostFixture.report, version: 3)).components)
        XCTAssertNil(try decoded(PostFixture.post(905, by: by, "No version", minute: 44, blocks: PostFixture.report, version: nil)).components)
        XCTAssertNil(try decoded(PostFixture.post(906, by: by, "None", minute: 45, blocks: "[]")).components)
        XCTAssertNil(try decoded(PostFixture.post(907, by: by, "Plain", minute: 46)).components)
    }

    /// A post arriving in an event is drawn whole, its components with it.
    func testALivePostCarriesThem() throws {
        let post = try PostFixture.typedPost(908, by: "shipwright", PostFixture.reportText, minute: 47, blocks: PostFixture.typedReport)
        let event = try Typed.boardEvent(Typed.event("7", "post.created", ["post": post], channel: 3, thread: 649),
                                         linked: PostFixture.typedLinked("shipwright", "Shipwright"))
        let live = try XCTUnwrap(LivePosts.message(event))
        XCTAssertEqual(live.message.components?.blocks.map(\.type), ["heading", "stack", "table", "chart"])
        XCTAssertEqual(live.message.body, PostFixture.reportText)
    }

    /// Kept with the post in the thread cache, and read back the same.
    func testKeptInTheThreadCache() throws {
        let m = try typed(try PostFixture.typedPost(909, by: "shipwright", PostFixture.reportText, minute: 48, blocks: PostFixture.typedReport),
                          by: "shipwright", "Shipwright")
        XCTAssertEqual(m.components?.blocks.map(\.type), ["heading", "stack", "table", "chart"])
        let back = try JSONDecoder().decode(Message.self, from: JSONEncoder().encode(m))
        XCTAssertEqual(back.components, m.components)
        XCTAssertEqual(back.components?.blocks, m.components?.blocks)
        XCTAssertEqual(back, m)
    }

    /// Stats side by side where they fit at their narrowest, wrapping onto more rows where they don't, each row's tiles
    /// one width.
    func testStatsWrap() {
        let row = EvenRows(narrowest: 96, spacing: 12)
        XCTAssertEqual(row.columns(3, in: 332).n, 3, "an iPhone's post: three across")
        XCTAssertEqual(row.columns(3, in: 332).width, (332 - 24) / 3, accuracy: 0.01)
        XCTAssertEqual(row.columns(3, in: 290).n, 2, "narrower: two, then one")
        XCTAssertEqual(row.columns(3, in: 290).width, 139, accuracy: 0.01)
        XCTAssertEqual(row.columns(3, in: 80).n, 1)
        XCTAssertEqual(row.columns(3, in: 1200).n, 3, "never more columns than tiles")
        XCTAssertEqual(row.columns(3, in: 1200).width, 392, accuracy: 0.01, "stretched to fill the row")
    }
}
