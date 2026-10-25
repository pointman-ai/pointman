import SwiftUI
import XCTest
@testable import Message_Board

/// A workflow's graph on the Mac (FLOW-12): its keys while the canvas has them (h/l and j/k, gg and G, Return for a
/// node's details, o and d for the wires, [ and ] for a loop's times; d alone is the graph's, d d still the list's
/// Delete), the editor's ⌥⌘G, every fixture laid out, and the graph drawn by day and by night: a branch's dry run, a
/// for-each's second time through, and a loop core refuses (render-chunk lines).
@MainActor
final class WorkflowGraphMacTests: XCTestCase {
    private func act(_ keys: Keys, _ text: String, in place: String) -> String? {
        var last: KeyOutcome = .pass
        for step in text.split(separator: ">") {
            guard let stroke = KeyStroke(String(step)) else { return nil }
            last = keys.feed(stroke, scope: place, on: "mac")
        }
        if case .act(let id) = last { return id }
        return nil
    }

    func testTheGraphsKeys() {
        let keys = Keys()
        XCTAssertEqual(keys.problems, [])
        XCTAssertEqual(act(keys, "l", in: "graph"), "graph.next")
        XCTAssertEqual(act(keys, "left", in: "graph"), "graph.previous")
        XCTAssertEqual(act(keys, "j", in: "graph"), "graph.down")
        XCTAssertEqual(act(keys, "k", in: "graph"), "graph.up")
        XCTAssertEqual(act(keys, "g>g", in: "graph"), "graph.first")
        XCTAssertEqual(act(keys, "shift+g", in: "graph"), "graph.last")
        XCTAssertEqual(act(keys, "enter", in: "graph"), "graph.details")
        XCTAssertEqual(act(keys, "space", in: "graph"), "graph.details")
        XCTAssertEqual(act(keys, "o", in: "graph"), "graph.order_wires")
        XCTAssertEqual(act(keys, "d", in: "graph"), "graph.data_wires")
        XCTAssertEqual(act(keys, "]", in: "graph"), "graph.next_pass")
        XCTAssertEqual(act(keys, "[", in: "graph"), "graph.previous_pass")
        XCTAssertEqual(act(keys, "v", in: "graph"), "graph.all_values")
        XCTAssertEqual(act(keys, "f", in: "graph"), "graph.fit")
        XCTAssertEqual(act(keys, "d>d", in: "workflows"), "workflows.delete", "the list's d d is its own")
        XCTAssertEqual(act(keys, "opt+cmd+g", in: "workflows"), "workflows.graph")
        XCTAssertEqual(act(keys, "ctrl+cmd+delete", in: "workflows"), "workflows.reject")
        XCTAssertEqual(Keys.groupName("graph"), "In a Workflow's Graph")
    }

    /// Every fixture lays out on the Mac with room for each node, none on another in its column.
    func testEveryFixtureLaysOut() {
        for f in WorkflowGraphStandIn.fixtures {
            let layout = WorkflowGraphLayout.make(f.graph, kinds: WorkflowGraphStandIn.kinds)
            for column in layout.columns {
                let frames = column.compactMap { layout.placed[$0]?.frame }
                for (a, b) in zip(frames, frames.dropFirst()) { XCTAssertLessThanOrEqual(a.maxY, b.minY, f.name) }
            }
            XCTAssertGreaterThan(layout.size.width, WorkflowGraphLayout.width, f.name)
        }
    }

    /// The editor's graph comes from core, and Make opens on it: Graph | Steps, kept on this Mac.
    func testMakeOpensOnTheGraph() throws {
        let f = try XCTUnwrap(WorkflowGraphStandIn.fixture("Branch"))
        let editor = WorkflowEditor(name: "alert-triage", file: .init(name: "alert-triage", on: true, revision: 3, text: WorkflowsMacStandIn.chain),
                                    graph: f.graph, kinds: WorkflowGraphStandIn.kinds)
        XCTAssertEqual(editor.graph?.nodes.count, 6)
        XCTAssertFalse(editor.asText)
        XCTAssertEqual(WorkflowEditor.MakeShows(rawValue: "graph"), .graph)
        XCTAssertEqual(WorkflowEditor.makeShowsKey, "workflows.make_shows")
        let model = AppModel(api: API(baseURL: URL(string: "https://graph-make.example")!, token: "mb_graph_make"))
        let host = NSHostingView(rootView: WorkflowMakePage(editor: editor).frame(width: 860).environment(model))
        host.layout()
        XCTAssertGreaterThan(host.fittingSize.height, 200)
    }

    /// The canvas, its bar and a node's details, by day and by night (ImageRenderer draws no scroll view, so these are
    /// the panel's parts as it lays them out).
    func testRenderTheGraph() throws {
        func shoot(_ name: String, _ prefix: String, run: Bool, selected: String, pass: Int? = nil) throws {
            let f = try XCTUnwrap(WorkflowGraphStandIn.fixture(prefix))
            let kinds = WorkflowGraphStandIn.kinds
            let state = WorkflowGraphState(selected: selected)
            state.details = true
            state.pass = pass
            let trace = run ? f.dryRun : nil
            let layout = WorkflowGraphLayout.make(f.graph, kinds: kinds)
            let node = try XCTUnwrap(f.graph.node(selected))
            let view = VStack(alignment: .leading, spacing: Space.s) {
                Text(f.name).font(.headline)
                WorkflowGraphBar(graph: f.graph, kinds: kinds, run: trace, state: state)
                HStack(alignment: .top, spacing: Space.m) {
                    WorkflowGraphCanvas(graph: f.graph, kinds: kinds, layout: layout, run: trace, problems: f.problems, state: state)
                    WorkflowNodeDetails(node: node, graph: f.graph, kinds: kinds, run: trace,
                                        problems: f.problems.filter { $0.names(node: selected) }, pass: pass)
                        .frame(width: 280)
                }
            }
            .padding(16)
            for scheme in [ColorScheme.light, .dark] {
                let framed = view.background(scheme == .dark ? Color(white: 0.12) : .white).environment(\.colorScheme, scheme)
                let renderer = ImageRenderer(content: framed)
                renderer.scale = 2
                let rep = try XCTUnwrap(NSBitmapImageRep(data: try XCTUnwrap(renderer.nsImage?.tiffRepresentation)))
                logPNG("\(name)-\(scheme)", try XCTUnwrap(rep.representation(using: .png, properties: [:])))
            }
        }
        try shoot("graph-mac-branch-run", "Branch", run: true, selected: "i")
        try shoot("graph-mac-foreach-time2", "Loop", run: true, selected: "n", pass: 2)
        try shoot("graph-mac-loop-refused", "A loop back", run: false, selected: "f")
    }

    /// An agent's draft (FLOW-16): core's diff as a list, and on the canvas a node added, one changed and one removed
    /// (drawn from the diff's own shape), by day and by night.
    func testRenderADraft() throws {
        let d = try XCTUnwrap(WorkflowGraphStandIn.drafts.first)
        let live = try XCTUnwrap(WorkflowGraphStandIn.fixture(d.live)).graph
        let kinds = WorkflowGraphStandIn.kinds
        let drawn = d.diff.drawn(over: d.graph)
        let layout = WorkflowGraphLayout.make(drawn, kinds: kinds)
        let state = WorkflowGraphState(selected: "p")
        state.details = true
        let node = try XCTUnwrap(drawn.node("p"))
        let view = VStack(alignment: .leading, spacing: Space.m) {
            Text(d.name).font(.headline)
            WorkflowGraphDiffList(diff: d.diff, was: live)
            WorkflowGraphBar(graph: drawn, kinds: kinds, diff: d.diff, state: state)
            HStack(alignment: .top, spacing: Space.m) {
                WorkflowGraphCanvas(graph: drawn, kinds: kinds, layout: layout, diff: d.diff, state: state)
                WorkflowNodeDetails(node: node, graph: drawn, kinds: kinds, mark: d.diff.mark(node: "p"), was: live).frame(width: 300)
            }
        }
        .padding(16)
        for scheme in [ColorScheme.light, .dark] {
            let framed = view.background(scheme == .dark ? Color(white: 0.12) : .white).environment(\.colorScheme, scheme)
            let renderer = ImageRenderer(content: framed)
            renderer.scale = 2
            let rep = try XCTUnwrap(NSBitmapImageRep(data: try XCTUnwrap(renderer.nsImage?.tiffRepresentation)))
            logPNG("graph-mac-draft-\(scheme)", try XCTUnwrap(rep.representation(using: .png, properties: [:])))
        }
        XCTAssertEqual(layout.placed.count, 7, "the draft's six and the removed wake")
    }
}

enum WorkflowsMacStandIn {
    static let chain = """
    name = "Alert triage"
    on = true

    [trigger]
    kind = "webhook"

    [[step]]
    id = "p"
    post = { channel = "#alerts", text = "Alert" }
    """
}
