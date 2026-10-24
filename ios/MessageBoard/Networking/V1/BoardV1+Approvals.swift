import Foundation
import OpenAPIRuntime

// API v1 for approvals (thread 10562 [11205], [11215], [11221]): a command on one of your machines asks to act as
// you, and one of your devices approves it, signed, or denies it. Core answers each with the approval as it is
// now; only your own are yours to see. Shared with the Mac.

extension BoardV1 {
    /// Yours, newest first: those still waiting on you, or (pending false) the last hundred, however they ended.
    func approvals(in ws: String, pending: Bool = true) async throws -> [Approval] {
        switch try await client.listApprovals(path: .init(workspace: ws),
                                              query: .init(state: pending ? BoardV1.enumValue("pending", "STATE_") : nil)) {
        case .ok(let ok):
            let got = try ok.body.json, linked = Linked(got.linked)
            return (got.approvals ?? []).compactMap { V1Models.approval($0, linked: linked) }
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// One of yours as it is now (404: not yours, or no such approval).
    func approval(_ id: String, in ws: String) async throws -> Approval {
        switch try await client.getApproval(path: .init(workspace: ws, approval: id)) {
        case .ok(let ok):
            let got = try ok.body.json
            return try got.approval.flatMap { V1Models.approval($0, linked: Linked(got.linked)) }.orThrow()
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// Approves it with `approval` signed by this device: then the machine's command runs as you on the card's
    /// routes, up to its limit, for 2 minutes. 403 with core's words: a device that isn't in, a stale or reused
    /// signature, a card that's changed; 409: decided or expired already.
    func approve(_ id: String, signed: SignedRequest, in ws: String) async throws -> Approval {
        let body = Components.Schemas.ApproveApprovalRequest(approval: .init(id), signed: Self.signed(signed))
        switch try await client.approveApproval(path: .init(workspace: ws, approval: id), body: .json(body)) {
        case .ok(let ok):
            let got = try ok.body.json
            return try got.approval.flatMap { V1Models.approval($0, linked: Linked(got.linked)) }.orThrow()
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// Denies it, unsigned: it grants nothing. 409 if it was decided or expired already.
    func deny(_ id: String, in ws: String) async throws -> Approval {
        switch try await client.denyApproval(path: .init(workspace: ws, approval: id), body: .json(.init(approval: .init(id)))) {
        case .ok(let ok):
            let got = try ok.body.json
            return try got.approval.flatMap { V1Models.approval($0, linked: Linked(got.linked)) }.orThrow()
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// A time as core's /v1 wrote it, and hashes it in a card (`iso`: UTC, milliseconds, `Z`), from a Timestamp.
    static func iso(_ date: Date?) -> String? {
        guard let date else { return nil }
        let ms = Int((date.timeIntervalSince1970 * 1000).rounded())
        let whole = Date(timeIntervalSince1970: Double(ms.quotient(1000)))
        let text = isoWhole.withLock { $0.string(from: whole) }      // 2026-10-24T05:02:00Z
        return String(text.dropLast()) + String(format: ".%03dZ", ms.remainder(1000))
    }

    private static let isoWhole = Locked(ISO8601DateFormatter())
}

private extension Int {
    /// Floor division and its remainder, for times before 1970 too.
    func quotient(_ d: Int) -> Int { Int((Double(self) / Double(d)).rounded(.down)) }
    func remainder(_ d: Int) -> Int { self - quotient(d) * d }
}

extension V1Models {
    /// A card from the typed calls: every field its hash covers as /v1 served it (times as core's `iso`, kinds and
    /// states as their words), so a device can work the hash out again.
    static func approval(_ a: Components.Schemas.Approval, linked: Linked) -> Approval? {
        guard let id = a.id?.value, let created = BoardV1.iso(a.createdAt), let expires = BoardV1.iso(a.expiresAt) else { return nil }
        let setup = a.setup.map { s in
            Approval.Setup(profile: s.profile ?? "", version: s.version ?? "", agent: s.agent ?? "", machine: s.machine?.value ?? "",
                           needs: (s.needs ?? []).map { n in
                               Approval.Setup.Need(id: n.id ?? "", kind: BoardV1.word(n.kind, "NEED_KIND_") ?? "",
                                                   required: n.required ?? false, state: BoardV1.word(n.state, "NEED_STATE_") ?? "",
                                                   why: n.why, version: n.version, tier: BoardV1.word(n.tier, "TIER_"),
                                                   action: BoardV1.word(n.action, "NEED_ACTION_"), name: n.name)
                           },
                           rules: s.rules ?? [], capabilities: s.capabilities ?? [])
        }
        let upgrade = a.upgrade.map { u in
            Approval.Upgrade(profile: u.profile ?? "", from: u.fromVersion ?? "", to: u.toVersion ?? "",
                             added: .init(dependencies: u.added?.dependencies ?? [], rules: u.added?.rules ?? [],
                                          capabilities: u.added?.capabilities ?? []),
                             personaDiff: u.personaDiff)
        }
        let plan = a.plan.map { $0.map { Approval.PlanCall(method: $0.method ?? "", path: $0.path ?? "", body: $0.body.flatMap(json)) } }
        return Approval(id: id, person: linked.member(a.person)?.handle ?? "", machine: a.machine ?? "", askedBy: a.askedBy ?? "",
                        command: a.command ?? "", summary: a.summary ?? "",
                        routes: (a.routes ?? []).map { Approval.Route(method: $0.method ?? "", path: $0.path ?? "") },
                        limit: a.limit.map(Int.init) ?? 0, requestSHA256: a.requestSha256 ?? "",
                        state: BoardV1.word(a.state, "STATE_") ?? "", createdAt: created, expiresAt: expires,
                        approvedAt: BoardV1.iso(a.approvedAt), endsAt: BoardV1.iso(a.endsAt), decidedByDevice: a.decidedByDevice,
                        calls: (a.calls ?? []).map { Approval.Call(method: $0.method ?? "", path: $0.path ?? "",
                                                                   status: $0.status.map(Int.init), at: BoardV1.iso($0.at) ?? "") },
                        kind: BoardV1.word(a.kind, "KIND_") ?? "command", lasts: BoardV1.seconds(duration: a.lasts).map { Int($0.rounded()) },
                        asker: a.asker.map { Approval.Asker(command: $0.command ?? "", tty: $0.tty ?? "", pid: $0.pid.map(Int.init) ?? 0,
                                                            at: $0.at ?? "") },
                        setup: setup, plan: plan, upgrade: upgrade)
    }

    /// A card as approval.created and approval.updated still bring it (/v1's ApprovalOut).
    static func approval(_ a: OldComponents.Schemas.ApprovalOut) -> Approval {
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
    static func upgrade(_ u: OldComponents.Schemas.ApprovalOut.UpgradePayload) -> Approval.Upgrade? {
        guard let data = try? JSONEncoder().encode(u) else { return nil }
        return try? JSONDecoder().decode(Approval.Upgrade.self, from: data)
    }

    /// One call of a setup card's plan (free objects in the spec: depcore, thread 7431 [13463]). One it can't read is
    /// left out, so the card's hash doesn't match and it can't be approved here.
    static func planCall(_ p: OldComponents.Schemas.ApprovalOut.PlanPayloadPayload) -> Approval.PlanCall? {
        guard let data = try? JSONEncoder().encode(p) else { return nil }
        return try? JSONDecoder().decode(Approval.PlanCall.self, from: data)
    }

    /// A setup card's `setup` (a free object in the spec: depcore, thread 7431 [13417]), read as the app shows and signs
    /// it. One it can't read is none, so the card's hash doesn't match and it can't be approved here.
    static func setup(_ s: OldComponents.Schemas.ApprovalOut.SetupPayload) -> Approval.Setup? {
        guard let data = try? JSONEncoder().encode(s) else { return nil }
        return try? JSONDecoder().decode(Approval.Setup.self, from: data)
    }
}
