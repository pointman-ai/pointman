import CoreGraphics
import Foundation
import OpenAPIRuntime

// Workflows on the typed API (docs/dev/workflows.md, "The API and CLI"; FLOW-4; TYPES-11): the list, each file with its
// revision (and a kept one, `revision`, for an agent's draft beside the live one), the schema the editor reads, what each
// trigger saw, its runs, its webhook's secret and a sender's key, through the generated client. With FLOW-9 a file comes
// with the graph core parsed it into, the schema with each node kind's ports, a run (and a dry run) with each wire's
// value and each node's outcome, and a workflow with its layout record (FLOW-12 draws them). A save and a dry run go
// as plain requests (WorkflowCalls), since core's 422 lists every problem in the file, which the client's 422 (one
// message, CoreReasons) doesn't keep. Shared with the Mac.

extension BoardV1 {
    /// A row of the list: kinds and states as words (`webhook`, `done`).
    struct WorkflowListed: Equatable {
        let name: String
        let title: String
        let on: Bool
        /// `webhook`, `canary`, `schedule`, `event`; a newer core's own word (rule 3)
        let trigger: String
        let revision: Int
        /// the revision that runs: none while it's off
        var liveRevision: Int? = nil
        /// `queued`, `running`, `waiting`, `done`, `failed`; none before its first run
        var lastRun: String? = nil
        var lastRunAt: Double? = nil
        var hasSecret = false
        /// a draft a person turned down (RejectWorkflow): it stays a revision but no longer waits
        var rejectedRevision: Int? = nil
        /// flow_12: what its links name it by (MB-657)
        var id: String? = nil
    }

    /// A workflow's file, with what the editor shows beside it: who saved it (a handle) and whether it's on. (Its
    /// fields in /v1's WorkflowFileOut's order, so the editor's tests make one as before.)
    struct WorkflowFileOut: Equatable {
        var hasSecret: Bool? = nil
        var liveRevision: Int? = nil
        let name: String
        let on: Bool
        let revision: Int
        var savedBy: String? = nil
        let text: String
        /// the file as a graph, as core parsed it (FLOW-9); none from an older core
        var graph: WorkflowGraph? = nil
        /// an agent's draft against the revision that runs, as nodes and wires (FLOW-11); none when it isn't a draft
        var diff: WorkflowGraphDiff? = nil
        /// a draft a person turned down, which no longer waits
        var rejectedRevision: Int? = nil
    }

    /// A webhook's secret, shown once, and the address deliveries go to.
    struct WorkflowSecret: Equatable {
        let secret: String
        let url: String
    }

    func workflows(in ws: String) async throws -> [WorkflowListed] {
        switch try await client.listWorkflows(path: .init(workspace_id: ws)) {
        case .ok(let ok): return (try ok.body.json.workflows ?? []).map(WorkflowListed.init)
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// A workflow's file: the newest revision, or a kept one.
    func workflowFile(_ name: String, revision: Int? = nil, in ws: String) async throws -> WorkflowFileOut {
        switch try await client.getWorkflow(path: .init(workspace_id: ws, workflow_id: name), query: .init(revision: revision.map(Int32.init))) {
        case .ok(let ok):
            let got = try ok.body.json
            let w = got.workflow, f = got.file
            return WorkflowFileOut(hasSecret: w?.hasSecret, liveRevision: w?.liveRevision.map(Int.init), name: w?.name ?? name, on: w?.on ?? false,
                                   revision: Int(f?.revision ?? w?.revision ?? 0), savedBy: Linked(got.linked).member(f?.savedBy)?.handle,
                                   text: f?.text ?? "", graph: got.graph.map(WorkflowGraph.init).flatMap { $0.nodes.isEmpty ? nil : $0 },
                                   diff: got.diff.map(WorkflowGraphDiff.init), rejectedRevision: w?.rejectedRevision.map(Int.init))
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    func workflowSchema(in ws: String) async throws -> WorkflowSchema {
        switch try await client.getWorkflowSchema(path: .init(workspace_id: ws)) {
        case .ok(let ok): return WorkflowSchema(try ok.body.json.workflowSchema ?? .init())
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// Rejects an agent's draft, a person's call: it stays a revision but stops waiting, its Needs you clears, and the
    /// agent that saved it is told. `revision` is the draft's, so a newer one isn't rejected unseen.
    func rejectWorkflow(_ name: String, revision: Int, in ws: String) async throws {
        let body = Components.Schemas.RejectWorkflowRequest(revision: Int32(revision), workflow: .init(name: name))
        switch try await client.rejectWorkflow(path: .init(workspace_id: ws, workflow_id: name), body: .json(body)) {
        case .ok: return
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// Where its nodes were put on the canvas (points, each node's top-left), by node id; none when nobody has moved one.
    func workflowLayout(_ name: String, in ws: String) async throws -> [String: CGPoint] {
        switch try await client.getWorkflowLayout(path: .init(workspace_id: ws, workflow_id: name)) {
        case .ok(let ok):
            let nodes = try ok.body.json.layout?.nodes?.additionalProperties ?? [:]
            return nodes.mapValues { CGPoint(x: $0.x ?? 0, y: $0.y ?? 0) }
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// What its trigger saw lately (the last 50, a week), newest first, matched or not.
    func workflowEvents(_ name: String, in ws: String) async throws -> [WorkflowEvent] {
        switch try await client.listWorkflowEvents(path: .init(workspace_id: ws, workflow_id: name)) {
        case .ok(let ok): return (try ok.body.json.events ?? []).map(WorkflowEvent.init)
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// Its runs, newest first, each with its log.
    func workflowRuns(_ name: String, limit: Int = Workflows.runsShown, in ws: String) async throws -> [WorkflowRun] {
        switch try await client.listWorkflowRuns(path: .init(workspace_id: ws, workflow_id: name), query: .init(limit: Int32(limit))) {
        case .ok(let ok): return (try ok.body.json.runs ?? []).map(WorkflowRun.init)
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// A new secret for its webhook, shown this once with the address deliveries go to; the old one stops working.
    /// 409: it has one now (or its trigger has no webhook), and core says which.
    func newWorkflowSecret(_ name: String, in ws: String) async throws -> WorkflowSecret {
        switch try await client.rekeyWorkflow(path: .init(workspace_id: ws, workflow_id: name), body: .json(.init(workflow: .init(name: name)))) {
        case .ok(let ok):
            let made = try ok.body.json.workflowSecret
            return WorkflowSecret(secret: made?.secret ?? "", url: made?.url ?? "")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// The sender's own signing key (Stripe's `whsec_…`), kept encrypted by core and never shown again; nil takes it away.
    func putSenderKey(_ name: String, key: String?, in ws: String) async throws {
        let body = Components.Schemas.UpdateWorkflowSenderKeyRequest(senderKey: .init(key: key), workflow: .init(name: name))
        switch try await client.updateWorkflowSenderKey(path: .init(workspace_id: ws, workflow_id: name), body: .json(body)) {
        case .ok: return
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    func deleteWorkflow(_ name: String, in ws: String) async throws {
        switch try await client.deleteWorkflow(path: .init(workspace_id: ws, workflow_id: name)) {
        case .ok: return
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }
}

extension BoardV1.WorkflowListed {
    init(_ w: Components.Schemas.Workflow) {
        self.init(name: w.name ?? "", title: w.title ?? "", on: w.on ?? false, trigger: BoardV1.word(w.trigger, "WORKFLOW_TRIGGER_KIND_") ?? "",
                  revision: Int(w.revision ?? 0), liveRevision: w.liveRevision.map(Int.init), lastRun: BoardV1.word(w.lastRun, "STATE_"),
                  lastRunAt: BoardV1.seconds(w.lastRunAt), hasSecret: w.hasSecret ?? false, rejectedRevision: w.rejectedRevision.map(Int.init),
                  id: w.id)
    }
}

extension WorkflowSchema {
    /// GetWorkflowSchema's: each trigger and step by its kind's word, fields in core's order (`order`).
    init(_ s: Components.Schemas.WorkflowSchema) {
        self.init()
        func kind(_ fields: [Components.Schemas.WorkflowSchemaField]?, _ gives: [String]?, _ name: String) -> Kind {
            let order = Self.order[name] ?? []
            let all = (fields ?? []).map { Field(name: $0.name ?? "", required: $0.required ?? false, help: $0.help ?? "") }
            return Kind(fields: all.sorted { a, b in
                let i = order.firstIndex(of: a.name) ?? Int.max, j = order.firstIndex(of: b.name) ?? Int.max
                return i != j ? i < j : a.name < b.name
            }, gives: gives ?? [])
        }
        for t in s.triggers ?? [] {
            guard let name = BoardV1.word(t.kind, "WORKFLOW_TRIGGER_KIND_") else { continue }
            triggers[name] = kind(t.fields, t.gives, name)
        }
        for step in s.steps ?? [] {
            guard let name = BoardV1.word(step.kind, "WORKFLOW_STEP_KIND_") else { continue }
            steps[name] = kind(step.fields, step.gives, name)
        }
        if let t = s.tests { tests = t }
        if let e = s.boardEvents { boardEvents = e }
        kinds = WorkflowKinds((s.nodes ?? []).map(WorkflowNodeKind.init))
    }
}

// MARK: the graph's parts (FLOW-9), as the apps' models hold them

extension WorkflowGraph {
    init(_ g: Components.Schemas.WorkflowGraph) {
        self.init(nodes: (g.nodes ?? []).map(Node.init), wires: (g.wires ?? []).map(Wire.init))
    }
}

extension WorkflowGraph.Node {
    init(_ n: Components.Schemas.WorkflowGraphNode) {
        self.init(id: n.id ?? "", kind: n.kind ?? "", with: n.with.flatMap { BoardV1.plain($0)?.object } ?? [:])
    }
}

extension WorkflowGraphDiff {
    init(_ d: Components.Schemas.WorkflowDiff) {
        self.init(against: d.against.map(Int.init), nodesAdded: (d.nodesAdded ?? []).map(WorkflowGraph.Node.init),
                  nodesRemoved: (d.nodesRemoved ?? []).map(WorkflowGraph.Node.init), nodesChanged: (d.nodesChanged ?? []).map(WorkflowGraph.Node.init),
                  wiresAdded: (d.wiresAdded ?? []).map(WorkflowGraph.Wire.init), wiresRemoved: (d.wiresRemoved ?? []).map(WorkflowGraph.Wire.init))
    }
}

extension WorkflowGraph.Wire {
    init(_ w: Components.Schemas.WorkflowGraphWire) {
        self.init(from: w.from ?? "", to: w.to ?? "", data: w.data ?? false, derived: w.derived ?? false)
    }
}

extension WorkflowNodeKind {
    init(_ k: Components.Schemas.WorkflowSchemaNodeKind) {
        self.init(kind: k.kind ?? "", ports: (k.ports ?? []).map(WorkflowPort.init), pure: k.pure ?? false,
                  example: k.example ?? "", help: k.help ?? "")
    }
}

extension WorkflowPort {
    init(_ p: Components.Schemas.WorkflowPort) {
        self.init(name: p.name ?? "", out: p.out ?? false, order: p.order ?? false, type: p._type ?? "", required: p.required ?? false,
                  literalOnly: p.literalOnly ?? false, help: p.help ?? "")
    }
}

extension WorkflowGraphRun {
    /// A run's or a dry run's trace; nil when it has none (a chain's run, an older core). A data wire's value is always
    /// there, null too, which the generated client reads as none; core doesn't mark the run's wire as data, so the canvas,
    /// which has the graph's wire, reads such an entry on a data wire as null.
    init?(wires: [Components.Schemas.WorkflowGraphWireValue]?, nodes: [Components.Schemas.WorkflowGraphNodeOutcome]?) {
        guard wires?.isEmpty == false || nodes?.isEmpty == false else { return nil }
        self.init(wires: (wires ?? []).map { v in
                      var value = v.value.flatMap { BoardV1.plain($0) }
                      if value == nil, v.wire?.data == true { value = .null }
                      return WireValue(from: v.wire?.from ?? "", to: v.wire?.to ?? "", iteration: Int(v.iteration ?? 1), value: value)
                  },
                  nodes: (nodes ?? []).map { Outcome(node: $0.node ?? "", iteration: Int($0.iteration ?? 1), outcome: $0.outcome ?? "ran") })
    }
}

/// One event a trigger saw, as the Filter and Test show it.
struct WorkflowEvent: Equatable, Identifiable {
    let at: Double
    let matched: Bool
    /// the run it started: none when it was off, didn't match or was over the limit
    let run: Int?
    let event: JSONValue

    var id: String { "\(at)-\(run ?? -1)" }

    init(at: Double, matched: Bool, run: Int? = nil, event: JSONValue) {
        self.at = at
        self.matched = matched
        self.run = run
        self.event = event
    }

    init(_ e: Components.Schemas.WorkflowEvent) {
        self.init(at: BoardV1.seconds(e.at) ?? 0, matched: e.matched ?? false, run: e.run?.number,
                  event: e.event.flatMap { BoardV1.plain($0) } ?? .object([:]))
    }
}

/// One run, and its log step by step.
struct WorkflowRun: Equatable, Identifiable {
    struct Entry: Equatable {
        let step: String
        let kind: String
        let at: Double?
        let did: String?
        let error: String?
    }

    let id: Int
    let state: String
    /// the next step's place, from 0
    let step: Int
    let revision: Int
    let startedAt: Double
    let updatedAt: Double
    let error: String?
    let skipped: Int
    let waiting: JSONValue?
    let log: [Entry]
    let event: JSONValue
    /// a graph's run (FLOW-10): each wire's value and each node's outcome
    var trace: WorkflowGraphRun? = nil

    init(id: Int, state: String, step: Int = 0, revision: Int = 1, startedAt: Double, updatedAt: Double? = nil,
         error: String? = nil, skipped: Int = 0, waiting: JSONValue? = nil, log: [Entry] = [], event: JSONValue = .object([:]),
         trace: WorkflowGraphRun? = nil) {
        self.id = id
        self.state = state
        self.step = step
        self.revision = revision
        self.startedAt = startedAt
        self.updatedAt = updatedAt ?? startedAt
        self.error = error
        self.skipped = skipped
        self.waiting = waiting
        self.log = log
        self.event = event
        self.trace = trace
    }

    /// ListWorkflowRuns' run: its state and each step's kind as words, its wait as the JSON the waits read (`ask`,
    /// `reply`: the post's id; `until`: seconds).
    init(_ r: Components.Schemas.WorkflowRun) {
        let log = (r.log ?? []).map {
            Entry(step: $0.step ?? "?", kind: BoardV1.word($0.kind, "WORKFLOW_STEP_KIND_") ?? "", at: BoardV1.seconds($0.at), did: $0.did, error: $0.error)
        }
        var waiting: JSONValue?
        if let w = r.waiting {
            var o: [String: JSONValue] = [:]
            if let step = w.step { o["step"] = .string(step) }
            if let ask = w.ask?.id { o["ask"] = .string(ask) }
            if let reply = w.reply?.id { o["reply"] = .string(reply) }
            if let from = w.from?.id { o["from"] = .string(from) }
            if let until = BoardV1.seconds(w.until) { o["until"] = .number(until) }
            waiting = .object(o)
        }
        self.init(id: BoardV1.number(r.id) ?? 0, state: BoardV1.word(r.state, "STATE_") ?? "", step: Int(r.step ?? 0), revision: Int(r.revision ?? 0),
                  startedAt: BoardV1.seconds(r.startedAt) ?? 0, updatedAt: BoardV1.seconds(r.updatedAt), error: r.error,
                  skipped: Int(r.skipped ?? 0), waiting: waiting, log: log, event: r.event.flatMap { BoardV1.plain($0) } ?? .object([:]),
                  trace: WorkflowGraphRun(wires: r.wires, nodes: r.nodes))
    }

    var failed: Bool { state == "failed" }
    var done: Bool { state == "done" }

    /// What it waits on, in words: an ask's answer, a reply, a time.
    var waitingOn: String? {
        guard let waiting, state == "waiting" else { return nil }
        if waiting.at("ask") != nil { return "waits for an answer" }
        if waiting.at("reply") != nil || waiting.at("in") != nil { return "waits for a reply" }
        if case .number(let until)? = waiting.at("until") { return "waits until \(Fmt.time(Date(timeIntervalSince1970: until)))" }
        return "waiting"
    }

    /// The post it waits on: the ask's, or the one a reply is to (MB-657: it opens).
    var waitingPost: Int? {
        guard let waiting, state == "waiting" else { return nil }
        for key in ["ask", "reply"] {
            switch waiting.at(key) {
            case .string(let s)?: if let n = Int(s.hasPrefix("post_") ? String(s.dropFirst(5)) : s) { return n }
            case .number(let n)?: return Int(n)
            default: continue
            }
        }
        return nil
    }
}

/// What a save, a dry run or a secret came back with, and core's words when it refused.
enum WorkflowCalls {
    /// the requests' wire: a stand-in core's in keys-smoke and tests
    nonisolated(unsafe) static var wire: Wire = .shared

    /// A file core can't take (422: every problem with where it is), a save from an older revision (409, with the one
    /// kept), or anything else it said.
    struct Refused: LocalizedError, Equatable {
        struct Problem: Equatable, Decodable {
            let at: String?
            let message: String
            /// a graph's (FLOW-9): its code, how to fix it, and whether it's only a warning
            var code: String? = nil
            var fix: String? = nil
            var warning: Bool? = nil

            /// As the graph's canvas marks it.
            var onGraph: WorkflowProblem {
                WorkflowProblem(code: code ?? "", at: at ?? "", message: message, fix: fix ?? "", warning: warning ?? false)
            }
        }

        let status: Int
        let message: String
        var problems: [Problem] = []
        /// a 409's: the revision core has now
        var revision: Int? = nil
        var errorDescription: String? { message }
    }

    /// What a save came to: the workflow as it's left, whether it's a draft beside the live one, and whether anything
    /// was kept (a dry run keeps nothing).
    struct Saved: Equatable {
        let name: String
        let revision: Int
        let on: Bool
        let draft: Bool
        let liveRevision: Int?
        let saved: Bool

        init(name: String, revision: Int, on: Bool, draft: Bool, liveRevision: Int?, saved: Bool) {
            self.name = name
            self.revision = revision
            self.on = on
            self.draft = draft
            self.liveRevision = liveRevision
            self.saved = saved
        }

        init(_ r: Components.Schemas.SaveWorkflowResponse, name: String) {
            let w = r.workflow
            self.init(name: w?.name ?? name, revision: Int(w?.revision ?? 0), on: w?.on ?? false, draft: r.draft ?? false,
                      liveRevision: w?.liveRevision.map(Int.init), saved: r.saved ?? false)
        }
    }

    /// A dry run: the event it used and what each step would do.
    struct DryRun: Equatable {
        struct Step: Equatable {
            let id: String
            let kind: String
            let would: String
        }

        let event: JSONValue
        let steps: [Step]
        /// on a graph (FLOW-9): each wire's value and each node's outcome
        var trace: WorkflowGraphRun? = nil
    }

    /// Saves `text` as workflow `name` (making it, if new), from `revision` (0 for a new one: refused if it's there now; nil:
    /// whatever's there). A person's save that says `on = true` switches that revision on, running as them.
    static func save(_ name: String, text: String, revision: Int?, dryRun: Bool = false, api: API, ws: String,
                     wire: Wire = WorkflowCalls.wire) async throws -> Saved {
        let body = Components.Schemas.SaveWorkflowRequest(dryRun: dryRun ? true : nil, revision: revision.map(Int32.init), text: text,
                                                          workflow: .init(name: name))
        let data = try await send("POST", name, verb: "save", body, api: api, ws: ws, wire: wire)
        return Saved(try BoardV1.decode(Components.Schemas.SaveWorkflowResponse.self, from: data), name: name)
    }

    /// What each step would do with `event` (nil: the last its trigger saw, else a sample), with `text` (an unsaved
    /// file) or the saved one; nothing is done.
    static func test(_ name: String, text: String?, event: JSONValue?, api: API, ws: String, wire: Wire = WorkflowCalls.wire) async throws -> DryRun {
        let body = Components.Schemas.TestWorkflowRequest(event: try event.map { try BoardV1.decode(OpenAPIObjectContainer.self, from: BoardV1.protoEncoder.encode($0)) }, text: text,
                                                          workflow: .init(name: name))
        return try dryRun(try await send("POST", name, verb: "test", body, api: api, ws: ws, wire: wire))
    }

    /// TestWorkflow's answer: the event it used, and what each step would do (its kind as a word).
    static func dryRun(_ data: Data) throws -> DryRun {
        let r = try BoardV1.decode(Components.Schemas.TestWorkflowResponse.self, from: data)
        let steps = (r.steps ?? []).map {
            DryRun.Step(id: $0.step ?? "?", kind: BoardV1.word($0.kind, "WORKFLOW_STEP_KIND_") ?? "", would: $0.would ?? "")
        }
        return DryRun(event: r.event.flatMap { BoardV1.plain($0) } ?? .object([:]), steps: steps,
                      trace: WorkflowGraphRun(wires: r.wires, nodes: r.nodes))
    }

    /// Core's error body as Refused: its message, a file's problems, a conflict's revision.
    static func refused(_ status: Int, _ data: Data) -> Refused {
        struct Envelope: Decodable {
            struct E: Decodable {
                let message: String
                let problems: [Refused.Problem]?
                let revision: Int?
            }
            let error: E
        }
        guard let e = try? JSONDecoder().decode(Envelope.self, from: data).error else {
            return Refused(status: status, message: status == 404 ? "That workflow isn't there." : "Core answered \(status).")
        }
        return Refused(status: status, message: e.message, problems: e.problems ?? [], revision: e.revision)
    }

    /// A workflow's custom verb (`…/workflows/canary:save`) with the app's token, its body as protobuf's JSON.
    private static func send(_ method: String, _ name: String, verb: String, _ body: some Encodable, api: API, ws: String,
                             wire: Wire) async throws -> Data {
        let name = name.addingPercentEncoding(withAllowedCharacters: .urlPathAllowed.subtracting(CharacterSet(charactersIn: "/:"))) ?? name
        guard let url = URL(string: api.baseURL.absoluteString.trimmingCharacters(in: CharacterSet(charactersIn: "/"))
                            + "\(BoardV1.typedPrefix)/v1/workspaces/\(ws)/workflows/\(name):\(verb)") else {
            throw Refused(status: 0, message: "That isn't a workflow's address.")
        }
        var req = URLRequest(url: url)
        req.httpMethod = method
        req.setValue("Bearer \(api.token)", forHTTPHeaderField: "Authorization")
        req.setValue("application/json", forHTTPHeaderField: "Content-Type")
        req.setValue(UUID().uuidString, forHTTPHeaderField: "Idempotency-Key")
        req.httpBody = try BoardV1.protoEncoder.encode(body)
        let (data, response) = try await wire.data(for: req)
        let status = (response as? HTTPURLResponse)?.statusCode ?? 0
        guard (200..<300).contains(status) else { throw refused(status, data) }
        return data
    }
}

extension API {
    /// The workflows' calls in this token's workspace.
    func workflowsV1() async throws -> (v1: BoardV1, ws: String) {
        let v1 = BoardV1(self)
        return (v1, try await v1.workspace().id)
    }
}
