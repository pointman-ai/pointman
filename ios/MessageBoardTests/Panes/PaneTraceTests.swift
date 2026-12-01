import SwiftUI
import XCTest
#if os(macOS)
@testable import Message_Board
#else
@testable import MessageBoard
#endif

/// The waterfall block (EXT-53; docs/dev/panes.md, "The waterfall block"), on a real trace: patchbay's export of channel
/// 17856's security work (trace-17856.json, 7 agents, 27 runs, 1,138 spans; 17979 [17986]), as blocks.proto's block. It
/// decodes as the node checks it, grows by the shape's edits, groups repeated calls ("Bash ×12"), and folds idle gaps out
/// of its axis.
@MainActor
final class PaneTraceTests: XCTestCase {
    /// the fixture as the node sends it: one block, its view a waterfall (blocks.proto's)
    static func typedFixture() throws -> Components.Schemas.Block {
        let url = try XCTUnwrap(Bundle(for: PaneTraceTests.self).url(forResource: "trace-17856", withExtension: "json"))
        return try BoardV1.decode(Components.Schemas.Block.self, from: Data(contentsOf: url))
    }

    /// the fixture as a pane draws it: today's `waterfall` block (TypedBlocks)
    static func fixture() throws -> JSONValue { try XCTUnwrap(TypedBlocks.dict(try typedFixture())) }

    /// a card's input and output, made up (the fixture keeps none of the real runs')
    static let syntheticInput = #"{"command": "grep -c 'AAA Certificate Services' cacert.pem", "description": "Check the bundle"}"#
    static let syntheticOutput = "0\n(grep exits 1 when it finds nothing)"

    static func trace(_ block: JSONValue) throws -> PaneTrace {
        let read = PaneBlocks.decode(.array([block]))
        XCTAssertEqual(read.problems, [])
        guard case .waterfall(let t)? = read.blocks.first?.kind else { throw XCTSkip("not a waterfall: \(read.problems)") }
        return t
    }

    // MARK: decode

    func testDecodesTheRealTrace() throws {
        let t = try Self.trace(Self.fixture())
        XCTAssertEqual(t.title, "Security check after James's alert, 22 Oct (thread 17856)")
        XCTAssertEqual(t.state, .done)
        XCTAssertEqual(t.started, PaneTime.date("2026-10-22T02:18:00Z"))
        XCTAssertEqual(t.spans.count, 1138)
        XCTAssertEqual(Dictionary(grouping: t.spans, by: \.kind).mapValues(\.count), [.agent: 7, .run: 27, .llm: 514, .tool: 590])
        XCTAssertEqual(t.spans.filter { $0.state == .error }.count, 15)
        XCTAssertEqual(t.totals, PaneTrace.Totals(ms: 4515660, cost: 69.41, tokens: 2455096, tokensCached: 216273872,
                                                  llmCalls: 514, toolCalls: 590, errors: 15))
        let first = try XCTUnwrap(t.spans.first)
        XCTAssertEqual(first.id, "a:pm-cli")
        XCTAssertNil(first.parent)
        XCTAssertEqual(first.model, "claude-opus-5-5")
        XCTAssertEqual(first.cost, 7.1063)
        let call = try XCTUnwrap(t.spans.first { $0.id == "t:toolu_01YEGBeb21Wct1qaWZ9ouqrx" })
        XCTAssertEqual(call.kind, .tool)
        XCTAssertEqual(call.name, "read_thread")
        XCTAssertEqual(call.detail, "17856")
        XCTAssertEqual(call.service, "Pointman")
        XCTAssertNil(call.input, "a set carries no input or output, and the fixture none of the real runs'")
        XCTAssertFalse(t.spans.contains { $0.input != nil || $0.output != nil })
        XCTAssertNil(call.cost, "a call's own cost isn't known")
        XCTAssertFalse(t.compact)
        XCTAssertNil(t.channel)
    }

    /// A waterfall in a typed post or pane (a View, waterfall.proto) reads as the block core's typed/blocks.py writes:
    /// enums as words, counts as numbers, every total, its agents by handle; and the pane draws it with no problems.
    func testATypedWaterfallReadsAsItsBlock() throws {
        let b = try BoardV1.decode(Components.Schemas.Block.self, from: Data(#"""
        {"name": "tr", "view": {"waterfall": {"title": "t", "state": "STATE_LIVE", "channel": {"id": "ch_17856"}, "compact": true,
          "totals": {"ms": "1200", "costUsd": 0.5, "tokens": "300"},
          "spans": [{"id": "a", "kind": "KIND_AGENT", "name": "@a", "startMs": "0", "state": "STATE_RUNNING", "agent": {"name": "scene"}},
                    {"id": "b", "parent": "a", "kind": "KIND_LLM", "name": "think", "startMs": "10", "endMs": "900", "state": "STATE_OK",
                     "model": "opus", "tokensIn": "40"}]}}}
        """#.utf8))
        let got = try XCTUnwrap(TypedBlocks.dict(b))
        XCTAssertEqual(got, PaneFixture.json(#"""
        {"type": "waterfall", "id": "tr", "title": "t", "state": "live", "compact": true, "channel": 17856,
         "totals": {"ms": 1200, "cost_usd": 0.5, "tokens": 300, "tokens_cached": 0, "llm_calls": 0, "tool_calls": 0, "errors": 0},
         "spans": [{"id": "a", "kind": "agent", "name": "@a", "start_ms": 0, "state": "running", "agent": "scene"},
                   {"id": "b", "parent": "a", "kind": "llm", "name": "think", "start_ms": 10, "end_ms": 900, "state": "ok",
                    "model": "opus", "tokens_in": 40}]}
        """#))
        XCTAssertEqual(PaneBlocks.decode(.array([got])).problems, [])
    }

    /// What the node refuses (EXT-54) the app leaves out and says why; a parent it hasn't had yet puts a span at the top.
    func testLeavesOutWhatTheNodeWouldRefuse() {
        func problems(_ spans: String, state: String = "live") -> [String] {
            PaneBlocks.decode(PaneFixture.json(#"[{"type": "waterfall", "id": "tr", "title": "t", "state": "\#(state)", "spans": [\#(spans)]}]"#)).problems
        }
        let ok = #"{"id": "a", "parent": null, "kind": "agent", "name": "@a", "start_ms": 0, "end_ms": null, "state": "running"}"#
        XCTAssertEqual(problems(ok), [])
        XCTAssertEqual(problems(ok, state: "paused"), ["tr (waterfall): state must be live or done"])
        XCTAssertEqual(problems(ok + "," + ok), ["tr (waterfall): spans[1]: id a used twice"])
        XCTAssertEqual(problems(#"{"id": "b", "kind": "thought", "name": "x", "start_ms": 0, "state": "ok"}"#),
                       ["tr (waterfall): spans[0]: kind thought isn't agent, run, llm, tool or task"])
        XCTAssertEqual(problems(#"{"id": "b", "kind": "tool", "name": "x", "start_ms": 0, "state": "done"}"#),
                       ["tr (waterfall): spans[0]: state done isn't running, ok or error"])
        XCTAssertEqual(problems(#"{"id": "b", "kind": "tool", "name": "x", "state": "ok"}"#), ["tr (waterfall): spans[0]: no start_ms"])

        let orphan = PaneBlocks.decode(PaneFixture.json(#"""
            [{"type": "waterfall", "id": "tr", "title": "t", "state": "live", "compact": true, "channel": 17856, "spans": [
              {"id": "t1", "parent": "r:gone", "kind": "tool", "name": "Bash", "start_ms": 10, "end_ms": 5, "state": "ok"}]}]
            """#))
        guard case .waterfall(let t)? = orphan.blocks.first?.kind else { return XCTFail("\(orphan.problems)") }
        XCTAssertTrue(t.compact)
        XCTAssertEqual(t.channel, "17856", "a channel's number, as the extension sends it")
        let tree = PaneTrace.Tree(t)
        XCTAssertEqual(tree.roots, [0], "a parent it hasn't had: at the top")
        let axis = tree.axis(scope: nil, now: t.now())
        XCTAssertGreaterThanOrEqual(axis.x(max(t.spans[0].end ?? 0, t.spans[0].start)), axis.x(t.spans[0].start), "an end before its start: clamped")
    }

    /// Never in a post: a post's components name it, as the other blocks only panes use.
    func testAPostNamesItAsAPanesOwn() {
        let post = PostComponents(PaneFixture.json(#"[{"type": "waterfall", "id": "tr", "title": "t", "state": "done", "spans": []}]"#))
        guard case .empty(let title, let note)? = post.blocks.first?.kind else { return XCTFail("\(post.blocks)") }
        XCTAssertEqual(title, "Can't show this in a post")
        XCTAssertEqual(note, "“waterfall” blocks work in panes.")
    }

    // MARK: the edit flow

    typealias Span = Components.Schemas.WaterfallViewSpan

    /// An edit frame for the trace's pane: the spans put by id into its waterfall `tr`.
    static func put(_ spans: [Span], seq: UInt64) -> Frame {
        Frame(pane: .init(edit: .init(edits: [.init(putItems: .init(block: "tr", items: spans.map { .init(span: $0) }))]),
                          pane: .init("pane_trace"), seq: StreamFrames.text(seq)))
    }

    /// A live trace grows as the shape says (17979 [18057]), in edits: its new spans put as they start (running), each
    /// put again as it ends, then the block's own fields replaced with its spans kept (`totals`, `state`). Played through
    /// a pane, it ends as the export is.
    func testTheEditFlowEndsAsTheExport() throws {
        let block = try Self.typedFixture()
        let all = try XCTUnwrap(block.view?.waterfall?.spans)
        XCTAssertFalse(all.contains { $0.input != nil || $0.output != nil }, "a set carries no input or output (it would pass 1 MiB)")
        let cut = 600
        let at = try XCTUnwrap(all[cut].startMs.flatMap(Double.init))
        /// as the span was at `at`: running if it ended later, its cost not known yet
        func then(_ s: Span) -> (Span, ended: Bool) {
            guard let end = s.endMs.flatMap(Double.init), end > at else { return (s, true) }
            var o = s
            o.endMs = nil
            o.state = "STATE_RUNNING"
            o.costUsd = nil
            return (o, false)
        }
        var first = block
        first.view?.waterfall?.spans = all.prefix(cut).map { then($0).0 }
        first.view?.waterfall?.state = "STATE_LIVE"
        first.view?.waterfall?.totals = .init(ms: String(Int(at)))

        final class Sent: PaneLink {
            var frames: [Frame] = []
            func send(_ frame: Frame) { frames.append(frame) }
        }
        let link = Sent()
        let pane = PaneSession(PaneOpened(id: "pane_trace", extension: "trace", machine: "mac-m4", state: "opening"), link: link)
        pane.receive(PaneFrames.opened("pane_trace", "blocks", ["title": "Trace"]))
        pane.receive(Frame(pane: .init(pane: .init("pane_trace"), set: .init(blocks: [first]))))
        guard case .waterfall(let live)? = PaneBlocks.decode(try XCTUnwrap(pane.content)).blocks.first?.kind else { return XCTFail("no trace") }
        XCTAssertEqual(live.state, .live)
        XCTAssertEqual(live.spans.count, cut)
        XCTAssertFalse(live.spans.filter { $0.state == .running }.isEmpty, "some were running at the cut")
        XCTAssertTrue(PaneTrace.Tree(live).roots.contains { live.spans[$0].state == .running }, "an agent still at work")

        // what's left, 40 spans to an edit: the new spans as they'd start (running), then every end
        let puts = all[cut...].map { then($0).0 } + all.filter { !then($0).ended }
        var seq: UInt64 = 1
        for start in stride(from: 0, to: puts.count, by: 40) {
            pane.receive(Self.put(Array(puts[start..<min(start + 40, puts.count)]), seq: seq))
            seq += 1
        }
        var own = block                                                 // its totals and state, its spans kept
        own.view?.waterfall?.spans = nil
        pane.receive(Frame(pane: .init(edit: .init(edits: [.init(replace: .init(block: own, keepItems: true))]),
                                       pane: .init("pane_trace"), seq: StreamFrames.text(seq))))
        seq += 1
        XCTAssertFalse(pane.stale, "every edit applied")
        XCTAssertTrue(link.frames.isEmpty, "nothing asked again")
        let done = try Self.trace(Self.fixture())
        guard case .waterfall(let edited)? = PaneBlocks.decode(try XCTUnwrap(pane.content)).blocks.first?.kind else { return XCTFail("gone") }
        XCTAssertEqual(edited, done, "the edited trace is the export")
        XCTAssertEqual(pane.typed?.blocks?.first, block, "and kept as the node's own")

        // its card asks for a span's input and output, and the extension puts the span again with them (the set had none)
        pane.send(.openSpan(block: "tr", span: "t:toolu_01YEGBeb21Wct1qaWZ9ouqrx"))
        let event = try XCTUnwrap(link.frames.last.flatMap(PaneFrames.event))
        XCTAssertEqual(event["kind"] as? String, "open")
        XCTAssertEqual(event["block"] as? String, "tr")
        XCTAssertEqual(event["span"] as? String, "t:toolu_01YEGBeb21Wct1qaWZ9ouqrx")
        let n = try XCTUnwrap(edited.spans.firstIndex { $0.id == "t:toolu_01YEGBeb21Wct1qaWZ9ouqrx" })
        var opened = all[n]
        opened.input = #"{"thread_id": 17856}"#
        opened.output = "announcements"
        pane.receive(Self.put([opened], seq: seq))
        seq += 1
        guard case .waterfall(let filled)? = PaneBlocks.decode(try XCTUnwrap(pane.content)).blocks.first?.kind else { return XCTFail("gone") }
        XCTAssertEqual(filled.spans[n].input, #"{"thread_id": 17856}"#)
        XCTAssertEqual(filled.spans[n].output, "announcements")

        // an item of another kind doesn't apply: the pane asks for the whole set again
        let before = link.frames.count
        pane.receive(PaneFrames.edit("pane_trace", seq: seq, [["putItems": ["block": "tr", "items": [["list": ["id": "x", "title": "x"]]]]]]))
        XCTAssertTrue(pane.stale)
        XCTAssertEqual(link.frames.count, before + 1)
        XCTAssertNotNil(link.frames.last?.paneCtl?.resend)
    }

    /// What each edit costs at this size (applied, the content drawn and decoded, its tree, every row open), printed for
    /// the report. The bound only catches a slide into something far slower: a frame is 16 ms, and edits come a few a
    /// second.
    func testWhatAnEditCosts() throws {
        let typed = Components.Schemas.PaneContent(blocks: [try Self.typedFixture()])
        let span = try XCTUnwrap(typed.blocks?.first?.view?.waterfall?.spans?.last)
        let edit = Components.Schemas.PaneEdit(putItems: .init(block: "tr", items: [.init(span: span)]))
        var drawn: JSONValue?
        let apply = ContinuousClock().measure {
            let after = try? PaneEdits.apply(typed, [edit])
            drawn = after.map { .array(($0.blocks ?? []).compactMap { TypedBlocks.dict($0) }) }
        }
        XCTAssertNotNil(drawn)
        XCTAssertLessThan(apply, .milliseconds(500))
        let content = JSONValue.array([try Self.fixture()])
        let clock = ContinuousClock()
        var tree: PaneTrace.Tree!
        let decode = clock.measure { _ = PaneBlocks.decode(content) }
        let t = try Self.trace(Self.fixture())
        let build = clock.measure { tree = PaneTrace.Tree(t) }
        let all = Set(t.spans.map(\.id)).union(tree.groups.keys)
        var rows = 0
        let lay = clock.measure { rows = tree.rows(open: all).count }
        let folded = clock.measure { _ = tree.rows(open: []) }
        print("trace timings: edit applied and drawn \(apply), decode \(decode), tree \(build), \(rows) rows open \(lay), folded \(folded)")
        XCTAssertLessThan(decode + build, .milliseconds(500))
        XCTAssertLessThan(folded, .milliseconds(5))
    }

    // MARK: the tree

    func testFoldedToAgentsAtFirst() throws {
        let tree = PaneTrace.Tree(try Self.trace(Self.fixture()))
        let rows = tree.rows(open: [])
        XCTAssertEqual(rows.map(\.id), ["a:pm-cli", "a:cairn", "a:editor", "a:search", "a:routeman", "a:secfix-spark", "a:secfix-libs"])
        XCTAssertTrue(rows.allSatisfy { $0.foldable && !$0.open && $0.depth == 0 })
        XCTAssertEqual(rows.map { tree.below[tree.index[$0.id]!] }, [98, 194, 122, 248, 197, 150, 122], "+N when folded")
        XCTAssertEqual(rows.map { tree.errorsBelow[tree.index[$0.id]!] }, [1, 0, 1, 5, 2, 2, 4])

        let pm = tree.rows(open: ["a:pm-cli"])
        XCTAssertEqual(pm.prefix(3).map(\.id), ["a:pm-cli", "r:5220", "r:5251"])
        XCTAssertEqual(pm[1].parent, "a:pm-cli")
        XCTAssertEqual(pm.count, 9)
        XCTAssertEqual(tree.rows(open: Set(tree.spans.map(\.id)).union(tree.groups.keys)).count, 1205, "everything open: spans and groups")
    }

    /// Repeated calls group (17979 [18005]): a model call and the calls it asked for are a step, and steps in a row that
    /// call one tool are one row, "get_message ×5", until it's opened.
    func testRepeatsGroup() throws {
        let tree = PaneTrace.Tree(try Self.trace(Self.fixture()))
        XCTAssertEqual(tree.groups.count, 67)
        let runs = tree.spans.indices.filter { tree.spans[$0].kind == .run }
        XCTAssertEqual(runs.map { tree.children[$0].count }.reduce(0, +), 1104)
        XCTAssertEqual(runs.map { tree.items[$0].count }.reduce(0, +), 634, "a run's rows: 1,104 calls, 634 rows")

        let run = try XCTUnwrap(tree.index["r:5251"])
        let titles = tree.items[run].prefix(4).map { item -> String in
            switch item {
            case .span(let i): tree.spans[i].name
            case .group(let g): g.title
            }
        }
        XCTAssertEqual(titles, ["Bash ×2", "get_message ×5", "Model call", "post_message"])
        guard case .group(let g) = tree.items[run][1] else { return XCTFail("not a group") }
        XCTAssertEqual(g.members.count, 7, "two model calls and the five calls they asked for")
        XCTAssertEqual(g.members.filter { tree.spans[$0].kind == .tool }.count, 5)
        let open = tree.rows(open: ["a:pm-cli", "r:5251", g.id])
        let at = try XCTUnwrap(open.firstIndex { $0.id == g.id })
        XCTAssertEqual(open[(at + 1)...].prefix(7).map(\.parent), Array(repeating: g.id, count: 7))
        XCTAssertEqual(open[at + 1].depth, open[at].depth + 1)

        // a group keeps its id as it grows, so it stays open while calls come in
        let t = try Self.trace(Self.fixture())
        let second = try XCTUnwrap(g.members.filter { tree.spans[$0].kind == .tool }.dropFirst().first)
        var early = t
        early.spans = Array(t.spans.prefix(second + 1))
        let then = PaneTrace.Tree(early)
        let grown = try XCTUnwrap(then.groups[g.id])
        XCTAssertEqual(grown.count, 2)
        XCTAssertLessThan(grown.count, g.count)
    }

    func testSlowestIsEachAgentsSlowestCall() throws {
        let tree = PaneTrace.Tree(try Self.trace(Self.fixture()))
        XCTAssertEqual(tree.slowest.count, 7)
        let pm = try XCTUnwrap(tree.slowest.first { tree.spans[$0].agent == "pm-cli" })
        XCTAssertEqual(tree.spans[pm].name, "Bash")
        XCTAssertEqual(TraceText.duration(tree.spans[pm].end! - tree.spans[pm].start), "23s", "the mock's SLOWEST on @pm-cli")
    }

    /// Spans drawn by start, not list order (shipwright, 17979 [18084]).
    func testOrderIsByStart() {
        func s(_ id: String, _ start: Double) -> PaneTrace.Span {
            PaneTrace.Span(id: id, parent: "r", kind: .tool, name: id, start: start, end: start + 5, state: .ok)
        }
        let t = PaneTrace(title: "t", state: .done, totals: .init(), spans: [
            PaneTrace.Span(id: "r", kind: .run, name: "Run", start: 0, end: 100, state: .ok), s("late", 50), s("early", 10)])
        let tree = PaneTrace.Tree(t)
        XCTAssertEqual(tree.children[0].map { tree.spans[$0].id }, ["early", "late"])
    }

    func testFilterShowsMatchesAndWhatTheyreIn() throws {
        let tree = PaneTrace.Tree(try Self.trace(Self.fixture()))
        let rows = tree.rows(open: [], filter: "post_message")
        XCTAssertFalse(rows.isEmpty)
        for row in rows where row.parent == nil { XCTAssertTrue(row.open, "\(row.id): opened for the matches in it") }
        let hits = rows.filter { row in
            if case .span(let i) = row.item { return tree.spans[i].name == "post_message" }
            if case .group(let g) = row.item { return g.name == "post_message" }
            return false
        }
        XCTAssertEqual(hits.count, 53 - 2 * 3 + 3, "53 calls: three groups of two, and the rest one by one")
        XCTAssertTrue(tree.rows(open: [], filter: "no such tool").isEmpty)
    }

    // MARK: the axis

    /// Idle gaps over 30 s fold into a sliver each; shorter ones stay.
    func testIdleGapsFold() {
        let axis = TraceAxis.fitted([(0, 10_000), (45_000, 50_000), (70_000, 80_000)], from: 0, to: 80_000, now: 80_000)
        XCTAssertEqual(axis.breaks, [TraceAxis.Break(from: 10_000, to: 45_000)], "35 s folds, 20 s doesn't")
        XCTAssertEqual(axis.units, 80_000 - 35_000 + axis.breakWidth, accuracy: 0.001)
        XCTAssertEqual(axis.x(0), 0)
        XCTAssertEqual(axis.x(80_000), 1, accuracy: 0.0001)
        XCTAssertEqual(axis.x(45_000) - axis.x(10_000), axis.breakWidth / axis.units, accuracy: 0.0001)
        XCTAssertLessThan(axis.x(20_000), axis.x(30_000), "inside the break, still in order")
        for tick in axis.ticks(width: 800, every: 40) { XCTAssertFalse(tick.ms > 10_000 && tick.ms < 45_000, "no tick in a break: \(tick.ms)") }
        // while live, nothing after now is idle
        let live = TraceAxis.fitted([(0, 10_000)], from: 0, to: 120_000, now: 30_000)
        XCTAssertEqual(live.breaks, [])
    }

    /// The axis fits what's open: the whole trace folded to agents, an agent or run once it's opened.
    func testTheAxisFitsWhatsOpen() throws {
        let t = try Self.trace(Self.fixture())
        let tree = PaneTrace.Tree(t)
        let whole = tree.axis(scope: nil, now: t.now())
        XCTAssertEqual(whole.from, 108_724)
        XCTAssertEqual(whole.breaks.count, 2)
        XCTAssertEqual(whole.breaks.map { Int($0.length / 60_000) }, [21, 14], "minutes nobody was working")

        let cairn = try XCTUnwrap(tree.index["a:cairn"])
        let theirs = tree.axis(scope: .span(cairn), now: t.now())
        XCTAssertEqual(theirs.from, t.spans[cairn].start)
        XCTAssertEqual(theirs.breaks.count, 4)
        XCTAssertGreaterThan(theirs.breaks.reduce(0) { $0 + $1.length }, 60 * 60_000, "@cairn idles over an hour of its 75 minutes")

        // the scope is the innermost open agent or run the selection is in
        let rows = tree.rows(open: ["a:pm-cli", "r:5251"])
        XCTAssertEqual(tree.scope(for: "a:cairn", rows: rows), nil)
        XCTAssertEqual(tree.scope(for: "r:5220", rows: rows), tree.index["a:pm-cli"])
        XCTAssertEqual(tree.scope(for: "r:5251", rows: rows), tree.index["r:5251"])
        let inRun = try XCTUnwrap(rows.first { $0.parent == "r:5251" })
        XCTAssertEqual(tree.scope(for: inRun.id, rows: rows), tree.index["r:5251"])
    }

    /// While live, now runs on from `started`, and the axis has room past it that grows in steps.
    func testLiveRunsToNow() throws {
        var t = try Self.trace(Self.fixture())
        t.state = .live
        let start = Date(timeIntervalSince1970: 1_800_000_000)
        t.started = start
        let now = t.now(at: start.addingTimeInterval(t.last / 1000 + 60))
        XCTAssertEqual(now, t.last + 60_000, accuracy: 1)
        XCTAssertEqual(t.now(at: start), t.last, "never before what's already happened")
        let tree = PaneTrace.Tree(t)
        let a = tree.axis(scope: nil, now: now)
        let b = tree.axis(scope: nil, now: now + 1000)
        XCTAssertGreaterThan(a.to, now)
        XCTAssertEqual(a.to, b.to, "a second later the bars that don't run stay put")
    }

    // MARK: every machine (EXT-65)

    /// The real trace split across two machines by agent, the second's clock 30 s later, as Trace sends each.
    static func split() throws -> (whole: PaneTrace, parts: [PaneTrace.Part]) {
        var whole = try trace(fixture())
        whole.channel = "17856"
        let mine: Set<String> = ["pm-cli", "cairn", "editor"]
        var a = whole, b = whole
        a.spans = whole.spans.filter { mine.contains($0.agent ?? "") }
        b.spans = whole.spans.filter { !mine.contains($0.agent ?? "") }.map { s in
            var s = s
            s.start -= 30_000
            s.end = s.end.map { $0 - 30_000 }
            return s
        }
        b.started = whole.started?.addingTimeInterval(30)
        a.totals = .init(ms: nil, cost: 30, tokens: 100, llmCalls: 10, toolCalls: 20, errors: 1)
        b.totals = .init(ms: nil, cost: 39.41, tokens: 200, llmCalls: 5, toolCalls: 7, errors: 2)
        return (whole, [.init(machine: "mac-m4", block: "tr", trace: a), .init(machine: "nixos", block: "tr", trace: b)])
    }

    /// Every machine's agents in one waterfall (James, 17979 [18763]): ids prefixed with their machine, times moved onto
    /// the earliest start, the totals added up again, and each agent's machine in its dim detail.
    func testEveryMachinesAgentsInOneWaterfall() throws {
        let (whole, parts) = try Self.split()
        let merged = try XCTUnwrap(PaneTrace.merged(parts))
        XCTAssertEqual(merged.spans.count, whole.spans.count)
        XCTAssertEqual(merged.started, whole.started)
        let tree = PaneTrace.Tree(merged)
        XCTAssertEqual(tree.roots.map { merged.spans[$0].id },
                       ["mac-m4/a:pm-cli", "mac-m4/a:cairn", "mac-m4/a:editor", "nixos/a:search", "nixos/a:routeman",
                        "nixos/a:secfix-spark", "nixos/a:secfix-libs"])
        for s in merged.spans {
            let own = try XCTUnwrap(PaneTrace.origin(s.id))
            let was = try XCTUnwrap(whole.spans.first { $0.id == own.span })
            XCTAssertEqual(s.start, was.start, accuracy: 0.5, s.id)
            XCTAssertEqual(s.parent, was.parent.map { "\(own.machine)/\($0)" })
        }
        XCTAssertEqual(merged.totals.cost ?? 0, 69.41, accuracy: 0.001)
        XCTAssertEqual(merged.totals.tokens, 300)
        XCTAssertEqual(merged.totals.errors, 3)
        XCTAssertEqual(merged.machines, ["mac-m4", "nixos"])
        XCTAssertEqual(tree.groups.count, PaneTrace.Tree(whole).groups.count, "repeats group as before")
        XCTAssertEqual(TraceText.dim(merged.spans[tree.roots[3]]), "Opus 5.5 · nixos")
        XCTAssertEqual(TraceText.kind(merged.spans[tree.roots[0]]), "Agent · Opus 5.5 · on mac-m4")
    }

    /// The same agent on two machines (`a:pm-cli` after a move; patchbay [18773]) is two rows, and each card's `open`
    /// goes back to its own machine's pane with that pane's own ids (loupe [18774]).
    func testTheSameAgentOnTwoMachinesOpensOnItsOwn() throws {
        func part(_ machine: String, _ block: String, at: Double) -> PaneTrace.Part {
            .init(machine: machine, block: block, trace: PaneTrace(title: "17979", state: .live, started: Date(timeIntervalSince1970: 1_800_000_000),
                totals: .init(), spans: [
                    .init(id: "a:pm-cli", kind: .agent, name: "@pm-cli", agent: "pm-cli", start: at, state: .running),
                    .init(id: "r:1", parent: "a:pm-cli", kind: .run, name: "Run 1", agent: "pm-cli", start: at, state: .running),
                    .init(id: "t:1", parent: "r:1", kind: .tool, name: "Bash", agent: "pm-cli", start: at + 10, end: at + 20, state: .ok)],
                channel: "17979"))
        }
        let parts = [part("mac-m4", "tr", at: 0), part("nixos", "tr-n", at: 5_000)]
        let merged = try XCTUnwrap(PaneTrace.merged(parts))
        let tree = PaneTrace.Tree(merged)
        XCTAssertEqual(tree.roots.map { merged.spans[$0].id }, ["mac-m4/a:pm-cli", "nixos/a:pm-cli"], "two rows, not one")
        XCTAssertEqual(tree.children[tree.roots[1]].map { merged.spans[$0].id }, ["nixos/r:1"])

        // the group's two panes, on one link: a card's open goes to the pane of the span's machine, unprefixed
        final class Sent: PaneLink {
            var frames: [Frame] = []
            func send(_ frame: Frame) { frames.append(frame) }
        }
        let link = Sent()
        let lead = PaneSession(PaneOpened(id: "pane_1", extension: "trace", machine: "mac-m4", state: "open", format: .blocks, group: [
            PaneOpened(id: "pane_1", extension: "trace", machine: "mac-m4", state: "open", format: .blocks),
            PaneOpened(id: "pane_2", extension: "trace", machine: "nixos", state: "open", format: .blocks)]), link: link)
        XCTAssertEqual(lead.everyID, ["pane_1", "pane_2"])
        let withAway = PaneSession(PaneOpened(id: "pane_1", extension: "trace", machine: "mac-m4", state: "open", format: .blocks, group: [
            PaneOpened(id: "pane_1", extension: "trace", machine: "mac-m4", state: "open", format: .blocks),
            PaneOpened(extension: "trace", machine: "jamess-macbook-air", state: "away", format: .blocks,
                       snapshot: .init(format: .blocks, blocks: .array([])))]), link: link)
        XCTAssertEqual(withAway.members.map(\.machine), ["jamess-macbook-air"], "an away machine is in the group, with its snapshot")
        XCTAssertEqual(withAway.members.first?.phase, .away(asOf: nil))
        XCTAssertEqual(withAway.everyID, ["pane_1"], "and has no pane to close")
        let panes = [lead] + lead.members
        for span in ["nixos/t:1", "mac-m4/t:1"] {
            let home = try XCTUnwrap(PaneTrace.home(of: span, in: parts))
            let pane = try XCTUnwrap(panes.first { $0.machine == home.part.machine })
            pane.send(.openSpan(block: home.part.block, span: home.span))
        }
        let sent = link.frames.map { ($0.pane?.pane?.id ?? "", PaneFrames.event($0)?["block"] as? String ?? "",
                                      PaneFrames.event($0)?["span"] as? String ?? "") }
        XCTAssertEqual(sent.map { $0.0 }, ["pane_2", "pane_1"])
        XCTAssertEqual(sent.map { $0.1 }, ["tr-n", "tr"])
        XCTAssertEqual(sent.map { $0.2 }, ["t:1", "t:1"])
        XCTAssertNil(PaneTrace.home(of: "t:1", in: parts), "a span that isn't merged has no machine to go to")
    }

    /// One Live list from every machine: a channel with runs on two machines is one trace, live while either part is,
    /// and the running ones come first.
    func testLiveJoinsAChannelAcrossMachines() throws {
        let (_, parts) = try Self.split()
        func compact(_ p: PaneTrace.Part, live: Bool, channel: String? = nil, started: Date? = nil) -> PaneTrace.Part {
            var t = p.trace
            t.compact = true
            t.state = live ? .live : .done
            if let channel { t.channel = channel }
            if let started { t.started = started }
            return .init(machine: p.machine, block: "\(p.machine)-\(t.channel ?? "")", trace: t)
        }
        let old = Date(timeIntervalSince1970: 1_700_000_000)
        let list = PaneTrace.live([compact(parts[0], live: false), compact(parts[1], live: true),
                                   compact(parts[0], live: false, channel: "999", started: old),
                                   compact(parts[0], live: true, channel: "500", started: old)])
        XCTAssertEqual(list.map(\.id), ["channel:17856", "channel:500", "channel:999"], "running ones first, newest first, then the ended")
        XCTAssertEqual(list[0].trace.state, .live, "live while either machine's part is")
        XCTAssertEqual(list[0].trace.machines, ["mac-m4", "nixos"])
        XCTAssertEqual(list[0].trace.spans.count, parts[0].trace.spans.count + parts[1].trace.spans.count)
        XCTAssertEqual(list[1].trace.machines, ["mac-m4"])
    }

    /// The hub keeps a group as one pane in its slot: each machine's frames reach its own pane (even one that beats the
    /// open's answer), and closing the slot closes every machine's pane on core.
    func testAGroupIsOnePaneInItsSlot() async throws {
        var sockets: [PaneHubTests.FakeSocket] = []
        var deleted: [String] = []
        let early = PaneFrames.set("pane_2", seq: 0, blocks: [["name": "e", "empty": ["title": "Nothing running"]]])
        let hub = PaneHub(connect: {
            let s = PaneHubTests.FakeSocket()
            sockets.append(s)
            return s
        }, open: { r in
            try? await Task.sleep(for: .milliseconds(20))
            sockets.last?.push(early)                                    // nixos is quicker than core's answer
            try? await Task.sleep(for: .milliseconds(20))
            let each = ["mac-m4", "nixos", "jamess-macbook-air"].enumerated().map { i, m in
                PaneOpened(id: "pane_\(i + 1)", extension: r.ext, machine: m, state: "opening", format: .blocks)
            }
            var first = each[0]
            first.group = each
            return first
        }, close: { deleted.append($0) })
        let slot = try await hub.open(PaneRequest(ext: "trace", open: "live", target: .object([:])))
        let lead = try XCTUnwrap(hub.session(slot))
        XCTAssertEqual(lead.everyID, ["pane_1", "pane_2", "pane_3"])
        XCTAssertEqual(lead.members.map(\.machine), ["nixos", "jamess-macbook-air"])
        try await Task.sleep(for: .milliseconds(50))
        XCTAssertNotNil(lead.members[0].content, "the frame that beat the answer reached nixos's pane")
        sockets[0].push(PaneFrames.set("pane_3", seq: 0, blocks: [PaneFrames.text("t", "air")]))
        try await Task.sleep(for: .milliseconds(50))
        XCTAssertNotNil(lead.members[1].content)
        XCTAssertNil(lead.content, "each machine's frames to its own pane")
        PaneHub.parkFor = .milliseconds(30)
        defer { PaneHub.parkFor = .seconds(2) }
        hub.close(slot)
        try await Task.sleep(for: .milliseconds(150))
        XCTAssertEqual(Set(deleted), ["pane_1", "pane_2", "pane_3"], "every machine's pane closed on core")
        sockets.forEach { $0.close() }
    }

    // MARK: core's traces (MB-1007)

    /// Trace's panes in a saved layout open as core's, nothing for the hub to open, and are saved back as core's.
    func testTraceLayoutsOpenCoresPanes() {
        let live = PaneLayout.Spec.ext("trace", open: "live", target: .object([:]))
        let channel = PaneLayout.Spec.ext("trace", open: "trace", target: .object(["channel": .number(17979)]))
        XCTAssertEqual(PanelLayoutBridge.content(live)?.pane, PaneLayout.Spec(["kind": .string("traces")]))
        XCTAssertEqual(PanelLayoutBridge.content(channel)?.pane, PaneLayout.Spec(["kind": .string("trace"), "channel": .string("ch_17979")]))
        XCTAssertEqual(CoreTrace(PanelLayoutBridge.content(channel)?.pane), .channel(17979))
        XCTAssertEqual(CoreTrace(extension: PaneLayout.Spec.ext("trace", open: "trace", target: .object(["channel": .string("ch_5")])).raw), .channel(5))
        XCTAssertNil(CoreTrace(PaneLayout.Spec.ext("cam", open: "live", target: .object([:]))))
        XCTAssertNil(PanelLayoutBridge.content(live)?.pane?.request(), "no extension's pane to open")
        let panel = Panel(content: PanelLayoutBridge.content(channel))
        let tree = PanelLayoutBridge.tree(.pane(channel), reusing: .leaf(panel))
        XCTAssertEqual(tree.leaves.map(\.id), [panel.id], "read back, the panel showing it stays")
        XCTAssertEqual(PanelLayoutBridge.node(tree), .pane(CoreTrace.channel(17979).spec), "saved as core's")
    }

    /// GetTrace and ListTraces, as core answers them, read as the waterfall and the navigator's list.
    func testTracesComeFromCore() async throws {
        defer { MachineNames.shared.forget() }      // machine_1 is mac-m4 only here
        ArchiveCore.reset()
        let api = API(baseURL: URL(string: "https://traces.test")!, token: "traces-\(UUID().uuidString)")
        BoardV1.answer(api, with: StubTransport { _, path, _ in
            path.hasSuffix("/me") ? (200, Data(#"{"me": {"id": "mem_9", "handle": "james", "name": "James", "kind": "KIND_PERSON", "workspaces": [{"id": "ws_1", "slug": "aurelio", "name": "Aurelio", "role": "ROLE_OWNER"}]}}"#.utf8))
                : (404, Data())
        })
        let url = try XCTUnwrap(Bundle(for: PaneTraceTests.self).url(forResource: "trace-17856", withExtension: "json"))
        let raw = try XCTUnwrap(try JSONSerialization.jsonObject(with: Data(contentsOf: url)) as? [String: Any])
        let view = try XCTUnwrap((raw["view"] as? [String: Any])?["waterfall"])
        ArchiveCore.answer = { req, _ in
            if req.url?.path.hasSuffix("/trace") == true { return (200, ["trace": ["view": view]]) }
            return (200, ["traces": ["days": 7, "items": [["id": "2800", "title": "Planning", "state": "STATE_LIVE", "start": "2026-11-30T20:00:00Z",
                                                          "agents": [["id": "mem_370", "name": "patchbay"]], "machines": [["id": "machine_1", "name": "mac-m4"]],
                                                          "totals": ["costUsd": 1.5, "toolCalls": "3"], "channel": ["id": "ch_2800"]]]],
                          "page": ["next": "200"]])
        }
        let wire = Wire(timeout: 5, reads: 5) { $0.protocolClasses = [ArchiveCore.self] }
        let trace = try await api.trace(channel: 17856, on: wire)
        XCTAssertEqual(trace?.spans.count, 1138)
        XCTAssertEqual(trace?.title, "Security check after James's alert, 22 Oct (thread 17856)")
        let (list, next) = try await api.traces(on: wire)
        XCTAssertEqual(list.items.map(\.channel), [2800])
        XCTAssertEqual(list.items.first?.agents, ["patchbay"])
        XCTAssertEqual(list.items.first?.state, .live)
        XCTAssertEqual(list.items.first?.totals.cost, 1.5)
        XCTAssertEqual(next, "200")
        XCTAssertTrue(list.more, "older ones to come")
        XCTAssertEqual(ArchiveCore.asked, ["GET /v1/workspaces/ws_1/trace?channel=ch_17856", "GET /v1/workspaces/ws_1/traces?limit=200"])
    }

    /// The stream's `traces_held` names the channels whose traces show, and each run event core sends for one is heard.
    func testTheStreamFollowsTheTracesShown() async throws {
        var sockets: [PaneHubTests.FakeSocket] = []
        let hub = PaneHub(connect: {
            let s = PaneHubTests.FakeSocket()
            sockets.append(s)
            return s
        }, open: { _ in throw CancellationError() })
        func held() -> [String]? { sockets.first?.sent.last?.tracesHeld.map { ($0.channels ?? []).compactMap(\.id) } }
        hub.hold(trace: "ch_2800")
        hub.hold(trace: "ch_2800")
        hub.hold(trace: "ch_17856")
        try await Task.sleep(for: .milliseconds(50))
        XCTAssertEqual(held(), ["ch_17856", "ch_2800"])
        let before = hub.traced["ch_2800"] ?? 0
        sockets.first?.push(Frame(event: .init(event: .init(channel: .init(id: "ch_2800"), runEvents: .init(run: .init(id: "run_1"))))))
        try await Task.sleep(for: .milliseconds(50))
        XCTAssertEqual(hub.traced["ch_2800"], before + 1)
        hub.release(trace: "ch_2800")
        XCTAssertEqual(held(), ["ch_17856", "ch_2800"], "another view still shows it")
        hub.release(trace: "ch_2800")
        XCTAssertEqual(held(), ["ch_17856"])
        hub.release(trace: "ch_17856")
        XCTAssertEqual(held(), [])
        sockets.forEach { $0.close() }
    }

    // MARK: the navigator (EXT-70)

    /// a machine's `traces` list as Trace 0.2.0 sends it (patchbay 17979 [19179])
    static func summaries(_ items: [[String: Any]], more: Bool = false, loading: Bool = false) throws -> PaneTraceSummaries {
        let block = try XCTUnwrap(PaneJSON.value(["type": "traces", "id": "recent", "days": 7, "more": more, "loading": loading,
                                                  "items": items] as [String: Any]))
        let read = PaneBlocks.decode(.array([block]))
        XCTAssertEqual(read.problems, [])
        guard case .traces(let list)? = read.blocks.first?.kind else { throw XCTSkip("not a traces list: \(read.problems)") }
        return list
    }

    static func item(_ channel: Int, _ title: String, live: Bool = false, start: String, end: String? = nil, agents: [String],
                     machine: String, cost: Double = 1, tokens: Double = 1000) -> [String: Any] {
        // how long, as Trace works it out: first to last activity (a running one's so far, here a minute)
        let ms = end.flatMap { e in PaneTime.date(e).flatMap { e in PaneTime.date(start).map { e.timeIntervalSince($0) * 1000 } } } ?? 60_000
        var o: [String: Any] = ["id": "\(channel)", "channel": channel, "title": title, "state": live ? "live" : "done", "start": start,
                                "agents": agents, "machines": [machine],
                                "totals": ["ms": ms, "cost_usd": cost, "tokens": tokens, "llm_calls": 3, "tool_calls": 5, "errors": 0]]
        o["end"] = end
        return o
    }

    func testDecodesATracesList() throws {
        let list = try Self.summaries([Self.item(17979, "agent-visualizers", live: true, start: "2026-10-23T01:00:00Z",
                                                 agents: ["loupe", "waterfall"], machine: "mac-m4"),
                                       Self.item(17856, "Security fixes", start: "2026-10-22T09:00:00.250Z", end: "2026-10-22T10:15:00Z",
                                                 agents: ["pm-cli"], machine: "nixos")], more: true, loading: true)
        XCTAssertEqual(list.days, 7)
        XCTAssertTrue(list.more)
        XCTAssertTrue(list.loading)
        XCTAssertEqual(list.items.map(\.channel), [17979, 17856])
        XCTAssertEqual(list.items[0].state, .live)
        XCTAssertNil(list.items[0].end)
        XCTAssertEqual(list.items[1].start, PaneTime.date("2026-10-22T09:00:00.250Z"), "milliseconds or not")
        XCTAssertEqual(list.items[1].totals.cost, 1)
        XCTAssertEqual(list.items[1].totals.llmCalls, 3)
        XCTAssertEqual(list.agents, ["loupe", "pm-cli", "waterfall"])
        XCTAssertEqual(list.machines, ["mac-m4", "nixos"])
        XCTAssertEqual(list.oldestEnd, PaneTime.date("2026-10-22T10:15:00Z"))

        let bad = try XCTUnwrap(PaneJSON.value(["type": "traces", "id": "recent", "items": [["id": "1", "state": "paused"]]] as [String: Any]))
        XCTAssertEqual(PaneBlocks.decode(.array([bad])).blocks.count, 0, "a state that isn't live or done leaves the list out")
        let post = PostComponents.inPost(PaneBlock(id: "recent", type: "traces", kind: .traces(list)))
        if case .empty = post.kind {} else { XCTFail("a traces list is a pane's own, not a post's") }
    }

    /// Every machine's list as one: a channel on two machines is one line, its agents and machines put together and its
    /// totals added up, live while either is; running ones first, then the latest to end.
    func testTracesMergeAcrossMachines() throws {
        let mac = try Self.summaries([
            Self.item(17979, "agent-visualizers", start: "2026-10-23T01:00:00Z", end: "2026-10-23T02:00:00Z", agents: ["loupe"], machine: "mac-m4"),
            Self.item(100, "Older", start: "2026-10-20T01:00:00Z", end: "2026-10-20T02:00:00Z", agents: ["cairn"], machine: "mac-m4"),
        ], more: true)
        let nixos = try Self.summaries([
            Self.item(17979, "agent-visualizers", live: true, start: "2026-10-23T00:30:00Z", agents: ["patchbay"], machine: "nixos", cost: 2),
            Self.item(200, "Newer", start: "2026-10-22T01:00:00Z", end: "2026-10-22T05:00:00Z", agents: ["cairn"], machine: "nixos"),
            Self.item(100, "Older", start: "2026-10-20T00:00:00Z", end: "2026-10-20T03:00:00Z", agents: ["cairn", "editor"], machine: "nixos"),
        ], loading: true)
        let now = try XCTUnwrap(PaneTime.date("2026-10-23T03:00:00Z"))
        let merged = PaneTraceSummaries.merged([mac, nixos], now: now)
        XCTAssertEqual(merged.items.map(\.channel), [17979, 200, 100], "the running one first, then the latest to end")
        let both = merged.items[0]
        XCTAssertEqual(both.state, .live, "live while any machine's part is")
        XCTAssertNil(both.end)
        XCTAssertEqual(both.agents, ["loupe", "patchbay"])
        XCTAssertEqual(both.machines, ["mac-m4", "nixos"])
        XCTAssertEqual(both.start, PaneTime.date("2026-10-23T00:30:00Z"), "the earliest start")
        XCTAssertEqual(both.totals.cost, 3)
        XCTAssertEqual(both.totals.tokens, 2000)
        XCTAssertEqual(both.totals.ms, 3_600_000, "running: the longest part so far (mac-m4's hour), not the sum")
        let older = merged.items[2]
        XCTAssertEqual(older.agents, ["cairn", "editor"], "each agent once, in Trace's order")
        XCTAssertEqual(older.totals.ms, 3 * 3_600_000, "ended: its first start to its last end")
        XCTAssertEqual(older.totals.cost, 2)
        XCTAssertTrue(merged.more, "older ones on any machine")
        XCTAssertTrue(merged.loading, "a machine still reading its week")
        XCTAssertEqual(merged.oldestEnd, PaneTime.date("2026-10-20T03:00:00Z"), "where the next page starts")
    }

    /// A search's words in the title or an agent's handle, the chips' agent, machine and project, and the list by day.
    func testSearchChipsAndDays() throws {
        let list = try Self.summaries([
            Self.item(17979, "Agent visualizers", live: true, start: "2026-10-23T01:00:00Z", agents: ["loupe", "waterfall"], machine: "mac-m4"),
            Self.item(17856, "Security fixes", start: "2026-10-23T00:00:00Z", end: "2026-10-23T00:40:00Z", agents: ["pm-cli"], machine: "nixos"),
            Self.item(1018, "Bug reports", start: "2026-10-22T09:00:00Z", end: "2026-10-22T10:00:00Z", agents: ["loupe"], machine: "nixos"),
            Self.item(649, "Mac app", start: "2026-10-19T09:00:00Z", end: "2026-10-19T10:00:00Z", agents: ["cairn"], machine: "mac-m4"),
        ])
        func channels(_ items: [PaneTraceSummaries.Item]) -> [Int] { items.compactMap(\.channel) }
        XCTAssertEqual(channels(list.filtered("")), [17979, 17856, 1018, 649])
        XCTAssertEqual(channels(list.filtered("security")), [17856], "a title's word, in any case")
        XCTAssertEqual(channels(list.filtered("@loupe")), [17979, 1018], "an agent's handle, with its @")
        XCTAssertEqual(channels(list.filtered("loupe bug")), [1018], "every word")
        XCTAssertEqual(channels(list.filtered("", agent: "loupe", machine: "nixos")), [1018])
        XCTAssertEqual(channels(list.filtered("", channels: [649, 17856])), [17856, 649], "a project's channels")
        XCTAssertEqual(channels(list.filtered("", channels: [])), [], "a project with none")

        var utc = Calendar(identifier: .gregorian)
        utc.timeZone = TimeZone(identifier: "UTC")!
        let now = try XCTUnwrap(PaneTime.date("2026-10-23T03:00:00Z"))
        let days = PaneTraceSummaries.sections(list.items, now: now, calendar: utc)
        XCTAssertEqual(days.map(\.title).prefix(3), ["Running", "Today", "Yesterday"])
        XCTAssertEqual(days.map { channels($0.items) }, [[17979], [17856], [1018], [649]])
        XCTAssertTrue(days[3].title.contains("19"), "an older day by its date: \(days[3].title)")
    }

    /// Older traces: `more` with the merged list's oldest end, as each machine's node reads it; and a pasted link.
    func testOlderTracesAndLinks() throws {
        let more = PaneInput.more(block: "recent", before: PaneTime.text(try XCTUnwrap(PaneTime.date("2026-10-20T02:00:00Z"))))
        XCTAssertEqual(more.event, .object(["kind": .string("more"), "block": .string("recent"), "before": .string("2026-10-20T02:00:00.000Z")]))
        XCTAssertEqual(more.block, "recent")

        XCTAssertEqual(TraceLinks.parse("pointman://channel/17979?post=18763")?.channel, 17979)
        XCTAssertEqual(TraceLinks.parse("  pointman://message/18763\n")?.post, 18763)
        XCTAssertNil(TraceLinks.parse("pointman://channel/17979")?.post)
        XCTAssertNil(TraceLinks.parse("agent visualizers"))
        XCTAssertNil(TraceLinks.parse("https://example.com/thread/1"))
        XCTAssertEqual(TraceNavigator.channel("ch_17979"), 17979)
        XCTAssertEqual(TraceNavigator.channel("17979"), 17979)
    }

    /// A running row counts and names the agents its bars draw (its live trace's), then any more the summary has
    /// (loupe, 17979 [19322]: "2 agents" over 7 bars).
    func testARunningRowsAgentsAreItsBars() throws {
        let trace = try Self.trace(Self.fixture())
        let item = PaneTraceSummaries.Item(id: "17856", channel: 17856, title: "Security fixes", state: .live, agents: ["cairn", "loupe"])
        XCTAssertEqual(TraceNavigator.agents(item, drawn: trace),
                       ["pm-cli", "cairn", "editor", "search", "routeman", "secfix-spark", "secfix-libs", "loupe"])
        XCTAssertEqual(TraceNavigator.agents(item, drawn: nil), ["cairn", "loupe"], "no bars: the summary's")
    }

    // MARK: words

    func testWords() {
        XCTAssertEqual(TraceText.model("claude-opus-5-5"), "Opus 5.5")
        XCTAssertEqual(TraceText.model("claude-fable-5-1"), "Fable 5.1")
        XCTAssertEqual(TraceText.model("gpt-5"), "gpt-5")
        XCTAssertEqual(TraceText.duration(964), "964ms")
        XCTAssertEqual(TraceText.duration(6_100), "6.1s")
        XCTAssertEqual(TraceText.duration(23_400), "23s")
        XCTAssertEqual(TraceText.duration(529_341), "8m 49s")
        XCTAssertEqual(TraceText.duration(4_515_660), "1h 15m")
        XCTAssertEqual(TraceText.tick(465_000), "7m 45s")
        XCTAssertEqual(TraceText.money(69.41), "$69.41")
        XCTAssertEqual(TraceText.money(nil), "—")
        XCTAssertEqual(TraceText.count(2_455_096), "2.46M")
        XCTAssertEqual(TraceText.count(216_273_872), "216M")
        XCTAssertEqual(TraceText.tool("Bash", service: "shell"), "apple.terminal")
        XCTAssertEqual(TraceText.tool("get_message", service: "Pointman"), "bubble.left.and.text.bubble.right")
    }

    // MARK: what it names opens it (MB-660)

    /// A run's card opens the run (span `r:5220` is run_5220), its agent and machine open from its kind line, an agent's
    /// span opens its profile, a tool call nothing; the trace's title opens its channel, and its menu lists the rest.
    func testItsRunsAgentsMachinesAndChannelOpen() throws {
        let t = try Self.trace(Self.fixture())
        let run = try XCTUnwrap(t.spans.first { $0.id == "r:5220" })
        XCTAssertEqual(run.link, Ref.run("run_5220"))
        XCTAssertEqual(Ref.run("run_5220").absoluteString, "pointman://run/run_5220")

        let made = PaneTrace.Span(id: "r:7", kind: .run, name: "Run 7", agent: "pm-cli", start: 0, state: .ok, machine: "mac-m4")
        XCTAssertEqual(made.named.map { $0.name }, ["@pm-cli", "mac-m4"])
        let line = RefLinks.linked(TraceText.kind(made), made.named)
        XCTAssertEqual(line.runs.compactMap { $0.link }, [Ref.member("pm-cli"), Ref.machine("mac-m4")])

        let agent = PaneTrace.Span(id: "a:pm-cli", kind: .agent, name: "@pm-cli", agent: "pm-cli", start: 0, state: .ok)
        XCTAssertEqual(agent.link, Ref.member("pm-cli"))
        let tool = PaneTrace.Span(id: "t:1", kind: .tool, name: "Bash", start: 0, state: .ok)
        XCTAssertNil(tool.link)
        XCTAssertNil(PaneTrace.Span(id: "run-7", kind: .run, name: "Run", start: 0, state: .ok).link)   // not a run's id

        var trace = PaneTrace(title: "Security check", state: .done, totals: .init(), spans: [agent, made], channel: "ch_17856")
        XCTAssertEqual(trace.channelNumber, 17856)
        XCTAssertEqual(trace.titleLinked.runs.compactMap { $0.link }, [Ref.channel(17856)])
        XCTAssertEqual(trace.refs.map { $0.url }, [Ref.channel(17856), Ref.member("pm-cli"), Ref.machine("mac-m4")])
        trace.channel = "17856"
        XCTAssertEqual(trace.channelNumber, 17856)
        trace.channel = nil
        XCTAssertNil(trace.titleLinked.runs.first?.link)
    }
}

#if os(iOS)
/// The trace on an iPad and an iPhone, by day and by night, into TRACE_RENDER_DIR (TEST_RUNNER_TRACE_RENDER_DIR): folded to
/// agents, @pm-cli's second run open with its error's card, and live.
@MainActor
final class PaneTraceRenderTests: XCTestCase {
    private func shoot(_ name: String, in dir: URL, wait: Double = 2, _ screen: @escaping () -> AnyView) async throws {
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        let device = UIDevice.current.userInterfaceIdiom == .pad ? "ipad" : "iphone"
        for style in [UIUserInterfaceStyle.light, .dark] {
            let window = UIWindow(windowScene: scene)
            window.windowLevel = .alert + 1
            window.overrideUserInterfaceStyle = style
            window.rootViewController = UIHostingController(rootView: screen())
            window.makeKeyAndVisible()
            try await Task.sleep(for: .seconds(wait))
            let image = UIGraphicsImageRenderer(bounds: window.bounds).image { _ in
                window.drawHierarchy(in: window.bounds, afterScreenUpdates: true)
            }
            window.isHidden = true
            let url = dir.appendingPathComponent("\(device)-trace-\(name)-\(style == .dark ? "dark" : "light").png")
            try XCTUnwrap(image.pngData()).write(to: url)
            print("render:", url.path)
        }
    }

    private func pane(_ view: some View) -> AnyView {
        AnyView(NavigationStack {
            view
                .navigationTitle("Trace")
                #if os(iOS)
                .navigationBarTitleDisplayMode(.inline)
                #endif
        }
        .lookScheme())
    }

    func testRenderTheTrace() async throws {
        guard let dir = ProcessInfo.processInfo.environment["TRACE_RENDER_DIR"].map({ URL(fileURLWithPath: $0) }) else {
            throw XCTSkip("TRACE_RENDER_DIR not set")
        }
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        let block = try PaneTraceTests.fixture()
        let blocks = PaneBlocks.decode(.array([block])).blocks
        var trace = try PaneTraceTests.trace(block)
        let error = "t:toolu_016UE4HZiyVHjT8wZUgd9vxT"
        // the error's input and output as the extension would patch them in: made up, not the run's own
        let errorAt = try XCTUnwrap(trace.spans.firstIndex { $0.id == error })
        trace.spans[errorAt].input = PaneTraceTests.syntheticInput
        trace.spans[errorAt].output = PaneTraceTests.syntheticOutput

        try await shoot("folded", in: dir) { self.pane(PaneBlocksView(blocks: blocks, enabled: true) { _ in }) }
        try await shoot("agent-open-card", in: dir) {
            self.pane(PaneTraceView(id: "tr", trace: trace, fills: true,
                                    start: .init(open: ["a:pm-cli", "r:5251", "g:l:5251:req_011CgGV6mJKPzUTW3PpB3zZn"],
                                                 selected: error, card: error)))
        }
        // live: two thirds of the way through, started that long ago
        var live = trace
        let cut = live.spans.count * 2 / 3
        let at = live.spans[cut].start
        live.spans = live.spans.prefix(cut).map { s in
            var s = s
            if (s.end ?? 0) > at { s.end = nil; s.state = .running; if s.kind == .agent || s.kind == .run { s.cost = nil } }
            return s
        }
        live.state = .live
        live.started = Date().addingTimeInterval(-at / 1000)
        try await shoot("live", in: dir) {
            self.pane(PaneTraceView(id: "tr", trace: live, fills: true, start: .init(open: ["a:routeman"], selected: "a:routeman")))
        }
        // EXT-55's Live pane: a list of compact traces, the running one first, then one that ended
        var running = live, ended = trace
        running.compact = true
        running.channel = "ch_17856"
        ended.compact = true
        ended.channel = "ch_17856"
        ended.title = "Release 32 checks"
        ended.started = Date().addingTimeInterval(-ended.last / 1000 - 12 * 60)
        let list = [PaneBlock(id: "now", type: "waterfall", kind: .waterfall(running)),
                    PaneBlock(id: "earlier", type: "waterfall", kind: .waterfall(ended))]
        try await shoot("live-list", in: dir) { self.pane(PaneBlocksView(blocks: list, enabled: true) { _ in }) }

        // EXT-65: a pane opened on every machine. A channel's waterfall from two machines, and the Live list of three,
        // the Air with nothing running
        let (_, parts) = try PaneTraceTests.split()
        func opened(_ id: String, _ machine: String, _ blocks: [[String: Any]]) throws -> PaneOpened {
            let value = try XCTUnwrap(PaneJSON.value(blocks))
            return PaneOpened(id: id, extension: "trace", machine: machine, state: "open", format: .blocks, title: "Trace",
                              snapshot: .init(format: .blocks, title: "Trace", blocks: value))
        }
        func waterfallBlock(_ t: PaneTrace, id: String = "tr", compact: Bool = false) throws -> [String: Any] {
            var o: [String: Any] = ["type": "waterfall", "id": id, "title": t.title, "state": t.state.rawValue,
                                    "channel": t.channel ?? "", "compact": compact,
                                    "totals": ["cost_usd": t.totals.cost ?? 0, "tokens": t.totals.tokens ?? 0]]
            o["started"] = t.started.map { ISO8601DateFormatter().string(from: $0) }
            o["spans"] = t.spans.map { s -> [String: Any] in
                var x: [String: Any] = ["id": s.id, "kind": s.kind.rawValue, "name": s.name, "detail": s.detail,
                                        "start_ms": s.start, "state": s.state.rawValue]
                x["parent"] = s.parent
                x["agent"] = s.agent
                x["model"] = s.model
                x["service"] = s.service
                x["end_ms"] = s.end
                x["cost_usd"] = s.cost
                return x
            }
            return o
        }
        var waterfall = try opened("pane_1", "mac-m4", [waterfallBlock(parts[0].trace)])
        waterfall.group = [waterfall, try opened("pane_2", "nixos", [waterfallBlock(parts[1].trace)])]
        try await shoot("group-waterfall", in: dir) {
            self.pane(PaneView(pane: PaneSession(waterfall, link: nil)).environment(\.paneScrolls, true))
        }
        var liveGroup = try opened("pane_3", "mac-m4", [waterfallBlock(parts[0].trace, id: "now", compact: true)])
        liveGroup.group = [liveGroup, try opened("pane_4", "nixos", [waterfallBlock(parts[1].trace, id: "now", compact: true)]),
                           try opened("pane_5", "jamess-macbook-air", [["type": "empty", "id": "e", "title": "Nothing running",
                                                                      "note": "Agents' work on jamess-macbook-air shows here."]])]
        try await shoot("group-live", in: dir) { self.pane(PaneView(pane: PaneSession(liveGroup, link: nil))) }

        // EXT-70: the trace navigator, the running one first (its agents' bars from its compact waterfall), then by day;
        // and a channel's trace open on its right (an iPhone: in its place, with Back)
        func iso(_ ago: Double) -> String { PaneTime.text(Date().addingTimeInterval(-ago)) }
        let recent = try PaneTraceTests.summaries([
            PaneTraceTests.item(17856, "Security fixes", live: true, start: iso(at / 1000), agents: ["pm-cli", "cairn", "editor", "search"],
                                machine: "mac-m4", cost: 41.2, tokens: 2_400_000),
            PaneTraceTests.item(17979, "Agent visualizers", start: iso(5 * 3600), end: iso(3600), agents: ["loupe", "waterfall", "patchbay"],
                                machine: "nixos", cost: 18.75),
            PaneTraceTests.item(1018, "Bug reports", start: iso(9 * 3600), end: iso(8 * 3600), agents: ["loupe"], machine: "mac-m4", cost: 2.1),
            PaneTraceTests.item(649, "Mac app", start: iso(30 * 3600), end: iso(28 * 3600), agents: ["cairn", "loupe"], machine: "mac-m4", cost: 6.4),
            PaneTraceTests.item(2141, "Projects", start: iso(80 * 3600), end: iso(79 * 3600), agents: ["shipwright"], machine: "nixos", cost: 0.9),
        ], more: true)
        try await shoot("navigator", in: dir) {
            self.pane(TraceNavigator(summaries: recent, live: [(id: "now", trace: running)], more: { _ in }))
        }
        try await shoot("navigator-open", in: dir) {
            self.pane(TraceNavigator(summaries: recent, live: [(id: "now", trace: running)], more: { _ in }, shown: (channel: 17856, trace: trace)))
        }
        // MB-1007: the same through core's panes, GetTrace and ListTraces stood in for
        let kept = (CoreTrace.getTrace, CoreTrace.listTraces)
        defer { (CoreTrace.getTrace, CoreTrace.listTraces) = kept }
        CoreTrace.getTrace = { _, _, compact in compact ? running : trace }
        CoreTrace.listTraces = { _, _, _ in (recent, nil) }
        try await shoot("core-traces", in: dir) { self.pane(CoreTrace.list.view) }
        try await shoot("core-trace", in: dir) { self.pane(CoreTrace.channel(17856).view) }
        CoreTrace.listTraces = { _, _, _ in throw URLError(.notConnectedToInternet) }
        try await shoot("core-traces-failed", in: dir) { self.pane(CoreTrace.list.view) }
    }
}
#endif
