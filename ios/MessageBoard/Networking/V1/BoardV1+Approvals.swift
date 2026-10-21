import Foundation
import OpenAPIRuntime

// API v1 for approvals (thread 10562 [11205], [11215], [11221]): a command on one of your machines asks to act as
// you, and one of your devices approves it, signed, or denies it. Core answers each with the approval as it is
// now; only your own are yours to see. Shared with the Mac.

extension BoardV1 {
    typealias ApprovalOut = Components.Schemas.ApprovalOut

    /// Yours, newest first: those still waiting on you, or (pending false) the last hundred, however they ended.
    func approvals(in ws: String, pending: Bool = true) async throws -> [Approval] {
        switch try await client.listApprovals(path: .init(ws: ws), query: .init(state: pending ? "pending" : nil)) {
        case .ok(let ok): return try ok.body.json.items.map(V1Models.approval)
        case .unprocessableContent: throw Failure.invalid("Core couldn't list your approvals.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// One of yours as it is now (404: not yours, or no such approval).
    func approval(_ id: String, in ws: String) async throws -> Approval {
        switch try await client.getApproval(path: .init(aid: id, ws: ws)) {
        case .ok(let ok): return V1Models.approval(try ok.body.json)
        case .unprocessableContent: throw Failure.invalid("Core couldn't read that approval.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// Approves it with `approval` signed by this device: then the machine's command runs as you on the card's
    /// routes, up to its limit, for 2 minutes. 403 with core's words: a device that isn't in, a stale or reused
    /// signature, a card that's changed; 409: decided or expired already.
    func approve(_ id: String, signed: SignedRequest, in ws: String) async throws -> Approval {
        let body = Components.Schemas.ApprovalSigned(signed: Self.signed(signed))
        switch try await client.approve(path: .init(aid: id, ws: ws), body: .json(body)) {
        case .ok(let ok): return V1Models.approval(try ok.body.json)
        case .unprocessableContent: throw Failure.invalid("Core couldn't take that approval.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// Denies it, unsigned: it grants nothing. 409 if it was decided or expired already.
    func deny(_ id: String, in ws: String) async throws -> Approval {
        switch try await client.deny(path: .init(aid: id, ws: ws)) {
        case .ok(let ok): return V1Models.approval(try ok.body.json)
        case .unprocessableContent: throw Failure.invalid("Core couldn't deny that approval.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }
}

extension V1Models {
    static func approval(_ a: BoardV1.ApprovalOut) -> Approval {
        Approval(id: a.id, person: a.person, machine: a.machine, askedBy: a.askedBy, command: a.command, summary: a.summary,
                 routes: a.routes.map { Approval.Route(method: $0.method, path: $0.path) }, limit: a.limit,
                 requestSHA256: a.requestSha256, state: a.state, createdAt: a.createdAt, expiresAt: a.expiresAt,
                 approvedAt: a.approvedAt, endsAt: a.endsAt, decidedByDevice: a.decidedByDevice,
                 calls: (a.calls ?? []).map { Approval.Call(method: $0.method, path: $0.path, status: $0.status, at: $0.at) },
                 kind: a.kind ?? "command", lasts: a.lasts,
                 asker: a.asker.map { Approval.Asker(command: $0.command, tty: $0.tty, pid: $0.pid, at: $0.at) }, setup: a.setup.flatMap(setup), plan: a.plan.map { $0.compactMap(planCall) },
                 upgrade: a.upgrade.flatMap(upgrade))
    }

    /// An upgrade card's `upgrade` (a free object in the spec: AP6, upgrades.py), read as the app shows and signs it.
    /// One it can't read is none, so the card's hash doesn't match and it can't be approved here.
    static func upgrade(_ u: BoardV1.ApprovalOut.UpgradePayload) -> Approval.Upgrade? {
        guard let data = try? JSONEncoder().encode(u) else { return nil }
        return try? JSONDecoder().decode(Approval.Upgrade.self, from: data)
    }

    /// One call of a setup card's plan (free objects in the spec: depcore, thread 7431 [13463]). One it can't read is
    /// left out, so the card's hash doesn't match and it can't be approved here.
    static func planCall(_ p: BoardV1.ApprovalOut.PlanPayloadPayload) -> Approval.PlanCall? {
        guard let data = try? JSONEncoder().encode(p) else { return nil }
        return try? JSONDecoder().decode(Approval.PlanCall.self, from: data)
    }

    /// A setup card's `setup` (a free object in the spec: depcore, thread 7431 [13417]), read as the app shows and signs
    /// it. One it can't read is none, so the card's hash doesn't match and it can't be approved here.
    static func setup(_ s: BoardV1.ApprovalOut.SetupPayload) -> Approval.Setup? {
        guard let data = try? JSONEncoder().encode(s) else { return nil }
        return try? JSONDecoder().decode(Approval.Setup.self, from: data)
    }
}
