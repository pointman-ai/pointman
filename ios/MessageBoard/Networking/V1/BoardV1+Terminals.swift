import Foundation
import OpenAPIRuntime

// API v1 for terminals from the apps (MB-259): answering a session's question card, and opening a
// terminal for the stream to carry (Support/Terminals.swift). Owners only: core answers anyone
// else 403. Shared with the Mac.

extension BoardV1 {
    typealias Question = Components.Schemas.QuestionOut
    typealias Terminal = Components.Schemas.TerminalOut

    /// Answers a session's question with one of its options' keys. Core types it into the pane
    /// (through the node) and answers with the question as it is now.
    func answerQuestion(_ id: String, key: String, in ws: String) async throws -> Question {
        switch try await client.answerQuestion(path: .init(question: id, ws: ws), body: .json(.init(key: key))) {
        case .ok(let ok): return try ok.body.json
        case .unprocessableContent: throw Failure.invalid("Core couldn't take that answer.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// Asks core to open a terminal on a machine: it sends the node `terminal.open` with the sealed
    /// key, and answers with the terminal's id for the frames (201). 409: no node there takes
    /// terminals; 400: that agent isn't on that machine.
    func openTerminal(_ r: TerminalRequest, in ws: String) async throws -> String {
        let body = Components.Schemas.NewTerminal(
            cols: r.cols, folder: r.target.folder, handle: r.target.handle,
            kind: r.target.kind == .shell ? .shell : .session, machine: r.target.machine, rows: r.rows,
            sealedKey: r.sealedKey, thread: r.target.thread.map { .init(value2: "thr_\($0)") })
        switch try await client.openTerminal(path: .init(ws: ws), body: .json(body)) {
        case .created(let made): return try made.body.json.id
        case .unprocessableContent: throw Failure.invalid("Core couldn't take that terminal.")
        case .undocumented(let status, let payload):
            let failure = await Failure(status, payload)
            if status == 404 || status == 405 { throw TerminalProblem("This board can't open terminals yet.") }
            throw failure
        }
    }
}
