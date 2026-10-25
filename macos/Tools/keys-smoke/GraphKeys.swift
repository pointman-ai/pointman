import AppKit
import SwiftUI

// A workflow's graph by keys (FLOW-12; James is keyboard-only): a workflow opens on Make's graph; ⌥⌘G gives the graph
// the keys, l/h and j/k move between nodes, gg and G go to the trigger and the last, Return shows a node's ports and
// values, o and d hide and show each kind of wire; ⌥⌘G on the graph turns Make to the file, and again back. A for-each's
// dry run on Test steps through its times with [ and ]. The stand-in core answers FLOW-8's fixtures as a core with
// FLOW-9 would (WorkflowGraphStandIn); what the graph shows is read from WorkflowGraphProbe. `KEYS_SMOKE_ONLY=graph` runs
// just these; with KEYS_SMOKE_SHOTS set, each screen by day and by night as mac-graph-*.png.

/// The stand-in core's plain requests (a dry run), on WorkflowCalls.wire.
final class GraphSmoke: URLProtocol, @unchecked Sendable {
    static let asked = Locked<[String]>([])

    override class func canInit(with request: URLRequest) -> Bool { true }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }
    override func stopLoading() {}

    override func startLoading() {
        guard let url = request.url else { return }
        let method = request.httpMethod ?? "GET"
        let path = url.path + (url.query.map { "?" + $0 } ?? "")
        Self.asked.withLock { $0.append("\(method) \(path)") }
        let (status, data) = WorkflowGraphStandIn.answer(method, path)
            ?? (404, Data(#"{"error": {"code": "not_found", "message": "Not Found"}}"#.utf8))
        let response = HTTPURLResponse(url: url, statusCode: status, httpVersion: "HTTP/1.1", headerFields: ["Content-Type": "application/json"])!
        client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
        client?.urlProtocol(self, didLoad: data)
        client?.urlProtocolDidFinishLoading(self)
    }
}

@MainActor func graphChecks(model: AppModel, nav: Navigator, window: SmokeWindow) async {
    guard let api = model.api else { check("graph: an API", false); return }
    let hits = Locked<[String]>([])
    GraphSmoke.asked.withLock { $0 = [] }
    let hold = Locked(false)
    BoardV1.answer(api, with: StubTransport { method, path, _ in
        hits.withLock { $0.append("\(method) \(path)") }
        func ok(_ o: Any) -> (Int, Data) { (200, (try? JSONSerialization.data(withJSONObject: o)) ?? Data()) }
        if method == "GET", path == TypedJSON.path("/workflows") { return ok(["workflows": WorkflowGraphStandIn.rows]) }
        if method == "GET", path == TypedJSON.path("/workflowSchema") { return (200, WorkflowGraphStandIn.schema(WorkflowFixtures.schema)) }
        if let a = WorkflowGraphStandIn.answer(method, path) { return a }
        return await projectAnswer(method, path, hold: hold)
    })
    let wireBefore = WorkflowCalls.wire
    WorkflowCalls.wire = Wire(timeout: 5, reads: 5) { $0.protocolClasses = [GraphSmoke.self] }
    WorkflowGraphProbe.on = true
    WorkflowGraphProbe.seen = nil
    UserDefaults.standard.set(WorkflowEditor.MakeShows.graph.rawValue, forKey: WorkflowEditor.makeShowsKey)
    defer {
        WorkflowGraphProbe.on = false
        WorkflowCalls.wire = wireBefore
    }
    _ = try? await model.workspaceID(BoardV1(api))
    while nav.panels.count > 1, let other = nav.panels.tree.leaves.last { nav.panels.close(other.id) }
    nav.sidebar = .channel(3)
    nav.show(thread: 100)
    nav.panels.show(thread: 100)
    window.makeFirstResponder(nil)
    await settle(0.8)

    func raw(_ s: String) -> Int { GraphSmoke.asked.withLock { $0 }.filter { $0.contains(s) }.count }
    func typed(_ s: String) -> Int { hits.withLock { $0 }.filter { $0.contains(s) }.count }
    func seen() -> WorkflowGraphProbe.Seen? { WorkflowGraphProbe.seen }
    func said() -> String {
        let s = seen().map { "nodes \($0.nodes), picked \($0.selected ?? "-"), details \($0.details), order \($0.showOrder), data \($0.showData), "
            + "time \($0.pass.map(String.init) ?? "last") of \($0.passes), traced \($0.traced), keys \($0.keys)" } ?? "no graph drawn"
        return s + "; shows \(UserDefaults.standard.string(forKey: WorkflowEditor.makeShowsKey) ?? "-"), sheet \(window.attachedSheet != nil), "
            + "asked \(hits.withLock { $0 }.filter { $0.contains("workflow") }.suffix(5)), raw \(GraphSmoke.asked.withLock { $0 }.suffix(3))"
    }
    @MainActor func waitSheet(_ on: Bool) async {
        for _ in 0..<24 where (window.attachedSheet != nil) != on { await settle(0.25) }
        await settle(0.6)
    }
    @MainActor func until(_ what: () -> Bool) async {
        for _ in 0..<20 where !what() { await settle(0.25) }
        await settle(0.3)
    }

    // the list in a panel; Return on its first row (Branch: alert triage) opens it on Make, on its graph
    await press("shift+cmd+e", window: window, gap: 0.8)
    for _ in 0..<20 where hits.withLock({ $0 }).filter({ $0 == "GET \(TypedJSON.path("/workflows"))" }).isEmpty { await settle(0.25) }
    await settle(0.8)
    await press("enter", window: window, gap: 0.5)
    await waitSheet(true)
    await until { seen()?.nodes == 6 }
    check("Return opens a workflow on Make's graph: core's graph read beside its file, with the node kinds and the layout record",
          window.attachedSheet != nil && seen()?.nodes == 6 && typed("GET " + TypedJSON.path("/workflows/alert-triage")) >= 1
          && typed("/workflowSchema") >= 1 && typed("/alert-triage/layout") >= 1, said())
    guard let sheet = window.attachedSheet else { return }
    await shots("graph-make", sheet)

    // ⌥⌘G: the graph has the keys, the trigger picked; l, l along the columns; j and k in one
    await press("opt+cmd+g", window: sheet, gap: 0.6)
    await until { seen()?.keys == true }
    let took = seen()?.keys == true && seen()?.selected == "t"
    await press("l", "l", window: sheet, gap: 0.2)
    await settle(0.3)
    let along = seen()?.selected == "i"
    await press("j", window: sheet, gap: 0.2)
    await settle(0.3)
    let down = seen()?.selected == "ttl"
    await press("k", window: sheet, gap: 0.2)
    await settle(0.3)
    check("⌥⌘G gives the graph the keys at its trigger; l, l moves along the columns to the if, j and k down and up its column",
          took && along && down && seen()?.selected == "i", said())

    // Return: the node's ports and values; o and d hide and show each kind of wire
    await press("enter", window: sheet, gap: 0.4)
    await settle(0.3)
    let details = seen()?.details == true
    if details { await shots("graph-details", sheet) }
    await press("o", window: sheet, gap: 0.3)
    let noOrder = seen()?.showOrder == false && seen()?.showData == true
    await press("d", window: sheet, gap: 0.3)
    let noData = seen()?.showData == false
    if noOrder && noData { await shots("graph-no-wires", sheet) }
    await press("o", "d", window: sheet, gap: 0.3)
    await settle(0.3)
    check("Return shows the if's ports and values; o hides the run-order wires, d the data wires, and again shows them",
          details && noOrder && noData && seen()?.showOrder == true && seen()?.showData == true, said())

    // G and gg
    await press("shift+g", window: sheet, gap: 0.3)
    let last = seen()?.selected == "p"
    await press("g", "g", window: sheet, gap: 0.15)
    await settle(0.3)
    check("G goes to the last node and g g back to the trigger", last && seen()?.selected == "t", said())

    // ⌥⌘G on the graph turns Make to its file, and again back to the graph with the keys
    await press("opt+cmd+g", window: sheet, gap: 0.8)
    await settle(0.4)
    let toFile = seen() == nil && UserDefaults.standard.string(forKey: WorkflowEditor.makeShowsKey) == WorkflowEditor.MakeShows.steps.rawValue
    if toFile { await shots("graph-file", sheet) }
    await press("opt+cmd+g", window: sheet, gap: 0.8)
    await until { seen()?.keys == true }
    check("⌥⌘G on the graph turns Make to its file (kept on this Mac), and again back to the graph, which has the keys",
          toFile && seen()?.nodes == 6 && seen()?.keys == true
          && UserDefaults.standard.string(forKey: WorkflowEditor.makeShowsKey) == WorkflowEditor.MakeShows.graph.rawValue, said())

    // Esc closes it; j and Return on the for-each (Loop: nudge stale tasks); ⌃⌘↩ is its dry run, on Test's graph
    await press("escape", window: sheet, gap: 0.6)
    await waitSheet(false)
    await press("j", window: window, gap: 0.2)
    await press("enter", window: window, gap: 0.5)
    await waitSheet(true)
    await until { seen()?.nodes == 5 }
    guard let loop = window.attachedSheet else { check("j and Return open the for-each", false, said()); return }
    let testsBefore = raw("/stale-tasks:test")
    await press("ctrl+cmd+enter", window: loop, gap: 0.8)
    await until { raw("/stale-tasks:test") > testsBefore && seen()?.traced == true }
    check("⌃⌘↩ is the for-each's dry run, drawn on Test's graph with its three times",
          seen()?.traced == true && seen()?.passes == 3 && seen()?.pass == nil, said())
    await shots("graph-test", loop)

    // ⌥⌘G there gives Test's graph the keys; [ and ] step through the loop's times
    await press("opt+cmd+g", window: loop, gap: 0.6)
    await until { seen()?.keys == true }
    await press("[", window: loop, gap: 0.3)
    let second = seen()?.pass == 2
    await press("[", "[", window: loop, gap: 0.3)
    let first = seen()?.pass == 1
    await press("]", window: loop, gap: 0.3)
    await settle(0.3)
    if seen()?.pass == 2 { await shots("graph-test-time2", loop) }
    check("[ steps back through the loop's times to the first and stops there; ] steps on",
          second && first && seen()?.pass == 2 && seen()?.keys == true, said())

    await press("escape", window: loop, gap: 0.6)
    await waitSheet(false)
    if let p = nav.panels.tree.leaves.first(where: { $0.content?.shownList == .workflows }) { nav.panels.close(p.id) }
    nav.sidebar = .channel(3)
    await settle(0.4)
}
