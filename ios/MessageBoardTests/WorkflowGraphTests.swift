import XCTest
@testable import MessageBoard

/// A workflow's graph in the apps (FLOW-12; the spec is FLOW-8's docs/dev/workflow-graph.md): core's JSON read with its
/// defaults left out, the generated client's parts as the apps' models, the ports each node shows, the layout (left to right in run order, a loop's way back not pushing
/// columns, pure nodes before their readers, the layout record over it), problems on the nodes and wires they name, a
/// run's trace time by time, the keys' moves, the editor reading it all beside the file, and the iPhone's pages. The 20
/// graphs are FLOW-8's fixtures (WorkflowGraphStandIn).
@MainActor
final class WorkflowGraphTests: XCTestCase {
    private let kinds = WorkflowGraphStandIn.kinds

    private func fixture(_ prefix: String) throws -> WorkflowGraphStandIn.Fixture {
        try XCTUnwrap(WorkflowGraphStandIn.fixture(prefix), prefix)
    }

    private func wire(_ g: WorkflowGraph, _ from: String, _ to: String) throws -> WorkflowGraph.Wire {
        try XCTUnwrap(g.wires.first { $0.from == from && $0.to == to }, "\(from) -> \(to)")
    }

    // MARK: core's JSON

    /// Every fixture reads, every wire meets a port on the canvas, and every problem names a node or a wire there.
    func testEveryFixtureDraws() {
        let all = WorkflowGraphStandIn.fixtures
        XCTAssertEqual(all.count, 20)
        XCTAssertEqual(kinds.byKind.count, 18)
        for f in all {
            let layout = WorkflowGraphLayout.make(f.graph, kinds: kinds)
            XCTAssertEqual(Set(layout.order), Set(f.graph.nodes.map(\.id)), f.name)
            for w in f.graph.wires {
                XCTAssertNotNil(WorkflowWireRoute(w, in: layout), "\(f.name): \(w.key)")
            }
            for p in f.problems where !p.whole {
                XCTAssertTrue(f.graph.nodes.contains { p.names(node: $0.id) } || f.graph.wires.contains { p.names($0) }, "\(f.name): \(p.at)")
            }
            XCTAssertEqual(f.dryRun != nil, f.problems.allSatisfy(\.warning) && f.graph.nodes.count < 50, "a dry run of each that saves: \(f.name)")
        }
    }

    /// The proto's JSON leaves out what's false, empty or zero; a run-order wire's value is never there, a data wire's
    /// always is, null too (21258 [21541]).
    func testCoresJSONWithItsDefaultsLeftOut() throws {
        let data = Data(#"""
        {"graph": {"nodes": [{"id": "t", "kind": "trigger.canary"}, {"id": "p", "kind": "post", "with": {"text": "Hi {{ t.memo }}", "channel": "#x"}}],
                   "wires": [{"from": "t.fire", "to": "p.in"}, {"from": "t.memo", "to": "p.text", "data": true, "derived": true}]},
         "wires": [{"wire": {"from": "t.fire", "to": "p.in"}, "iteration": 1}, {"wire": {"from": "t.memo", "to": "p.text"}, "value": null},
                   {"wire": {"from": "t.memo", "to": "p.text"}, "iteration": 2, "value": "AWS keys"}],
         "nodes": [{"node": "t"}, {"node": "p", "iteration": 2, "outcome": "failed"}]}
        """#.utf8)
        struct Got: Decodable { let graph: WorkflowGraph }
        let g = try JSONDecoder().decode(Got.self, from: data).graph
        XCTAssertEqual(g.nodes.map(\.id), ["t", "p"])
        XCTAssertEqual(g.nodes[0].with, [:])
        XCTAssertEqual(g.nodes[1].with["channel"], .string("#x"))
        XCTAssertEqual(g.wires[0], WorkflowGraph.Wire(from: "t.fire", to: "p.in"))
        XCTAssertTrue(g.wires[1].data && g.wires[1].derived)
        XCTAssertEqual(g.wires[1].fromNode, "t")
        XCTAssertEqual(g.wires[1].toPort, "text")
        XCTAssertEqual(g.wires[1].key, "t.memo -> p.text")

        let run = try JSONDecoder().decode(WorkflowGraphRun.self, from: data)
        XCTAssertNil(run.wires[0].value, "a token, no value")
        XCTAssertEqual(run.wires[1].value, .null, "a data wire's null is its value")
        XCTAssertEqual(run.wires[1].iteration, 1)
        XCTAssertEqual(run.value(g.wires[1], pass: 1)?.value, .null)
        XCTAssertEqual(run.value(g.wires[1], pass: nil)?.value, .string("AWS keys"))
        XCTAssertEqual(run.outcome("t"), "ran")
        XCTAssertEqual(run.outcome("p", pass: 2), "failed")
        XCTAssertEqual(run.passes(in: g), 2)

        let kind = try JSONDecoder().decode(WorkflowNodeKind.self, from: Data(#"""
        {"kind": "wake", "ports": [{"name": "in", "order": true, "required": true}, {"name": "agent", "type": "handle", "required": true, "literalOnly": true},
                                   {"name": "run", "out": true, "type": "text"}], "help": "Wakes an agent."}
        """#.utf8))
        XCTAssertEqual(kind.ports.map(\.id), ["in.in", "in.agent", "out.run"])
        XCTAssertTrue(kind.ports[1].literalOnly && kind.ports[1].required && !kind.ports[1].out)
        XCTAssertFalse(kind.pure)
    }

    /// The generated client's parts (FLOW-9's proto) as the apps' models: a file's graph with its literals, a dry run's
    /// trace (a run-order wire's entry has no value, a data wire's null is null), and the schema's node kinds.
    func testTheGeneratedClientsParts() throws {
        let got = try BoardV1.decode(Components.Schemas.GetWorkflowResponse.self, from: Data(#"""
        {"workflow": {"name": "x"}, "file": {"revision": 2, "text": ""},
         "graph": {"nodes": [{"id": "t", "kind": "trigger.canary"}, {"id": "p", "kind": "ask", "with": {"text": "Hi {{ t.memo }}", "options": ["a", "b"], "minutes": 30}}],
                   "wires": [{"from": "t.fire", "to": "p.in"}, {"from": "t.memo", "to": "p.text", "data": true, "derived": true}]}}
        """#.utf8))
        let g = try XCTUnwrap(got.graph.map(WorkflowGraph.init))
        XCTAssertEqual(g.nodes.map(\.kind), ["trigger.canary", "ask"])
        XCTAssertEqual(g.nodes[0].with, [:])
        XCTAssertEqual(g.nodes[1].with["text"], .string("Hi {{ t.memo }}"))
        XCTAssertEqual(g.nodes[1].with["options"], .array([.string("a"), .string("b")]))
        XCTAssertEqual(g.nodes[1].with["minutes"], .number(30))
        XCTAssertEqual(g.wires, [WorkflowGraph.Wire(from: "t.fire", to: "p.in"), WorkflowGraph.Wire(from: "t.memo", to: "p.text", data: true, derived: true)])

        let dry = try WorkflowCalls.dryRun(Data(#"""
        {"event": {}, "steps": [], "wires": [{"wire": {"from": "t.fire", "to": "p.in"}, "iteration": 1},
          {"wire": {"from": "t.memo", "to": "p.text", "data": true}, "iteration": 1, "value": null},
          {"wire": {"from": "t.memo", "to": "p.text", "data": true}, "iteration": 2, "value": "AWS keys"}],
         "nodes": [{"node": "t", "iteration": 1, "outcome": "ran"}, {"node": "p", "iteration": 2, "outcome": "failed"}]}
        """#.utf8))
        let trace = try XCTUnwrap(dry.trace)
        XCTAssertNil(trace.wires[0].value, "a token went along a run-order wire")
        XCTAssertEqual(trace.wires[1].value, .null, "a data wire's null")
        XCTAssertEqual(trace.wires[2].value, .string("AWS keys"))
        XCTAssertEqual(trace.outcome("p", pass: 2), "failed")
        XCTAssertNil(try WorkflowCalls.dryRun(Data(#"{"event": {}, "steps": []}"#.utf8)).trace, "a chain's dry run has none")

        let schema = try BoardV1.decode(Components.Schemas.GetWorkflowSchemaResponse.self, from: WorkflowGraphStandIn.schema(#"{"workflowSchema": {}}"#))
        let kinds = WorkflowSchema(try XCTUnwrap(schema.workflowSchema)).kinds
        XCTAssertEqual(kinds.byKind.count, 18)
        XCTAssertEqual(kinds["wake"]?.ports.first { $0.name == "agent" }?.literalOnly, true)
        XCTAssertEqual(kinds["field"]?.pure, true)
    }

    /// A save's 422 lists each problem in one shape, and the graph marks it.
    func testProblemsComeInOneShape() {
        let body = Data(#"{"error": {"message": "The file has 2 problems.", "problems": [{"code": "E_TYPE", "at": "t.event -> p.text", "message": "record cannot feed text.", "fix": "Insert a field node."}, {"code": "W_JOIN_EXITS", "at": "j", "message": "Only one ever fires.", "warning": true}]}}"#.utf8)
        let r = WorkflowCalls.refused(422, body)
        XCTAssertEqual(r.problems.map(\.onGraph), [
            WorkflowProblem(code: "E_TYPE", at: "t.event -> p.text", message: "record cannot feed text.", fix: "Insert a field node."),
            WorkflowProblem(code: "W_JOIN_EXITS", at: "j", message: "Only one ever fires.", warning: true),
        ])
        XCTAssertEqual(WorkflowCalls.Refused.Problem(at: "x", message: "y").onGraph, WorkflowProblem(at: "x", message: "y"), "an older core's: no code")
    }

    // MARK: the ports each node shows

    /// The schema's ports, a template's from its text, a const's type from its `with`, and a port no kind has that a
    /// wire names (a typo) drawn where core points.
    func testPortsOfANode() throws {
        let g = WorkflowGraph(nodes: [.init(id: "tp", kind: "template", with: ["text": .string("Hi {who}, about {what} and {who}")]),
                                      .init(id: "n", kind: "const", with: ["value": .number(3), "type": .string("number")]),
                                      .init(id: "t", kind: "trigger.canary")],
                              wires: [.init(from: "t.mems", to: "tp.who", data: true)])
        XCTAssertEqual(kinds.ports(of: g.nodes[0], in: g).filter { !$0.out }.map(\.name), ["who", "what"])
        XCTAssertEqual(kinds.ports(of: g.nodes[1], in: g).first { $0.out }?.type, "number")
        let typo = try XCTUnwrap(kinds.ports(of: g.nodes[2], in: g).first { $0.name == "mems" })
        XCTAssertTrue(typo.unknown && typo.out)
        XCTAssertEqual(kinds.type(of: g.wires[0], in: g), "any", "an unknown output carries any")
    }

    /// A node's rows: its run-order input and first exit on the header, data inputs that are required, wired or filled
    /// (the rest counted), and an action's `failed` exit only when it's wired.
    func testWhatEachNodeShows() throws {
        let chain = try fixture("Chain").graph
        let layout = WorkflowGraphLayout.make(chain, kinds: kinds)
        let post = try XCTUnwrap(layout.placed["p"])
        XCTAssertEqual(post.headIn, "in")
        XCTAssertEqual(post.headOut, "done")
        XCTAssertEqual(post.left.map(\.name), ["channel", "text"])
        XCTAssertEqual(post.hidden, 2, "thread and reply_to: optional, empty and unwired")
        XCTAssertEqual(post.right.map(\.name), ["post"], "no failed exit: nothing's wired to it")
        let wake = try XCTUnwrap(layout.placed["w"])
        XCTAssertEqual(wake.left.map(\.name), ["agent", "instructions", "thread"], "thread: wired from p.post")
        XCTAssertNil(try XCTUnwrap(layout.placed["t"]).headIn, "a trigger has no run-order input")

        let join = try XCTUnwrap(WorkflowGraphLayout.make(try fixture("Parallel").graph, kinds: kinds).placed["j"])
        XCTAssertEqual(join.headIn, "a")
        XCTAssertEqual(join.left.map(\.name), ["b", "x", "y"], "its second run-order input is a row")
    }

    // MARK: the layout

    /// A chain runs left to right, each node level with the one before, its wires straight along the headers.
    func testAChainRunsLeftToRight() throws {
        let g = try fixture("Chain").graph
        let layout = WorkflowGraphLayout.make(g, kinds: kinds)
        XCTAssertEqual(layout.columns, [["t"], ["p"], ["w"]])
        let ys = layout.order.compactMap { layout.placed[$0]?.frame.minY }
        XCTAssertEqual(Set(ys).count, 1, "one row")
        XCTAssertEqual(layout.anchor("t.fire", out: true)?.y, layout.anchor("p.in", out: false)?.y)
        XCTAssertLessThan(try XCTUnwrap(layout.placed["t"]).frame.maxX, try XCTUnwrap(layout.placed["p"]).frame.minX)
    }

    /// A branch: true's side over false's, and the fields it reads a column before their readers, under the run order.
    func testABranch() throws {
        let layout = WorkflowGraphLayout.make(try fixture("Branch").graph, kinds: kinds)
        XCTAssertEqual(layout.columns, [["t", "sev"], ["i", "ttl"], ["w", "p"]])
        XCTAssertLessThan(try XCTUnwrap(layout.placed["w"]).frame.minY, try XCTUnwrap(layout.placed["p"]).frame.minY, "true over false")
        XCTAssertGreaterThan(try XCTUnwrap(layout.placed["sev"]).frame.minY, try XCTUnwrap(layout.placed["t"]).frame.maxY, "under the trigger")
    }

    /// A for-each's way back into `next` doesn't push its column past its body's, and the body sits after it.
    func testALoopsWayBack() throws {
        let g = try fixture("Loop").graph
        let layout = WorkflowGraphLayout.make(g, kinds: kinds)
        XCTAssertEqual(layout.columns, [["t"], ["g"], ["f"], ["n", "s"]])
        let back = try XCTUnwrap(WorkflowWireRoute(try wire(g, "n.done", "f.next"), in: layout))
        let lowest = max(try XCTUnwrap(layout.placed["n"]).frame.maxY, try XCTUnwrap(layout.placed["f"]).frame.maxY)
        XCTAssertGreaterThan(back.mid.y, lowest, "the way back goes under them")
        // a cycle core refuses still draws
        XCTAssertEqual(WorkflowGraphLayout.make(try fixture("Order loops").graph, kinds: kinds).columns, [["t"], ["p"], ["q"]])
    }

    /// What nothing leads to sits in a column of its own past the rest; where the layout record puts a node, it sits.
    func testUnreachedNodesAndTheLayoutRecord() throws {
        let g = try fixture("A step nothing leads to").graph
        XCTAssertEqual(WorkflowGraphLayout.make(g, kinds: kinds).columns.last, ["q"])
        let moved = WorkflowGraphLayout.make(g, kinds: kinds, saved: ["p": CGPoint(x: 400, y: 300), "gone": .zero])
        XCTAssertEqual(moved.placed["p"]?.frame.origin, CGPoint(x: 400, y: 300))
        XCTAssertGreaterThanOrEqual(moved.size.height, 300 + (moved.placed["p"]?.frame.height ?? 0))
        XCTAssertNil(moved.placed["gone"])
    }

    // MARK: problems on the canvas

    /// A problem marks the node, port or wire it names: `t.event -> p.text`, `n.person`, `{{ a.b }} in c.d`, or a loop's
    /// `p -> q -> p`.
    func testProblemsNameWhatTheyreAbout() throws {
        let record = try fixture("A record wired into text")
        let p = try XCTUnwrap(record.problems.first { $0.code == "E_TYPE" })
        XCTAssertTrue(p.names(try wire(record.graph, "t.event", "p.text")))
        XCTAssertTrue(p.names(node: "p"))
        XCTAssertFalse(p.names(node: "t"))
        XCTAssertFalse(p.names(try wire(record.graph, "t.fire", "p.in")))

        let cycle = try fixture("Order loops")
        let c = try XCTUnwrap(cycle.problems.first)
        XCTAssertEqual(c.at, "p -> q -> p")
        XCTAssertTrue(c.names(try wire(cycle.graph, "q.done", "p.in")))
        XCTAssertFalse(c.names(try wire(cycle.graph, "t.fire", "p.in")))
        XCTAssertTrue(c.names(node: "q"))
        XCTAssertFalse(c.names(node: "t"))

        XCTAssertTrue(try XCTUnwrap(try fixture("A {{ }} in a who-field").problems.first).names(node: "n"))
        let ref = WorkflowProblem(code: "E_TYPE", at: "{{ t.event }} in p.text")
        XCTAssertTrue(ref.names(WorkflowGraph.Wire(from: "t.event", to: "p.text", data: true, derived: true)))
        XCTAssertFalse(ref.names(WorkflowGraph.Wire(from: "t.event", to: "p.text", data: true)), "only the wire the {{ }} made")
        XCTAssertTrue(ref.names(node: "p"))

        let limit = try XCTUnwrap(try fixture("Too many nodes").problems.first)
        XCTAssertEqual(limit.code, "E_LIMIT")
        XCTAssertTrue(limit.whole, "about the whole graph: listed, on no node")
        XCTAssertFalse(limit.names(node: "t"))
    }

    // MARK: a run on the graph

    /// A for-each's dry run: each item on its wire, time by time, the body's outcome each time, the loop's exit taken.
    func testAForEachsTimes() throws {
        let f = try fixture("Loop")
        let run = try XCTUnwrap(f.dryRun)
        let item = try wire(f.graph, "f.item", "n.text")
        XCTAssertEqual(run.passes(in: f.graph), 3)
        XCTAssertEqual(run.values(item).compactMap(\.value?.string), ["MB-12 Fix the build", "MB-31 Write the docs", "MB-40 Retry the deploy"])
        XCTAssertEqual(run.value(item, pass: 2)?.value, .string("MB-31 Write the docs"))
        XCTAssertEqual(run.value(item, pass: nil)?.value, .string("MB-40 Retry the deploy"), "no time picked: its last")
        XCTAssertEqual(run.value(try wire(f.graph, "g.items", "f.list"), pass: 3)?.iteration, 1, "read once: its only value")
        XCTAssertEqual(run.outcome("n", pass: 3), "ran")
        XCTAssertTrue(run.carried(try wire(f.graph, "f.finished", "s.in")))
        XCTAssertTrue(run.carried(try wire(f.graph, "n.done", "f.next")))
    }

    /// A branch's dry run takes one side: the other's wire carried nothing, and its node is skipped.
    func testABranchTakesOneSide() throws {
        let f = try fixture("Branch")
        let run = try XCTUnwrap(f.dryRun)
        XCTAssertTrue(run.carried(try wire(f.graph, "i.true", "w.in")))
        XCTAssertFalse(run.carried(try wire(f.graph, "i.false", "p.in")))
        XCTAssertEqual(run.outcome("p"), "skipped")
        XCTAssertEqual(run.value(try wire(f.graph, "sev.value", "i.a"), pass: nil)?.value, .string("high"))
        XCTAssertNil(run.outcome("ttl"), "a field nobody read has no outcome")
        XCTAssertEqual(run.passes(in: f.graph), 1)
    }

    // MARK: the keys' moves

    /// h/l along the columns, j/k in one, gg and G; a run's times step within it.
    func testMovingBetweenNodes() throws {
        let layout = WorkflowGraphLayout.make(try fixture("Branch").graph, kinds: kinds)
        let s = WorkflowGraphState()
        XCTAssertFalse(s.zoomed, "it opens fitted")
        s.move(.next, in: layout)
        XCTAssertEqual(s.selected, "t", "the first press: the trigger")
        XCTAssertTrue(s.zoomed, "and moves in")
        s.move(.next, in: layout)
        XCTAssertEqual(s.selected, "sev")
        s.move(.up, in: layout)
        XCTAssertEqual(s.selected, "t")
        s.move(.up, in: layout)
        XCTAssertEqual(s.selected, "t", "the top stays")
        s.move(.down, in: layout)
        XCTAssertEqual(s.selected, "sev")
        s.move(.last, in: layout)
        XCTAssertEqual(s.selected, "p")
        s.move(.next, in: layout)
        XCTAssertEqual(s.selected, "p", "the end stays")
        s.move(.previous, in: layout)
        XCTAssertEqual(s.selected, "w")
        s.move(.first, in: layout)
        XCTAssertEqual(s.selected, "t")

        s.step(-1, passes: 3)
        XCTAssertEqual(s.pass, 2, "from the last time back")
        s.step(-1, passes: 3)
        s.step(-1, passes: 3)
        XCTAssertEqual(s.pass, 1)
        s.step(5, passes: 3)
        XCTAssertEqual(s.pass, 3)
        s.step(1, passes: 1)
        XCTAssertNil(s.pass, "no loop: no times")
    }

    /// Every graph key is the Mac's, in the graph's own place, and ⌥⌘G is the editor's.
    func testTheGraphsKeys() {
        let ids = ["graph.next", "graph.previous", "graph.down", "graph.up", "graph.first", "graph.last", "graph.details",
                   "graph.order_wires", "graph.data_wires", "graph.next_pass", "graph.previous_pass", "graph.all_values", "graph.fit"]
        for id in ids {
            let a = Keys.shared.action(id)
            XCTAssertEqual(a?.on, ["mac"], id)
            XCTAssertEqual(a?.group, "graph", id)
            XCTAssertFalse(a?.defaults.isEmpty ?? true, id)
        }
        XCTAssertTrue(Keys.places.contains("graph"))
        XCTAssertEqual(Keys.shared.action("workflows.graph")?.defaults.map(\.description), ["opt+cmd+g"])
        XCTAssertEqual(Keys.shared.action("graph.data_wires")?.defaults.map(\.description), ["d"], "a key on its own: the graph's place only")
    }

    // MARK: the editor

    /// The editor reads the graph beside the file from a core that has it: the graph, the node kinds, the layout record
    /// and each run's trace; a dry run's trace comes with it. A graph file opens as text, on the graph.
    func testTheEditorReadsTheGraph() async throws {
        let (api, core) = standIn()
        let editor = WorkflowEditor(name: "stale-tasks")
        await editor.load(api)
        XCTAssertNil(editor.message)
        XCTAssertEqual(editor.graph?.nodes.map(\.id), ["t", "g", "f", "n", "s"])
        XCTAssertFalse(editor.kinds.isEmpty)
        XCTAssertEqual(editor.layout, [:])
        XCTAssertTrue(editor.asText, "a graph file: the fields can't show it")
        XCTAssertTrue(editor.text.contains("[[node]]") && editor.text.contains(#"kind = "foreach""#))
        XCTAssertEqual(editor.runs.map(\.id), [7])
        XCTAssertEqual(editor.traced(nil)?.run.id, 7)
        XCTAssertEqual(editor.traced(nil)?.trace.passes(in: try XCTUnwrap(editor.graph)), 3)
        await editor.test(api)
        XCTAssertEqual(editor.dryRun?.trace?.passes(in: try XCTUnwrap(editor.graph)), 3)
        XCTAssertTrue(core.asked.withLock { $0 }.contains { $0.hasSuffix("/workflows/stale-tasks/layout") })
    }

    /// A core without graphs: no graph, the steps as before, and nothing else asked for.
    func testAnOlderCoreHasNoGraph() async throws {
        let (api, core) = standIn()
        let editor = WorkflowEditor(name: "pr-review")
        await editor.load(api)
        XCTAssertNil(editor.message)
        XCTAssertNil(editor.graph)
        XCTAssertFalse(editor.asText, "a chain file: the fields")
        XCTAssertEqual(editor.file.steps.map(\.id), ["say"])
        XCTAssertFalse(core.asked.withLock { $0 }.contains { $0.contains("/layout") }, "no graph: no layout asked for")
    }

    /// An agent's draft (FLOW-16): the editor reads core's diff with the file, and the revision that runs as a graph for
    /// what a changed node was; Reject is RejectWorkflow, and the draft then no longer waits (`rejected_revision`).
    func testTheEditorReadsADraftsDiffAndRejectsIt() async throws {
        WorkflowGraphStandIn.rejected = []
        defer { WorkflowGraphStandIn.rejected = [] }
        let (api, core) = standIn()
        let editor = WorkflowEditor(name: WorkflowGraphStandIn.draftName)
        await editor.load(api)
        XCTAssertNil(editor.message)
        XCTAssertTrue(editor.draftWaiting)
        XCTAssertEqual(editor.savedBy, "graph-builer")
        let diff = try XCTUnwrap(editor.graphDiff, "core's diff")
        XCTAssertEqual(diff.against, 3)
        XCTAssertEqual(diff.nodesAdded.map(\.id), ["n"])
        XCTAssertEqual(diff.nodesRemoved.map(\.id), ["w"])
        XCTAssertEqual(diff.nodesChanged.map(\.id), ["p"])
        XCTAssertEqual(editor.liveGraph?.node("w")?.kind, "wake", "the revision that runs, as a graph")
        XCTAssertEqual(WorkflowGraphDiff.change(diff.nodesChanged[0], from: editor.liveGraph?.node("p")), "its literals changed: text")
        XCTAssertTrue(WorkflowEditor.rejects, "core takes Reject since 3abeab4d")
        let rejected = await editor.reject(api)
        XCTAssertTrue(rejected, editor.message ?? "")
        XCTAssertTrue(core.asked.withLock { $0 }.contains { $0.hasPrefix("POST ") && $0.hasSuffix("/workflows/alert-draft:reject") })
        XCTAssertFalse(editor.draftWaiting, "turned down, it no longer waits")
        XCTAssertNil(editor.graphDiff)
        let row = BoardV1.WorkflowListed(name: "x", title: "X", on: true, trigger: "webhook", revision: 4, liveRevision: 3)
        XCTAssertTrue(WorkflowList.draftWaiting(row))
        var turnedDown = row
        turnedDown.rejectedRevision = 4
        XCTAssertFalse(WorkflowList.draftWaiting(turnedDown))
        turnedDown.rejectedRevision = 3
        XCTAssertTrue(WorkflowList.draftWaiting(turnedDown), "a newer draft than the one turned down waits")
    }

    /// The draft's diff in the graph's own shapes: its marks, its removed nodes and wires put back to draw, what moved in a
    /// changed node, and the list's lines; no wire's text is built to find it or parsed.
    func testADraftsDiff() throws {
        let d = try XCTUnwrap(WorkflowGraphStandIn.drafts.first)
        let live = try fixture(d.live).graph
        XCTAssertEqual(d.diff.mark(node: "n"), .added)
        XCTAssertEqual(d.diff.mark(node: "p"), .changed)
        XCTAssertEqual(d.diff.mark(node: "w"), .removed)
        XCTAssertNil(d.diff.mark(node: "i"))
        XCTAssertEqual(d.diff.mark(WorkflowGraph.Wire(from: "i.true", to: "w.in")), .removed)
        XCTAssertEqual(d.diff.mark(WorkflowGraph.Wire(from: "ttl.value", to: "n.title", data: true, derived: true)), .added)
        XCTAssertNil(d.diff.mark(WorkflowGraph.Wire(from: "t.fire", to: "i.in")))

        let drawn = d.diff.drawn(over: d.graph)
        XCTAssertEqual(drawn.nodes.count, d.graph.nodes.count + 1, "the removed wake is drawn from the diff's own shape")
        XCTAssertEqual(drawn.node("w")?.with["agent"], .string("oncall"))
        XCTAssertTrue(drawn.wires.contains { $0.from == "i.true" && $0.to == "w.in" })
        let layout = WorkflowGraphLayout.make(drawn, kinds: kinds)
        for w in drawn.wires { XCTAssertNotNil(WorkflowWireRoute(w, in: layout), w.key) }
        XCTAssertLessThan(try XCTUnwrap(layout.placed["n"]).frame.minY, try XCTUnwrap(layout.placed["p"]).frame.minY, "true's side over false's")

        XCTAssertEqual(WorkflowGraphDiff.change(WorkflowGraph.Node(id: "x", kind: "wake"), from: WorkflowGraph.Node(id: "x", kind: "post")), "kind post → wake")
        XCTAssertEqual(WorkflowGraphDiff.change(WorkflowGraph.Node(id: "x", kind: "post"), from: nil), "its kind or literals changed")
        let lines = WorkflowGraphDiffList.lines(d.diff, was: live)
        XCTAssertEqual(lines.map(\.text), ["node n (Needs you)", "node p (Post): its literals changed: text", "node w (Wake an agent)",
                                            "wire i.true → n.in, run order", "wire ttl.value → n.title", "wire i.true → w.in, run order"])
        XCTAssertEqual(lines.map(\.mark), [.added, .changed, .removed, .added, .added, .removed])
        XCTAssertEqual(d.diff.summary, "1 node added, 1 changed, 1 removed · 2 wires added, 1 removed")
        XCTAssertTrue(WorkflowGraphDiff().isEmpty)
        XCTAssertEqual(WorkflowGraphDiff().summary, "No changes to the graph")
    }

    /// GetWorkflow's `diff` through the generated client: Nodes and Wires as the graph has them.
    func testTheGeneratedClientsDiff() throws {
        let got = try BoardV1.decode(Components.Schemas.GetWorkflowResponse.self, from: Data(#"""
        {"workflow": {"name": "x", "revision": 4, "liveRevision": 3, "rejectedRevision": 2}, "file": {"revision": 4, "text": ""},
         "diff": {"against": 3, "nodesAdded": [{"id": "n", "kind": "needs_you", "with": {"person": "james", "title": "Hi"}}],
                  "nodesRemoved": [{"id": "w", "kind": "wake", "with": {"agent": "oncall"}}], "nodesChanged": [{"id": "p", "kind": "post"}],
                  "wiresAdded": [{"from": "i.true", "to": "n.in"}], "wiresRemoved": [{"from": "i.true", "to": "w.in"}]}}
        """#.utf8))
        let d = WorkflowGraphDiff(try XCTUnwrap(got.diff))
        XCTAssertEqual(d.against, 3)
        XCTAssertEqual(d.nodesAdded, [WorkflowGraph.Node(id: "n", kind: "needs_you", with: ["person": .string("james"), "title": .string("Hi")])])
        XCTAssertEqual(d.nodesRemoved.first?.with["agent"], .string("oncall"))
        XCTAssertEqual(d.nodesChanged.map(\.id), ["p"])
        XCTAssertEqual(d.wiresAdded, [WorkflowGraph.Wire(from: "i.true", to: "n.in")])
        XCTAssertEqual(d.wiresRemoved, [WorkflowGraph.Wire(from: "i.true", to: "w.in")])
        XCTAssertEqual(got.workflow?.rejectedRevision, 2)
    }

    /// FLOW-10's runner visits a 3-item for-each 4 times (the last leaves by `finished`): the canvas counts 3 times
    /// through, from its `each` wires (loupe, 21258 [21768]).
    func testALoopsTimesLeaveOutItsExit() throws {
        let f = try fixture("Loop")
        func w(_ from: String, _ to: String, _ i: Int, _ v: JSONValue? = nil) -> WorkflowGraphRun.WireValue {
            .init(from: from, to: to, iteration: i, value: v)
        }
        let run = WorkflowGraphRun(wires: (1...4).map { w("g.items", "f.list", $0, .array([])) } + (1...3).map { w("f.each", "n.in", $0) }
                                   + (1...3).map { w("f.item", "n.text", $0, .string("item \($0)")) } + [w("f.finished", "s.in", 1)],
                                   nodes: (1...4).map { .init(node: "f", iteration: $0) })
        XCTAssertEqual(run.passes(in: f.graph), 3, "Time 3 of 3, not 4 of 4")
        XCTAssertEqual(try XCTUnwrap(f.dryRun).passes(in: f.graph), 3)
        XCTAssertEqual(run.passes(in: try fixture("Branch").graph), 4, "no for-each: the busiest data wire")
    }

    // MARK: the iPhone

    /// The iPhone reads and approves: a workflow opens on its graph (or its Log), an agent's draft first.
    func testTheIPhonesPages() {
        XCTAssertEqual(WorkflowPage.first(.make), .graph)
        XCTAssertEqual(WorkflowPage.first(.test), .graph, "no Test on the phone")
        XCTAssertEqual(WorkflowPage.first(.log), .log)
        XCTAssertEqual(WorkflowPage.shown(draft: false), [.graph, .log])
        XCTAssertEqual(WorkflowPage.shown(draft: true), [.draft, .graph, .log])
        XCTAssertEqual(WorkflowPage.allCases.map(\.title), ["Draft", "Graph", "Log"])
    }

    // MARK: the stand-in core

    /// A core with the fixtures' workflows (WorkflowGraphStandIn), a chain-file workflow and an agent's draft, answering
    /// the generated client and the plain requests alike; what it's asked, kept.
    private func standIn() -> (API, GraphCore.Type) {
        let api = API(baseURL: URL(string: "https://graph-\(UUID().uuidString).example")!, token: "mb_graph_tests")
        GraphCore.asked.withLock { $0 = [] }
        BoardV1.answer(api, with: StubTransport { method, path, _ in GraphCore.answer(method, path, body: nil) })
        let was = WorkflowCalls.wire
        WorkflowCalls.wire = Wire(timeout: 5, reads: 5) { $0.protocolClasses = [GraphCore.self] }
        addTeardownBlock { @MainActor in WorkflowCalls.wire = was }
        return (api, GraphCore.self)
    }

    /// A node's details link what they name (MB-660): ids by their kind, @handles, and a handle field's value as written;
    /// a channel's name or plain words stay words.
    func testDetailsLinkWhatTheyName() {
        XCTAssertEqual(WorkflowValueLinks.url("run_813"), Ref.run("run_813"))
        XCTAssertEqual(WorkflowValueLinks.url("post_21401")?.absoluteString, "pointman://message/21401")
        XCTAssertEqual(WorkflowValueLinks.url("thr_17856"), Ref.thread(17856))
        XCTAssertNil(WorkflowValueLinks.url("flow_3"))                  // refflow's workflow chips have those
        XCTAssertNil(WorkflowValueLinks.url("run_x"))
        let joined = WorkflowValueLinks.linked("← j.merged: run_813 · @loupe asked run_814")
        XCTAssertEqual(joined.runs.compactMap { $0.link }, [Ref.run("run_813"), Ref.member("loupe"), Ref.run("run_814")])
        XCTAssertEqual(WorkflowValueLinks.linked("= james", handle: true).runs.compactMap { $0.link }, [Ref.member("james")])
        XCTAssertTrue(WorkflowValueLinks.linked("= #eng", handle: true).runs.allSatisfy { $0.link == nil })
        XCTAssertTrue(WorkflowValueLinks.linked("= james").runs.allSatisfy { $0.link == nil })   // not a handle field
    }
}

/// The tests' core: the stand-in's graph workflows, `pr-review` (a chain file, and no graph: an older core), and
/// `task-review` with an agent's draft (revision 5) beside revision 4.
final class GraphCore: URLProtocol, @unchecked Sendable {
    static let asked = Locked<[String]>([])

    static func answer(_ method: String, _ path: String, body: Data?) -> (Int, Data) {
        var line = "\(method) \(path)"
        if let body, let o = try? JSONSerialization.jsonObject(with: body) as? [String: Any], let r = o["revision"] as? Int { line += " \(r)" }
        asked.withLock { $0.append(line) }
        func ok(_ s: String) -> (Int, Data) { (200, Data(s.utf8)) }
        if path.hasSuffix("/me") {
            return ok(#"{"me": {"id": {"value": "mem_9"}, "handle": "james", "name": "James", "kind": "KIND_PERSON", "workspaces": [{"id": {"value": "ws_1"}, "slug": "aurelio", "name": "Aurelio", "role": "ROLE_OWNER"}]}}"#)
        }
        if let a = WorkflowGraphStandIn.answer(method, path) { return a }
        let chain = ##"name = \"PR\"\non = true\n\n[trigger]\nkind = \"webhook\"\n\n[[step]]\nid = \"say\"\npost = { channel = \"#x\", text = \"hi\" }\n"##
        if path.hasSuffix("/workflows/pr-review") {
            return ok(#"{"workflow": {"name": "pr-review", "on": true, "revision": 4, "liveRevision": 4}, "file": {"revision": 4, "text": "\#(chain)"}}"#)
        }
        if path.contains("/workflows/task-review"), !path.contains("/runs"), !path.contains("/events"), !path.contains(":") {
            let revision = path.contains("revision=4") ? 4 : 5
            return ok(#"{"workflow": {"name": "task-review", "on": true, "revision": 5, "liveRevision": 4}, "file": {"revision": \#(revision), "text": "\#(chain)"}}"#)
        }
        if method == "POST", path.hasSuffix(":reject") { return ok("{}") }
        if path.contains("/runs") || path.contains("/events") || path.hasSuffix("/workflowSchema") || path.hasSuffix("/vault") { return ok("{}") }
        return (404, Data(#"{"error": {"code": "not_found", "message": "Not Found"}}"#.utf8))
    }

    override class func canInit(with request: URLRequest) -> Bool { true }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }
    override func stopLoading() {}

    override func startLoading() {
        guard let url = request.url else { return }
        var body = request.httpBody
        if body == nil, let stream = request.httpBodyStream {
            stream.open()
            var data = Data(), buffer = [UInt8](repeating: 0, count: 65_536)
            while stream.hasBytesAvailable {
                let n = stream.read(&buffer, maxLength: buffer.count)
                if n <= 0 { break }
                data.append(buffer, count: n)
            }
            stream.close()
            body = data
        }
        let path = url.path + (url.query.map { "?" + $0 } ?? "")
        let (status, data) = Self.answer(request.httpMethod ?? "GET", path, body: body)
        let response = HTTPURLResponse(url: url, statusCode: status, httpVersion: "HTTP/1.1", headerFields: ["Content-Type": "application/json"])!
        client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
        client?.urlProtocol(self, didLoad: data)
        client?.urlProtocolDidFinishLoading(self)
    }
}

/// The graph against a real core (FLOW-9, 10 and 11's), when GRAPH_CORE and GRAPH_TOKEN say where (TEST_RUNNER_… for
/// the simulator); skipped otherwise. The core has FLOW-8's valid fixtures saved under the stand-in's names, through
/// ValidateWorkflow and SaveWorkflow, alert-triage's `p` moved to (600, 300) in its layout record and fired through its
/// webhook, and an agent's draft of alert-draft (graphview's live.py, live2.py and redraft.py). The editor reads each
/// one's graph, node kinds, layout, diff and runs through the generated client, and a dry run's trace; nothing here
/// writes.
@MainActor
final class WorkflowGraphLiveTests: XCTestCase {
    private func api() throws -> API {
        let env = ProcessInfo.processInfo.environment
        guard let base = env["GRAPH_CORE"].flatMap(URL.init(string:)), let token = env["GRAPH_TOKEN"] else {
            throw XCTSkip("GRAPH_CORE and GRAPH_TOKEN not set")
        }
        return API(baseURL: base, token: token)
    }

    private static let saved = WorkflowGraphStandIn.workflows.filter { $0.name != "loop-back" }

    /// Each saved workflow opens on core's graph: the fixture's nodes and wires (its `{{ }}`s' derived), every kind's
    /// ports from the schema, a graph file as text, the layout record's place.
    func testTheEditorReadsCoresGraphs() async throws {
        let api = try api()
        for w in Self.saved {
            let fixture = try XCTUnwrap(WorkflowGraphStandIn.fixture(w.fixture))
            let editor = WorkflowEditor(name: w.name)
            await editor.load(api)
            XCTAssertNil(editor.message, w.name)
            let graph = try XCTUnwrap(editor.graph, "\(w.name): no graph from core")
            XCTAssertEqual(graph.nodes.map(\.id), fixture.graph.nodes.map(\.id), w.name)
            XCTAssertEqual(graph.nodes.map(\.kind), fixture.graph.nodes.map(\.kind), w.name)
            XCTAssertEqual(Set(graph.wires), Set(fixture.graph.wires), w.name)
            for n in graph.nodes { XCTAssertNotNil(editor.kinds[n.kind], "\(w.name): the schema has \(n.kind)") }
            XCTAssertTrue(editor.asText, "\(w.name): a graph file")
            let layout = WorkflowGraphLayout.make(graph, kinds: editor.kinds, saved: editor.layout)
            for wire in graph.wires { XCTAssertNotNil(WorkflowWireRoute(wire, in: layout), "\(w.name): \(wire.key)") }
        }
        let triage = WorkflowEditor(name: "alert-triage")
        await triage.load(api)
        XCTAssertEqual(triage.layout["p"], CGPoint(x: 600, y: 300), "the layout record")
        XCTAssertEqual(WorkflowGraphLayout.make(try XCTUnwrap(triage.graph), kinds: triage.kinds, saved: triage.layout).placed["p"]?.frame.origin,
                       CGPoint(x: 600, y: 300))
    }

    /// A dry run's trace from core's runner: a for-each's times, a branch's one side, a data wire's null kept as null.
    func testCoresDryRunsOnTheGraph() async throws {
        let api = try api()
        let loop = WorkflowEditor(name: "stale-tasks")
        await loop.load(api)
        await loop.test(api)
        let trace = try XCTUnwrap(loop.dryRun?.trace, loop.message ?? "no trace")
        let graph = try XCTUnwrap(loop.graph)
        let item = try XCTUnwrap(graph.wires.first { $0.from == "f.item" && $0.to == "n.text" })
        XCTAssertGreaterThanOrEqual(trace.passes(in: graph), 2, "a loop's times")
        XCTAssertEqual(trace.values(item).count, trace.passes(in: graph))
        XCTAssertNotNil(trace.value(item, pass: 1)?.value)
        XCTAssertEqual(trace.outcome("n", pass: trace.passes(in: graph)), "ran")
        XCTAssertTrue(trace.carried(try XCTUnwrap(graph.wires.first { $0.from == "n.done" && $0.to == "f.next" })), "the way back")
        XCTAssertEqual(trace.outcome("s"), "ran")

        let branch = WorkflowEditor(name: "alert-triage")
        await branch.load(api)
        await branch.test(api)
        let bt = try XCTUnwrap(branch.dryRun?.trace)
        let g = try XCTUnwrap(branch.graph)
        let yes = try XCTUnwrap(g.wires.first { $0.from == "i.true" }), no = try XCTUnwrap(g.wires.first { $0.from == "i.false" })
        XCTAssertNotEqual(bt.carried(yes), bt.carried(no), "one side of the if")
        XCTAssertEqual(bt.outcome(bt.carried(yes) ? "p" : "w"), "skipped")
        let a = try XCTUnwrap(g.wires.first { $0.to == "i.a" })
        XCTAssertNotNil(bt.value(a, pass: nil), "the if read its a")
    }

    /// An agent's real draft (FLOW-11's core): `alert-draft`, the branch drafted by @graph-builer over the person's revision,
    /// diffed by core as the stand-in diffs it: the wake removed, a Needs you added, the post's text changed.
    func testCoresDraftDiff() async throws {
        let api = try api()
        let editor = WorkflowEditor(name: WorkflowGraphStandIn.draftName)
        await editor.load(api)
        XCTAssertNil(editor.message)
        XCTAssertTrue(editor.draftWaiting, "graphview's redraft.py makes it wait")
        let diff = try XCTUnwrap(editor.graphDiff, "core's diff")
        let want = try XCTUnwrap(WorkflowGraphStandIn.drafts.first).diff
        XCTAssertEqual(diff.nodesAdded, want.nodesAdded)
        XCTAssertEqual(diff.nodesRemoved, want.nodesRemoved)
        XCTAssertEqual(diff.nodesChanged, want.nodesChanged)
        XCTAssertEqual(diff.wiresAdded, want.wiresAdded)
        XCTAssertEqual(diff.wiresRemoved, want.wiresRemoved)
        XCTAssertEqual(diff.against, editor.liveRevision)
        XCTAssertEqual(editor.liveGraph?.node("w")?.kind, "wake")
        XCTAssertEqual(editor.savedBy, "graph-builer")
    }

    /// A real run (FLOW-10): `alert-triage` fired through its webhook with a low alert, so its post ran on the false side
    /// and the wake was skipped; an earlier run failed at the post (no #alerts yet), and shows where.
    func testARealRunOnTheGraph() async throws {
        let api = try api()
        let editor = WorkflowEditor(name: "alert-triage")
        await editor.load(api)
        let graph = try XCTUnwrap(editor.graph)
        let done = try XCTUnwrap(editor.runs.first { $0.done }, "a run that went through")
        let trace = try XCTUnwrap(editor.traces[done.id], "its wires and outcomes")
        XCTAssertEqual(trace.outcome("p"), "ran")
        XCTAssertEqual(trace.outcome("w"), "skipped")
        XCTAssertTrue(trace.carried(try XCTUnwrap(graph.wires.first { $0.from == "i.false" && $0.to == "p.in" })))
        XCTAssertFalse(trace.carried(try XCTUnwrap(graph.wires.first { $0.from == "i.true" && $0.to == "w.in" })))
        XCTAssertEqual(trace.value(try XCTUnwrap(graph.wires.first { $0.to == "i.a" }), pass: nil)?.value, .string("low"))
        XCTAssertEqual(trace.passes(in: graph), 1)
        let failed = try XCTUnwrap(editor.runs.first { $0.failed }, "a run that failed")
        XCTAssertEqual(editor.traces[failed.id]?.outcome("p"), "failed")
        XCTAssertEqual(editor.traced(failed.id)?.run.id, failed.id, "the Log puts the picked one on the graph")
    }

    /// The list has them, each with its trigger's word.
    func testTheListHasThem() async throws {
        let api = try api()
        let list = WorkflowList()
        await list.load(api)
        XCTAssertNil(list.problem)
        XCTAssertTrue(Set(Self.saved.map(\.name)).isSubset(of: Set(list.rows.map(\.name))), "\(list.rows.map(\.name))")
        XCTAssertEqual(list.rows.first { $0.name == "alert-triage" }?.trigger, "webhook")
    }
}
