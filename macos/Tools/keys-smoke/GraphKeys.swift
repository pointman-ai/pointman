import AppKit
import HTTPTypes
import OpenAPIRuntime
import SwiftUI

// A workflow's graph by keys (FLOW-12; James is keyboard-only): a workflow opens on Make's graph; ⌥⌘G gives the graph
// the keys, l/h and j/k move between nodes, gg and G go to the trigger and the last, Return shows a node's ports and
// values, o and d hide and show each kind of wire; ⌥⌘G on the graph turns Make to the file, and again back. A for-each's
// dry run on Test steps through its times with [ and ]. The graph opens fitted; moving to a node goes in, and f fits it
// again. An agent's draft opens with core's diff marked on its graph, and ⌃⌘⌫ rejects it (FLOW-16). The stand-in core
// answers FLOW-8's fixtures as a core with FLOW-9 does (WorkflowGraphStandIn); with
// KEYS_SMOKE_GRAPH_CORE and KEYS_SMOKE_GRAPH_TOKEN, a real core answers every workflow call instead (a scratch one with
// the fixtures saved: graphview's live.py). What the graph shows is read from WorkflowGraphProbe. `KEYS_SMOKE_ONLY=graph`
// runs just these; with KEYS_SMOKE_SHOTS set, each screen by day and by night as mac-graph-*.png.

/// The real core the graph set talks to, when it's given one: each workflow call goes there with its token.
enum GraphLive {
    static let core = ProcessInfo.processInfo.environment["KEYS_SMOKE_GRAPH_CORE"].flatMap(URL.init(string:))
    static let token = ProcessInfo.processInfo.environment["KEYS_SMOKE_GRAPH_TOKEN"] ?? ""

    static func forward(_ method: String, _ path: String, body: Data?) async -> (Int, Data) {
        guard let core, let url = URL(string: core.absoluteString.trimmingCharacters(in: CharacterSet(charactersIn: "/")) + path) else {
            return (404, Data())
        }
        var req = URLRequest(url: url, timeoutInterval: 20)
        req.httpMethod = method
        req.httpBody = body
        req.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization")
        req.setValue("application/json", forHTTPHeaderField: "Content-Type")
        guard let (data, response) = try? await URLSession.shared.data(for: req) else { return (502, Data()) }
        return ((response as? HTTPURLResponse)?.statusCode ?? 0, data)
    }
}

/// The live graph set's transport for the generated client: a workflow call goes to the real core, its body with it
/// (a StubTransport answer never sees a body, and Reject's says which revision); the rest to the stand-in's answer.
struct GraphLiveTransport: ClientTransport {
    let rest: @Sendable (_ method: String, _ path: String) async -> (Int, Data)
    let hits: Locked<[String]>

    func send(_ request: HTTPRequest, body: HTTPBody?, baseURL: URL, operationID: String) async throws -> (HTTPResponse, HTTPBody?) {
        let path = request.path ?? ""
        let method = request.method.rawValue
        hits.withLock { $0.append("\(method) \(path)") }
        var sent: Data?
        if let body { sent = try await Data(collecting: body, upTo: 4 << 20) }
        let (status, data) = path.contains("/workflow") ? await GraphLive.forward(method, path, body: sent) : await rest(method, path)
        return (HTTPResponse(status: .init(code: status), headerFields: [.contentType: "application/json"]), HTTPBody(data))
    }
}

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
        if GraphLive.core != nil {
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
            let sent = body
            Task {
                let (status, data) = await GraphLive.forward(method, path, body: sent)
                self.finish(url, status, data)
            }
            return
        }
        let (status, data) = WorkflowGraphStandIn.answer(method, path)
            ?? (404, Data(#"{"error": {"code": "not_found", "message": "Not Found"}}"#.utf8))
        finish(url, status, data)
    }

    private func finish(_ url: URL, _ status: Int, _ data: Data) {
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
    if GraphLive.core != nil {
        BoardV1.answer(api, with: GraphLiveTransport(rest: { method, path in await projectAnswer(method, path, hold: hold) }, hits: hits))
    } else {
        BoardV1.answer(api, with: StubTransport { method, path, _ in
            hits.withLock { $0.append("\(method) \(path)") }
            func ok(_ o: Any) -> (Int, Data) { (200, (try? JSONSerialization.data(withJSONObject: o)) ?? Data()) }
            if method == "GET", path == TypedJSON.path("/workflows") { return ok(["workflows": WorkflowGraphStandIn.rows]) }
            if method == "GET", path == TypedJSON.path("/workflowSchema") { return (200, WorkflowGraphStandIn.schema(WorkflowFixtures.schema)) }
            if let a = WorkflowGraphStandIn.answer(method, path) { return a }
            return await projectAnswer(method, path, hold: hold)
        })
    }
    let wireBefore = WorkflowCalls.wire
    WorkflowCalls.wire = Wire(timeout: 5, reads: 5) { $0.protocolClasses = [GraphSmoke.self] }
    WorkflowGraphProbe.on = true
    WorkflowGraphProbe.seen = nil
    WorkflowGraphStandIn.rejected = []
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
            + "time \($0.pass.map(String.init) ?? "last") of \($0.passes), traced \($0.traced), keys \($0.keys), zoomed \($0.zoomed), all \($0.allValues)" } ?? "no graph drawn"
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

    // the rows in the order the core has them: where the branch and the for-each are
    var names = WorkflowGraphStandIn.rows.compactMap { $0["name"] as? String }
    if GraphLive.core != nil {
        let (_, data) = await GraphLive.forward("GET", TypedJSON.path("/workflows"), body: nil)
        let rows = ((try? JSONSerialization.jsonObject(with: data)) as? [String: Any])?["workflows"] as? [[String: Any]] ?? []
        names = rows.compactMap { $0["name"] as? String }
    }
    let branchRow = names.firstIndex(of: "alert-triage") ?? 0, loopRow = names.firstIndex(of: "stale-tasks") ?? 1
    check("graph: \(GraphLive.core.map { "a real core at \($0.absoluteString)" } ?? "the stand-in core") lists the branch and the for-each",
          names.contains("alert-triage") && names.contains("stale-tasks"), "\(names)")

    // the list in a panel; Return on the branch's row (Branch: alert triage) opens it on Make, on its graph, fitted
    await press("shift+cmd+e", window: window, gap: 0.8)
    for _ in 0..<20 where hits.withLock({ $0 }).filter({ $0 == "GET \(TypedJSON.path("/workflows"))" }).isEmpty { await settle(0.25) }
    await settle(0.8)
    // from the first row: a list the keys have just reached may have none picked yet, and j picks the first
    await press("g", "g", window: window, gap: 0.15)
    for _ in 0..<branchRow { await press("j", window: window, gap: 0.15) }
    await press("enter", window: window, gap: 0.5)
    await waitSheet(true)
    await until { seen()?.nodes == 6 }
    check("Return opens a workflow on Make's graph, the whole graph fitted: core's graph read with its file, the node kinds and the layout record",
          window.attachedSheet != nil && seen()?.nodes == 6 && seen()?.zoomed == false && typed("GET " + TypedJSON.path("/workflows/alert-triage")) >= 1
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
    check("⌥⌘G gives the graph the keys at its trigger, moved in; l, l moves along the columns to the if, j and k down and up its column",
          took && along && down && seen()?.selected == "i" && seen()?.zoomed == true, said())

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

    // G and gg; f fits the whole graph again, and a move goes in
    await press("shift+g", window: sheet, gap: 0.3)
    let last = seen()?.selected == "p"
    await press("g", "g", window: sheet, gap: 0.15)
    await settle(0.3)
    let first = seen()?.selected == "t"
    await press("f", window: sheet, gap: 0.4)
    let fitted = seen()?.zoomed == false && seen()?.selected == "t"
    if fitted { await shots("graph-fitted", sheet) }
    await press("l", window: sheet, gap: 0.4)
    check("G goes to the last node and g g back to the trigger; f fits the whole graph, keeping the pick, and l goes in again",
          last && first && fitted && seen()?.zoomed == true && seen()?.selected == "sev", said())
    await press("h", window: sheet, gap: 0.3)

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
    for _ in 0..<abs(loopRow - branchRow) { await press(loopRow > branchRow ? "j" : "k", window: window, gap: 0.15) }
    await press("enter", window: window, gap: 0.5)
    await waitSheet(true)
    await until { seen()?.nodes == 5 }
    guard let loop = window.attachedSheet else { check("j and Return open the for-each", false, said()); return }
    let testsBefore = raw("/stale-tasks:test")
    await press("ctrl+cmd+enter", window: loop, gap: 0.8)
    await until { raw("/stale-tasks:test") > testsBefore && seen()?.traced == true }
    let times = seen()?.passes ?? 0
    check("⌃⌘↩ is the for-each's dry run, drawn on Test's graph with each of its times (\(times))",
          seen()?.traced == true && times >= 2 && seen()?.pass == nil, said())
    await shots("graph-test", loop)

    // ⌥⌘G there gives Test's graph the keys; [ and ] step through the loop's times; v shows every wire's value
    await press("opt+cmd+g", window: loop, gap: 0.6)
    await until { seen()?.keys == true }
    await press("[", window: loop, gap: 0.3)
    let before = seen()?.pass == times - 1
    for _ in 0..<times { await press("[", window: loop, gap: 0.2) }
    let atFirst = seen()?.pass == 1
    await press("]", window: loop, gap: 0.3)
    await settle(0.3)
    check("[ steps back through the loop's times to the first and stops there; ] steps on",
          before && atFirst && seen()?.pass == 2 && seen()?.keys == true, said())
    await press("v", window: loop, gap: 0.4)
    let all = seen()?.allValues == true
    if all { await shots("graph-test-time2", loop) }
    await press("v", window: loop, gap: 0.3)
    check("v shows every wire's value, and again only the picked node's wires'", all && seen()?.allValues == false, said())

    await press("escape", window: loop, gap: 0.6)
    await waitSheet(false)

    // an agent's draft (FLOW-16): its row opens on Make's graph with core's diff marked, a node added, one changed and one
    // removed (drawn from the diff's own shape); ⌃⌘⌫ turns it down, and the marks go with it
    if let draftRow = names.firstIndex(of: WorkflowGraphStandIn.draftName) {
        for _ in 0..<abs(draftRow - loopRow) { await press(draftRow > loopRow ? "j" : "k", window: window, gap: 0.15) }
        await press("enter", window: window, gap: 0.5)
        await waitSheet(true)
        await until { seen()?.marks.isEmpty == false }
        let marks = seen()?.marks ?? [:]
        check("An agent's draft opens on Make's graph with core's diff marked: a node added, one changed and one removed",
              marks == ["added": 1, "changed": 1, "removed": 1] && seen()?.nodes == 6
              && typed("GET " + TypedJSON.path("/workflows/\(WorkflowGraphStandIn.draftName)")) >= 2, "\(marks); " + said())
        if let draft = window.attachedSheet {
            await shots("graph-draft", draft)
            let before = typed(":reject")
            await press("ctrl+cmd+delete", window: draft, gap: 0.8)
            await until { typed(":reject") > before && seen()?.marks.isEmpty == true }
            check("⌃⌘⌫ turns the draft down (RejectWorkflow): it no longer waits, and its marks go",
                  typed(":reject") > before && seen()?.marks.isEmpty == true && seen()?.nodes == 6, said())
            await shots("graph-draft-rejected", draft)
            await press("escape", window: draft, gap: 0.6)
            await waitSheet(false)
        }
    } else {
        check("graph: the core has \(WorkflowGraphStandIn.draftName), an agent's draft", false, "\(names)")
    }

    if let p = nav.panels.tree.leaves.first(where: { $0.content?.shownList == .workflows }) { nav.panels.close(p.id) }
    nav.sidebar = .channel(3)
    await settle(0.4)
}
