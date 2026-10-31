import Foundation

// CallService on the typed client (VOICE-16, docs/dev/calls.md; calls_service.proto): CallStore's side of core, each
// answer's Call as a CallState. Shared with the Mac.

extension CallState {
    /// Core's Call; nil without its id or its thread. Its answer's or event's Linked names each busy agent's thread and
    /// channel (VOICE-40).
    init?(_ c: Components.Schemas.Call, linked: Linked = .none) {
        guard let id = c.id, let thread = c.thread?.number else { return nil }
        let endReason = BoardV1.word(c.endReason, "END_REASON_").flatMap(EndReason.init(rawValue:))
        let state = BoardV1.word(c.state, "STATE_").flatMap(Phase.init(rawValue:))
        self.init(id: id, thread: thread, machine: MachineNames.shared.key(c.machine) ?? "",
                  state: state ?? (endReason != nil || c.endedAt != nil ? .ended : .live),
                  startedBy: c.startedBy?.id, startedAt: c.startedAt, endedAt: c.endedAt, endReason: endReason,
                  endedBy: c.endedBy?.id, members: (c.members ?? []).compactMap(Member.init),
                  joined: (c.joined ?? []).compactMap(\.id), agents: (c.agents ?? []).compactMap(\.id),
                  post: c.post?.number, waiting: (c.waiting ?? []).compactMap { Wait($0, linked: linked) })
    }
}

extension CallState.Wait {
    init?(_ w: Components.Schemas.CallWait, linked: Linked) {
        guard let agent = w.agent?.id else { return nil }
        let thread = w.thread?.number
        let channel = linked.channel(linked.thread(w.thread)?.channel)
        self.init(agent: agent, run: w.run?.id, thread: thread, channel: BoardV1.number(channel?.id) ?? linked.thread(w.thread)?.channel?.number,
                  channelName: channel?.name, dm: BoardV1.word(channel?.kind, "KIND_") == "dm", since: w.since)
    }
}

extension CallState.Member {
    init?(_ m: Components.Schemas.CallMember) {
        guard let member = m.member?.id else { return nil }
        self.init(member: member, agent: m.agent ?? false, joinedAt: m.joinedAt, muted: m.muted ?? false, hand: m.hand ?? false)
    }
}

/// CallsAPI on core: the typed client, in the signed-in workspace.
struct BoardCalls: CallsAPI {
    let v1: BoardV1
    /// the board's address and token, for the share calls the typed client doesn't have yet (CallShares.swift)
    var api: API? = nil

    private func ws() async throws -> String { try await v1.workspace().id }

    private func read(_ c: Components.Schemas.Call?, _ linked: Components.Schemas.Linked?) throws -> CallState {
        guard let c, let call = CallState(c, linked: Linked(linked)) else { throw BoardV1.unread("call") }
        return call
    }

    func start(thread: Int, agents: [String], machine: String?) async throws -> CallState {
        let ws = try await ws()
        let body = Components.Schemas.StartCallRequest(agents: agents.map { .init($0) }, machine: machine.map { .init($0) },
                                                       thread: .init(thread))
        switch try await v1.client.startCall(path: .init(workspace_id: ws), body: .json(body)) {
        case .ok(let ok): return try read(try ok.body.json.call, try ok.body.json.linked)
        case .undocumented(409, let payload):
            // one live call a thread: that one, as core has it now
            if let live = try? await list(thread: thread, live: true).first { throw CallAlreadyLive(call: live) }
            throw await BoardV1.Failure(409, payload)
        case .undocumented(let status, let payload): throw await BoardV1.Failure(status, payload)
        }
    }

    func join(_ call: String) async throws -> CallState {
        switch try await v1.client.joinCall(path: .init(workspace_id: try await ws(), call_id: call), body: .json(.init(call: .init(call)))) {
        case .ok(let ok): return try read(try ok.body.json.call, try ok.body.json.linked)
        case .undocumented(let status, let payload): throw await BoardV1.Failure(status, payload)
        }
    }

    func leave(_ call: String) async throws -> CallState {
        switch try await v1.client.leaveCall(path: .init(workspace_id: try await ws(), call_id: call), body: .json(.init(call: .init(call)))) {
        case .ok(let ok): return try read(try ok.body.json.call, try ok.body.json.linked)
        case .undocumented(let status, let payload): throw await BoardV1.Failure(status, payload)
        }
    }

    func update(_ call: String, member: String, muted: Bool?, hand: Bool?) async throws -> CallState {
        let body = Components.Schemas.UpdateCallMemberRequest(call: .init(call), hand: hand, member: .init(member), muted: muted)
        switch try await v1.client.updateCallMember(path: .init(workspace_id: try await ws(), call_id: call, member_id: member), body: .json(body)) {
        case .ok(let ok): return try read(try ok.body.json.call, try ok.body.json.linked)
        case .undocumented(let status, let payload): throw await BoardV1.Failure(status, payload)
        }
    }

    func invite(_ call: String, agents: [String], force: Bool) async throws -> CallState {
        let body = Components.Schemas.InviteCallRequest(agents: agents.map { .init($0) }, call: .init(call), force: force ? true : nil)
        switch try await v1.client.inviteCall(path: .init(workspace_id: try await ws(), call_id: call), body: .json(body)) {
        case .ok(let ok): return try read(try ok.body.json.call, try ok.body.json.linked)
        case .undocumented(let status, let payload): throw await BoardV1.Failure(status, payload)
        }
    }

    func show(_ call: String, blocks: [Components.Schemas.Block], text: String?) async throws -> Int {
        let body = Components.Schemas.ShowCallRequest(blocks: blocks, call: .init(call), text: text)
        switch try await v1.client.showCall(path: .init(workspace_id: try await ws(), call_id: call), body: .json(body)) {
        case .ok(let ok):
            guard let post = try BoardV1.number(ok.body.json.post?.id) else { throw BoardV1.unread("post") }
            return post
        case .undocumented(let status, let payload): throw await BoardV1.Failure(status, payload)
        }
    }

    func end(_ call: String) async throws -> CallState {
        switch try await v1.client.endCall(path: .init(workspace_id: try await ws(), call_id: call), body: .json(.init(call: .init(call)))) {
        case .ok(let ok): return try read(try ok.body.json.call, try ok.body.json.linked)
        case .undocumented(let status, let payload): throw await BoardV1.Failure(status, payload)
        }
    }

    func get(_ call: String) async throws -> CallState {
        switch try await v1.client.getCall(path: .init(workspace_id: try await ws(), call_id: call)) {
        case .ok(let ok): return try read(try ok.body.json.call, try ok.body.json.linked)
        case .undocumented(let status, let payload): throw await BoardV1.Failure(status, payload)
        }
    }

    func list(thread: Int?, live: Bool?) async throws -> [CallState] {
        let query = Operations.ListCalls.Input.Query(thread: thread.map { "thr_\($0)" }, live: live)
        switch try await v1.client.listCalls(path: .init(workspace_id: try await ws()), query: query) {
        case .ok(let ok):
            let linked = Linked(try ok.body.json.linked)
            return (try ok.body.json.calls ?? []).compactMap { CallState($0, linked: linked) }
        case .undocumented(let status, let payload): throw await BoardV1.Failure(status, payload)
        }
    }
}
