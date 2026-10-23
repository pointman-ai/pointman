import Foundation
import OpenAPIRuntime

// Workflows on API v1 (docs/dev/workflows.md, "The API and CLI"; FLOW-4): the list, each file with its revision (and a
// kept one, `?revision=`, for an agent's draft beside the live one), the schema the editor reads, what each trigger saw,
// its runs, its webhook's secret and a sender's key, through the generated client. A save and a dry run go as plain
// requests (WorkflowCalls), since core's 422 lists every problem in the file and the spec's 422 is FastAPI's, which
// doesn't. Shared with the Mac.

extension BoardV1 {
    typealias WorkflowListed = Components.Schemas.WorkflowOut
    typealias WorkflowFileOut = Components.Schemas.WorkflowFileOut
    typealias WorkflowEventOut = Components.Schemas.WorkflowEventOut
    typealias WorkflowRunOut = Components.Schemas.WorkflowRunOut
    typealias WorkflowSecret = Components.Schemas.WorkflowSecret

    func workflows(in ws: String) async throws -> [WorkflowListed] {
        switch try await client.listWorkflows(path: .init(ws: ws)) {
        case .ok(let ok): return try ok.body.json
        case .unprocessableContent: throw Failure.invalid("That isn't a workspace.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// A workflow's file: the newest revision, or a kept one.
    func workflowFile(_ name: String, revision: Int? = nil, in ws: String) async throws -> WorkflowFileOut {
        switch try await client.getWorkflowFile(path: .init(name: name, ws: ws), query: .init(revision: revision)) {
        case .ok(let ok): return try ok.body.json
        case .unprocessableContent: throw Failure.invalid("That isn't a workflow's revision.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    func workflowSchema(in ws: String) async throws -> WorkflowSchema {
        switch try await client.workflowSchema(path: .init(ws: ws)) {
        case .ok(let ok): return WorkflowSchema(V1Models.json(try ok.body.json) ?? .null)
        case .unprocessableContent: throw Failure.invalid("That isn't a workspace.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// What its trigger saw lately (the last 50, a week), newest first, matched or not.
    func workflowEvents(_ name: String, in ws: String) async throws -> [WorkflowEvent] {
        switch try await client.workflowEvents(path: .init(name: name, ws: ws)) {
        case .ok(let ok): return try ok.body.json.map(WorkflowEvent.init)
        case .unprocessableContent: throw Failure.invalid("That isn't a workflow.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// Its runs, newest first, each with its log.
    func workflowRuns(_ name: String, limit: Int = Workflows.runsShown, in ws: String) async throws -> [WorkflowRun] {
        switch try await client.workflowRuns(path: .init(name: name, ws: ws), query: .init(limit: limit)) {
        case .ok(let ok): return try ok.body.json.map(WorkflowRun.init)
        case .unprocessableContent: throw Failure.invalid("Core couldn't list those runs.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// A new secret for its webhook, shown this once with the address deliveries go to; the old one stops working.
    /// 409: it has one now (or its trigger has no webhook), and core says which.
    func newWorkflowSecret(_ name: String, in ws: String) async throws -> WorkflowSecret {
        switch try await client.newWorkflowSecret(path: .init(name: name, ws: ws)) {
        case .ok(let ok): return try ok.body.json
        case .unprocessableContent: throw Failure.invalid("That isn't a workflow.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// The sender's own signing key (Stripe's `whsec_…`), kept encrypted by core and never shown again; nil takes it away.
    func putSenderKey(_ name: String, key: String?, in ws: String) async throws {
        switch try await client.putSenderKey(path: .init(name: name, ws: ws), body: .json(.init(key: key))) {
        case .noContent: return
        case .unprocessableContent: throw Failure.invalid("A sender's key is 8 to 512 characters.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    func deleteWorkflow(_ name: String, in ws: String) async throws {
        switch try await client.deleteWorkflow(path: .init(name: name, ws: ws)) {
        case .noContent: return
        case .unprocessableContent: throw Failure.invalid("That isn't a workflow.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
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

    init(_ e: BoardV1.WorkflowEventOut) {
        self.init(at: BoardV1.seconds(e.at) ?? 0, matched: e.matched, run: e.run, event: V1Models.json(e.event) ?? .object([:]))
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

    init(id: Int, state: String, step: Int = 0, revision: Int = 1, startedAt: Double, updatedAt: Double? = nil,
         error: String? = nil, skipped: Int = 0, waiting: JSONValue? = nil, log: [Entry] = [], event: JSONValue = .object([:])) {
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
    }

    init(_ r: BoardV1.WorkflowRunOut) {
        let log = r.log.compactMap { V1Models.json($0) }.map { e -> Entry in
            let at: Double? = switch e.at("at") { case .number(let n)?: n; case .string(let s)?: BoardV1.seconds(s); default: nil }
            return Entry(step: e.at("id")?.string ?? "?", kind: e.at("kind")?.string ?? "", at: at, did: e.at("did")?.string,
                         error: e.at("error")?.string)
        }
        self.init(id: r.id, state: r.state, step: r.step, revision: r.revision, startedAt: BoardV1.seconds(r.startedAt) ?? 0,
                  updatedAt: BoardV1.seconds(r.updatedAt), error: r.error, skipped: r.skipped ?? 0,
                  waiting: r.waiting.flatMap { V1Models.json($0) }, log: log, event: V1Models.json(r.event) ?? .object([:]))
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
        }

        let status: Int
        let message: String
        var problems: [Problem] = []
        /// a 409's: the revision core has now
        var revision: Int? = nil
        var errorDescription: String? { message }
    }

    struct Saved: Equatable, Decodable {
        let name: String
        let revision: Int
        let on: Bool
        let draft: Bool
        let liveRevision: Int?
        let saved: Bool
        enum CodingKeys: String, CodingKey { case name, revision, on, draft, saved, liveRevision = "live_revision" }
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
    }

    /// Saves `text` as workflow `name` (making it, if new), from `revision` (If-Match; nil for a new one). A person's
    /// save that says `on = true` switches that revision on, running as them.
    static func save(_ name: String, text: String, revision: Int?, dryRun: Bool = false, api: API, ws: String,
                     wire: Wire = WorkflowCalls.wire) async throws -> Saved {
        var path = "v1/workspaces/\(ws)/workflows/\(name)/toml"
        if dryRun { path += "?dry_run=true" }
        let data = try await send("PUT", path, ["text": .string(text)], ifMatch: revision, api: api, wire: wire)
        return try JSONDecoder().decode(Saved.self, from: data)
    }

    /// What each step would do with `event` (nil: the last its trigger saw, else a sample), with `text` (an unsaved
    /// file) or the saved one; nothing is done.
    static func test(_ name: String, text: String?, event: JSONValue?, api: API, ws: String, wire: Wire = WorkflowCalls.wire) async throws -> DryRun {
        var body: [String: JSONValue] = [:]
        if let text { body["text"] = .string(text) }
        if let event { body["event"] = event }
        let data = try await send("POST", "v1/workspaces/\(ws)/workflows/\(name)/test", body, api: api, wire: wire)
        return try dryRun(data)
    }

    static func dryRun(_ data: Data) throws -> DryRun {
        let json = try JSONDecoder().decode(JSONValue.self, from: data)
        var steps: [DryRun.Step] = []
        if case .array(let list)? = json.at("steps") {
            for s in list {
                steps.append(DryRun.Step(id: s.at("id")?.string ?? "?", kind: s.at("kind")?.string ?? "", would: s.at("would")?.string ?? ""))
            }
        }
        return DryRun(event: json.at("event") ?? .object([:]), steps: steps)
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

    private static func send(_ method: String, _ path: String, _ body: [String: JSONValue], ifMatch: Int? = nil, api: API,
                             wire: Wire) async throws -> Data {
        guard let url = URL(string: api.baseURL.absoluteString.trimmingCharacters(in: CharacterSet(charactersIn: "/")) + "/" + path) else {
            throw Refused(status: 0, message: "That isn't a workflow's address.")
        }
        var req = URLRequest(url: url)
        req.httpMethod = method
        req.setValue("Bearer \(api.token)", forHTTPHeaderField: "Authorization")
        req.setValue("application/json", forHTTPHeaderField: "Content-Type")
        req.setValue(UUID().uuidString, forHTTPHeaderField: "Idempotency-Key")
        if let ifMatch { req.setValue(String(ifMatch), forHTTPHeaderField: "If-Match") }
        req.httpBody = try JSONEncoder().encode(body)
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
