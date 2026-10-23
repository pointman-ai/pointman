import Foundation
import OpenAPIRuntime

// API v1 for terminals from the apps (MB-259): answering a session's question card, and opening a
// terminal for the stream to carry (Support/Terminals.swift). Owners only: core answers anyone
// else 403. And the relays its iroh endpoint uses (PFE-34). Shared with the Mac.

extension BoardV1 {
    typealias Question = OldComponents.Schemas.QuestionOut
    typealias Terminal = OldComponents.Schemas.TerminalOut

    static func signed(_ s: SignedRequest) -> OldComponents.Schemas.Signed {
        .init(device: s.device, payload: s.payload, signature: s.signature)
    }

    /// Answers a session's question with one of its options' keys. Core types it into the pane
    /// (through the node) and answers with the question as it is now.
    func answerQuestion(_ id: String, key: String, signed: SignedRequest? = nil, in ws: String) async throws -> Question {
        let body = OldComponents.Schemas.QuestionAnswer(key: key, signed: signed.map(Self.signed))
        switch try await old.answerQuestion(path: .init(question: id, ws: ws), body: .json(body)) {
        case .ok(let ok): return try ok.body.json
        case .unprocessableContent: throw Failure.invalid("Core couldn't take that answer.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// Asks core to open a terminal on a machine: it sends the node `terminal.open` with the sealed
    /// key, and answers with the terminal's id for the frames (201). 409: no node there takes
    /// terminals; 400: that agent isn't on that machine.
    func openTerminal(_ r: TerminalRequest, in ws: String) async throws -> String {
        switch try await old.openTerminal(path: .init(ws: ws), body: .json(Self.newTerminal(r))) {
        case .created(let made): return try made.body.json.id
        case .unprocessableContent: throw Failure.invalid("Core couldn't take that terminal.")
        case .undocumented(let status, let payload):
            let failure = await Failure(status, payload)
            if status == 404 || status == 405 { throw TerminalProblem("This board can't open terminals yet.") }
            throw failure
        }
    }

    /// The open's body. An agent's pane: who may type and until when (signed too), and the pane's ref core
    /// routes by. A shell that starts a program: its line, as the signed payload has it (EXT-16).
    static func newTerminal(_ r: TerminalRequest) -> OldComponents.Schemas.NewTerminal {
        let driving = r.target.driver != nil && r.driverUntil != nil
        return OldComponents.Schemas.NewTerminal(
            cols: r.cols, command: r.target.kind == .shell ? r.target.command : nil,
            driver: driving ? r.target.driver : nil, driverMode: driving ? ._type : nil,
            driverUntil: driving ? r.driverUntil : nil, folder: r.target.folder, handle: r.target.handle,
            kind: r.target.kind == .shell ? .shell : .session, machine: r.target.machine, openId: r.openID,
            paneRef: r.target.paneRef, rows: r.rows, sealedKey: r.sealedKey, signed: r.signed.map(Self.signed))
    }

    /// Registers this app's iroh endpoint for our relays as this device, and answers their list
    /// (docs/dev/relays.md): a relay lets through only the IDs core has. A token that isn't a paired
    /// device's is refused (403), with core's reason.
    func relays(endpoint: String, in ws: String) async throws -> [IrohRelay] {
        switch try await old.appRelays(path: .init(ws: ws), body: .json(.init(endpointId: endpoint))) {
        case .ok(let ok): return try ok.body.json.relays.map { IrohRelay(url: $0.url, quicPort: $0.quicPort) }
        case .unprocessableContent: throw Failure.invalid("Core couldn't take this device's iroh ID.")
        case .undocumented(let status, let payload):
            if status == 404 || status == 405 { throw TerminalProblem("This board has no relays yet.") }
            throw await Failure(status, payload)
        }
    }
}
