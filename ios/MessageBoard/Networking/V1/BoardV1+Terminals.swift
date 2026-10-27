import Foundation
import OpenAPIRuntime

// API v1 for terminals from the apps (MB-259): answering a session's question card, and opening a
// terminal for the stream to carry (Support/Terminals.swift). Owners only: core answers anyone
// else 403. And the relays its iroh endpoint uses (PFE-34). Shared with the Mac.

extension BoardV1 {
    static func signed(_ s: SignedRequest) -> Components.Schemas.Signed {
        .init(device: s.device, payload: s.payload, signature: s.signature)
    }

    /// Answers a session's question with one of its options' keys. Core types it into the pane
    /// (through the node) and answers with the question as it is now.
    func answerQuestion(_ id: String, key: String, signed: SignedRequest? = nil, in ws: String) async throws -> SessionQuestion {
        let body = Components.Schemas.AnswerQuestionRequest(key: key, question: .init(id), signed: signed.map(Self.signed))
        switch try await client.answerQuestion(path: .init(workspace: ws, question: id), body: .json(body)) {
        case .ok(let ok):
            let got = try ok.body.json
            return try got.question.flatMap { V1Models.question($0, linked: Linked(got.linked)) }.orThrow()
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// Asks core to open a terminal on a machine: it sends the node `terminal.open` with the sealed
    /// key, and answers with the terminal's id for the frames (201). 409: no node there takes
    /// terminals; 400: that agent isn't on that machine.
    func openTerminal(_ r: TerminalRequest, in ws: String) async throws -> String {
        switch try await client.createTerminal(path: .init(workspace: ws), body: .json(Self.newTerminal(r))) {
        case .created(let made): return try (try made.body.json.terminal?.id?.id).orThrow()
        case .undocumented(let status, let payload):
            let failure = await Failure(status, payload)
            if status == 404 || status == 405 { throw TerminalProblem("This board can't open terminals yet.") }
            throw failure
        }
    }

    /// The open's request. An agent's pane: who may type and until when (signed too), and the pane's ref core
    /// routes by. A shell that starts a program: its line, as the signed payload has it (EXT-16).
    static func newTerminal(_ r: TerminalRequest) -> Components.Schemas.CreateTerminalRequest {
        let driving = r.target.driver != nil && r.driverUntil != nil
        return .init(agent: r.target.handle.map { .init(handle: $0) }, cols: Int32(r.cols),
                     command: r.target.kind == .shell ? r.target.command : nil,
                     driver: driving ? r.target.driver.map { .init(handle: $0) } : nil,
                     driverMode: driving ? enumValue("type", "DRIVER_MODE_") : nil,
                     driverUntil: driving ? r.driverUntil.map { Date(timeIntervalSince1970: Double($0)) } : nil, folder: r.target.folder,
                     kind: enumValue(r.target.kind == .shell ? "shell" : "session", "KIND_"), machine: .init(r.target.machine),
                     openId: r.openID, paneRef: r.target.paneRef, rows: Int32(r.rows), sealedKey: r.sealedKey,
                     signed: r.signed.map(Self.signed))
    }

    /// Registers this app's iroh endpoint for our relays as this device, and answers their list
    /// (docs/dev/relays.md): a relay lets through only the IDs core has. A token that isn't a paired
    /// device's is refused (403), with core's reason.
    func relays(endpoint: String, in ws: String) async throws -> [IrohRelay] {
        switch try await client.registerRelays(path: .init(workspace: ws), body: .json(.init(endpointId: endpoint))) {
        case .ok(let ok):
            return (try ok.body.json.relays ?? []).compactMap { r in r.url.map { IrohRelay(url: $0, quicPort: r.quicPort.map(Int.init)) } }
        case .undocumented(let status, let payload):
            if status == 404 || status == 405 { throw TerminalProblem("This board has no relays yet.") }
            throw await Failure(status, payload)
        }
    }
}

extension V1Models {
    /// A session's question from the typed calls: who answered it by handle, kinds and states as their words.
    static func question(_ q: Components.Schemas.Question, linked: Linked) -> SessionQuestion? {
        guard let id = q.id?.id else { return nil }
        return SessionQuestion(id: id, text: q.text ?? "", kind: BoardV1.word(q.kind, "KIND_") ?? "",
                               options: (q.options ?? []).compactMap { o in o.key.map { .init(key: $0, label: o.label ?? $0) } },
                               state: BoardV1.word(q.state, "STATE_") ?? "", answeredBy: linked.member(q.answeredBy)?.handle,
                               answer: q.answer, answeredAt: BoardV1.seconds(q.answeredAt), machine: MachineNames.shared.key(q.machine), pane: q.pane)
    }
}
