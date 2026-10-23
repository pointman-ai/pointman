import Foundation
import OpenAPIRuntime

// The engagement log on API v1 (core's engage.py; James, thread 9495: search and recsys): a visit to a thread
// or a task opens when it comes on screen, saying where it was opened from, and closes when it goes, with how
// long it was on screen and whether it was read to the end. What core counts ranks search. Screens don't call
// these: Support/Engagements.swift does, once per visit. Shared with the Mac.

extension BoardV1 {
    typealias EngageSource = OldComponents.Schemas.EngagementOpen.SourcePayload

    /// A visit starts: `subject` is a thread (`thr_12`) or an item (`item_412`, or its ref `MB-14`). Core answers
    /// with the visit's id, for its close.
    func openEngagement(_ subject: String, from source: EngageSource, query: String?, in ws: String) async throws -> String {
        let body = OldComponents.Schemas.EngagementOpen(query: query, source: source, subject: subject)
        switch try await old.openEngagement(path: .init(ws: ws), body: .json(body)) {
        case .created(let made): return try made.body.json.id
        case .unprocessableContent: throw Failure.invalid("Core couldn't take that visit.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// The visit ends: seconds on screen, and whether the end was seen. Closing twice is fine.
    func closeEngagement(_ id: String, dwell: Double, readToEnd: Bool, in ws: String) async throws {
        let body = OldComponents.Schemas.EngagementClose(dwell: dwell, readToEnd: readToEnd)
        switch try await old.closeEngagement(path: .init(eng: id, ws: ws), body: .json(body)) {
        case .noContent: return
        case .unprocessableContent: throw Failure.invalid("Core couldn't take that close.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }
}
