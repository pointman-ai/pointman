import Foundation
import OpenAPIRuntime

// The engagement log on API v1 (core's engage.py; James, thread 9495: search and recsys): a visit to a thread
// or a task opens when it comes on screen, saying where it was opened from, and closes when it goes, with how
// long it was on screen and whether it was read to the end. What core counts ranks search. Screens don't call
// these: Support/Engagements.swift does, once per visit. Shared with the Mac.

extension BoardV1 {
    /// Where a visit was opened from (core's EngagementSource): what the app sends.
    enum EngageSource: String, Hashable, Sendable, CaseIterable {
        case mention, search, list, push, link, other
    }

    /// A visit starts: `subject` is a thread (`thr_12`) or a task (`item_412`, or its ref `MB-14`). Core answers
    /// with the visit's id, for its close.
    func openEngagement(_ subject: String, from source: EngageSource, query: String?, in ws: String) async throws -> String {
        var body = Components.Schemas.CreateEngagementRequest(query: query, source: Self.enumValue(source.rawValue, "SOURCE_"))
        if subject.hasPrefix("thr_") {
            body.thread = .init(subject)
        } else if let n = Self.number(subject), subject.hasPrefix("item_") {
            body.task = .init(id: .init(n))
        } else {
            body.task = .init(ref: subject)
        }
        switch try await client.createEngagement(path: .init(workspace: ws), body: .json(body)) {
        case .created(let made): return try (try made.body.json.engagement?.id?.value).orThrow()
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// The visit ends: seconds on screen, and whether the end was seen. Closing twice is fine.
    func closeEngagement(_ id: String, dwell: Double, readToEnd: Bool, in ws: String) async throws {
        let body = Components.Schemas.CloseEngagementRequest(dwell: Self.duration(seconds: dwell), engagement: .init(id), readToEnd: readToEnd)
        switch try await client.closeEngagement(path: .init(workspace: ws, engagement: id), body: .json(body)) {
        case .ok: return
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }
}
