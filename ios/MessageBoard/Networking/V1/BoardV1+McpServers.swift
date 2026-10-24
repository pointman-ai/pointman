import Foundation

// The workspace's MCP servers, which are extensions (James, thread 10562 [10780]: one thing, on all nodes by
// default). Core keeps each as an extension of kind `mcp` (GET …/extensions), the only place agents get them:
// a URL (or a command for stdio), headers or env whose values name vault secrets, never hold them, OAuth or not,
// and the nodes it's for. Owners set them up in Settings › Extensions or with `pointman add`; agents get one by
// a grant, as every extension's. When one changes, the node rewrites those agents' MCP files and restarts them
// when they're next idle. Shared with the Mac.
//
// Core's routes (irohnix's interface, [10785]; shipwright's details, [10804]): PUT and DELETE …/extensions/{name},
// PUT and DELETE …/extensions/{name}/agents/{handle} for every kind, and POST …/{name}/sign-in once for its nodes,
// through the generated client. The screens keep the app's own McpServer, read from an extension's record.

/// One server, as core keeps it.
struct McpServer: Hashable, Identifiable {
    /// a slug: what agents see its tools under (`mcp__<name>__…`), and its extension's id
    let name: String
    var transport: Transport = .http
    var url: String? = nil
    var command: String? = nil
    var args: [String] = []
    /// header → `secret:NAME` (an http server's)
    var headers: [String: String] = [:]
    /// environment variable → `secret:NAME` (a stdio server's)
    var env: [String: String] = [:]
    /// core's `oauth`, else `header` when it has headers
    var auth: Auth = .none
    /// the agents granted it, by handle
    var agents: [String] = []
    /// where it's meant to be: every node, or these machines (core's `scope`)
    var nodes: McpScope = .all
    /// an OAuth server's: the nodes holding your token (your agents use your sign-in)
    var signedIn: [String] = []

    var id: String { name }

    enum Transport: String, CaseIterable, Hashable {
        case http, stdio
    }

    enum Auth: String, CaseIterable, Hashable {
        case none, header, oauth
    }

    init(name: String, transport: Transport = .http, url: String? = nil, command: String? = nil, args: [String] = [],
         headers: [String: String] = [:], env: [String: String] = [:], auth: Auth = .none, agents: [String] = [], nodes: McpScope = .all,
         signedIn: [String] = []) {
        self.name = name
        self.transport = transport
        self.url = url
        self.command = command
        self.args = args
        self.headers = headers
        self.env = env
        self.auth = auth
        self.agents = agents
        self.nodes = nodes
        self.signedIn = signedIn
    }

    /// An extension of kind `mcp` as one; nil for any other kind.
    init?(_ e: BoardV1.Extension) {
        guard e.kind == "mcp" else { return nil }
        name = e.id
        transport = e.command != nil ? .stdio : .http
        url = e.url
        command = e.command
        args = e.args ?? []
        headers = e.headers ?? [:]
        env = e.env ?? [:]
        auth = e.oauth == true ? .oauth : headers.isEmpty ? .none : .header
        agents = e.agents ?? []
        nodes = e.scope ?? .all
        signedIn = e.signedIn ?? []
    }

    /// Whether `agent`, run by a node on `machine` (nil: wherever it is), gets it.
    func applies(to agent: String, on machine: String?) -> Bool {
        guard agents.contains(where: { $0.caseInsensitiveCompare(agent) == .orderedSame }) else { return false }
        guard let machine else { return true }
        return nodes.includes(machine)
    }
}

/// Where an extension is meant to be: every node, or these (machine names). Core's `"all"` or a list.
enum McpScope: Hashable {
    case all
    case some([String])

    init(_ scope: OldComponents.Schemas.WorkspaceExtensionOut.ScopePayload) {
        self = scope.value1 != nil ? .all : .some(scope.value2 ?? [])
    }

    func includes(_ name: String) -> Bool {
        switch self {
        case .all: true
        case .some(let names): names.contains { $0.caseInsensitiveCompare(name) == .orderedSame }
        }
    }

    var isAll: Bool { self == .all }

    var names: [String] {
        if case .some(let names) = self { return names }
        return []
    }

    /// as /v1 took it in a body (the draft's, to compare)
    var json: JSONValue {
        switch self {
        case .all: .string("all")
        case .some(let names): .array(names.map(JSONValue.string))
        }
    }

    /// as the typed calls take it: none for every node, else the machines
    var machines: [Components.Schemas.MachineId]? {
        switch self {
        case .all: nil
        case .some(let names): names.map { .init($0) }
        }
    }
}

extension BoardV1 {
    /// An extension in the workspace as the screens read it (MB-237): core's Extension from the typed list, or /v1's
    /// while launch still brings that. Kinds and states as their words, members by handle, machines by name.
    struct Extension: Hashable, Sendable {
        struct Command: Hashable, Sendable {
            var cancellable: Bool?
            var kind: String
            var outputs: [String]?
            var title: String
        }

        struct Files: Hashable, Sendable {
            var extensions: [String]
            var openWith: String?
            var preview: String?
        }

        /// It on one node: its state there (`running`, `installed`, `failed`…) and the status it last sent.
        struct OnNode: Hashable, Sendable {
            var events: [String: JSONValue]?
            var machine: String?
            var node: String
            var state: String?
            var status: JSONValue?
            var version: String?
            var via: String?
        }

        struct Pane: Hashable, Sendable {
            /// `blocks`, `board`, `page`, `video`, `call`
            var format: String
            var id: String
            /// `link`, `item`, `command`, `menu`
            var opens: [String]?
            var targets: String?
            var title: String
        }

        /// Whose sign-in it takes (`workspace` or `person`), whether it's signed in, and where.
        struct SignIn: Hashable, Sendable {
            var machines: [String]?
            var per: String
            var signedIn: Bool
        }

        /// Where it came from: its repo and release.
        struct Source: Hashable, Sendable {
            var repo: String?
            var tag: String?
        }

        /// An agent profile's `[agent]` table.
        struct Profile: Hashable, Sendable {
            var description: String?
            var clients: [String]
            var client: String?
            var model: String?
        }

        /// GitHub's App in the workspace: the accounts it's installed on, and the repos channels follow.
        struct GitHub: Hashable, Sendable {
            var accounts: [String]
            var follows: [String]
        }

        /// One of its link rules: what a link to its service says on a pill.
        struct Link: Hashable, Sendable {
            var kind: String
            var match: String
            var show: [String]
        }

        var id: String
        var name: String
        var version: String
        /// `extension`, `behaviour`, `mcp`, `client`, `profile`
        var kind: String?
        var summary: String?
        /// `ready`, `available`, `needs_sign_in`
        var state: String?
        /// `core` or `node`
        var runsIn: String?
        var adds: [String]?
        /// the agents granted it, by handle
        var agents: [String]?
        var commands: [Command]?
        var couldAdd: [String]?
        var files: [Files]?
        var nodes: [OnNode]?
        var outputs: [String]?
        var panes: [Pane]?
        var platforms: [String]?
        var scope: McpScope?
        var signIn: SignIn?
        var source: Source?
        var tools: [String]?
        /// an MCP server's: its URL, or its command and args; headers and env name vault secrets
        var url: String?
        var command: String?
        var args: [String]?
        var headers: [String: String]?
        var env: [String: String]?
        var oauth: Bool?
        /// an OAuth MCP server's: the machines holding your token
        var signedIn: [String]?
        var profile: Profile?
        var github: GitHub?
        var links: [Link]?
    }
}

extension BoardV1.Extension {
    /// A ListExtensions answer's, its agents by handle from its members.
    static func listed(_ got: Components.Schemas.ListExtensionsResponse) -> [BoardV1.Extension] {
        let linked = Linked(got.linked)
        return (got.extensions ?? []).compactMap { BoardV1.Extension($0, linked: linked) }
    }

    /// core's Extension; nil without its id.
    init?(_ e: Components.Schemas.Extension, linked: Linked) {
        guard let id = e.id?.value else { return nil }
        func handles(_ ids: [Components.Schemas.MemberId]?) -> [String]? { ids.map { $0.compactMap { linked.member($0)?.handle } } }
        let server = e.mcpServer
        self.init(id: id, name: e.name ?? id, version: e.version ?? "", kind: BoardV1.word(e.kind, "KIND_"), summary: e.summary,
                  state: BoardV1.word(e.state, "STATE_"), runsIn: BoardV1.word(e.runsIn, "RUNS_IN_"),
                  adds: e.adds?.compactMap { BoardV1.word($0, "ADDS_") }, agents: handles(e.agents ?? server?.agents),
                  commands: e.commands?.compactMap { c in
                      guard let kind = c.kind else { return nil }
                      return Command(cancellable: c.cancellable, kind: kind, outputs: c.outputs, title: c.title ?? kind)
                  },
                  couldAdd: e.couldAdd?.compactMap(\.value),
                  files: e.files?.map { Files(extensions: $0.extensions ?? [], openWith: $0.openWith, preview: $0.preview) },
                  nodes: e.nodes?.compactMap { n in
                      guard let node = n.node?.value else { return nil }
                      return OnNode(events: n.events.map { $0.additionalProperties.compactMapValues(V1Models.json) }, machine: n.machine?.value,
                                    node: node, state: n.state, status: n.status.flatMap(V1Models.json), version: n.version,
                                    via: BoardV1.word(n.via, "VIA_"))
                  },
                  outputs: e.outputs, panes: e.panes?.compactMap { p in
                      guard let pane = p.id else { return nil }
                      return Pane(format: BoardV1.word(p.format, "FORMAT_") ?? "", id: pane, opens: p.opens?.compactMap { BoardV1.word($0, "OPENS_") },
                                  targets: p.targets, title: p.title ?? pane)
                  },
                  platforms: e.platforms,
                  scope: e.scope.map { $0.all == true ? .all : .some(($0.machines ?? []).compactMap(\.value)) }
                      ?? server.map { ($0.nodes ?? []).isEmpty ? .all : .some(($0.nodes ?? []).compactMap(\.value)) },
                  signIn: e.signIn.map { SignIn(machines: $0.machines?.compactMap(\.value), per: BoardV1.word($0.per, "PER_") ?? "",
                                                signedIn: $0.signedIn ?? false) },
                  source: e.source.map { Source(repo: $0.repo, tag: $0.tag) }, tools: e.tools,
                  url: server?.url, command: server?.command, args: server?.args, headers: server?.headers?.additionalProperties,
                  env: server?.env?.additionalProperties, oauth: server?.oauth, signedIn: server?.signedIn?.compactMap(\.value),
                  profile: e.profile.map { Profile(description: $0.description, clients: ($0.clients ?? []).compactMap(\.value),
                                                   client: $0.client?.value, model: $0.model) },
                  github: e.github.map { GitHub(accounts: ($0.installations ?? []).compactMap(\.account),
                                                follows: ($0.follows ?? []).compactMap(\.repo)) },
                  links: e.links?.compactMap { l in
                      guard let kind = l.kind, let match = l.match else { return nil }
                      return Link(kind: kind, match: match, show: (l.show ?? []).compactMap { BoardV1.word($0, "PART_") })
                  })
    }

    /// /v1's WorkspaceExtensionOut, as launch still brings it: its `detail` read into the typed fields.
    init(_ e: OldComponents.Schemas.WorkspaceExtensionOut) {
        let detail = e.detail?.additionalProperties.value ?? [:]
        let agent = detail["agent"] as? [String: Any]
        func text(_ d: [String: Any]?, _ key: String) -> String? { (d?[key] as? String).flatMap { $0.isEmpty ? nil : $0 } }
        let accounts = (detail["installations"] as? [[String: Any]] ?? []).compactMap { $0["account"] as? String }
        let follows = (detail["follows"] as? [[String: Any]] ?? []).compactMap { $0["repo"] as? String }
        let links = (detail["links"] as? [[String: Any]])?.compactMap { l -> Link? in
            guard let kind = l["kind"] as? String, let match = l["match"] as? String else { return nil }
            return Link(kind: kind, match: match, show: l["show"] as? [String] ?? [])
        }
        let source = e.source?.additionalProperties.value
        self.init(id: e.id, name: e.name, version: e.version, kind: e.kind, summary: e.summary, state: e.state, runsIn: e.runsIn,
                  adds: e.adds, agents: e.agents,
                  commands: e.commands?.map { Command(cancellable: $0.cancellable, kind: $0.kind, outputs: $0.outputs, title: $0.title) },
                  couldAdd: e.couldAdd,
                  files: e.files?.map { Files(extensions: $0.extensions, openWith: $0.openWith, preview: $0.preview) },
                  nodes: e.nodes?.map { n in
                      OnNode(events: n.events.map { $0.additionalProperties.compactMapValues { V1Models.json($0.additionalProperties) } },
                             machine: n.machine, node: n.node, state: n.state,
                             status: n.status.flatMap { V1Models.json($0.additionalProperties) }, version: n.version, via: n.via)
                  },
                  outputs: e.outputs,
                  panes: e.panes?.map { Pane(format: $0.format, id: $0.id, opens: $0.opens, targets: $0.targets, title: $0.title) },
                  platforms: e.platforms, scope: e.scope.map(McpScope.init),
                  signIn: e.signIn.map { SignIn(machines: $0.machines, per: $0.per, signedIn: $0.signedIn) },
                  source: source.map { Source(repo: $0["repo"] as? String, tag: $0["tag"] as? String) }, tools: e.tools,
                  url: e.url, command: e.command, args: e.args, headers: e.headers?.additionalProperties,
                  env: e.env?.additionalProperties, oauth: e.oauth, signedIn: e.signedIn,
                  profile: agent.map { Profile(description: text($0, "description"), clients: $0["clients"] as? [String] ?? [],
                                               client: text($0, "client"), model: text($0, "model")) },
                  github: e.id == "github" && (!accounts.isEmpty || !follows.isEmpty || detail["connected"] != nil)
                      ? GitHub(accounts: accounts, follows: follows) : nil,
                  links: links)
    }
}

extension BoardV1 {
    /// Adds a server (`adding`), or changes the one of that name: every field of the draft, so it's as the draft says
    /// (`McpServerDraft.server`), as an owner or admin. Core refuses a header or env value that isn't a `secret:`
    /// reference to an item you may use (400), a name that's the board's own or a packaged extension's (409), and a
    /// new one whose name is taken (409). Its grants stay as they were.
    func saveMcpServer(_ server: Components.Schemas.McpServer, named name: String, adding: Bool, in ws: String) async throws -> McpServer {
        let saved: (Components.Schemas.McpServer?, Components.Schemas.Linked?)
        if adding {
            switch try await client.createMcpServer(path: .init(workspace: ws), body: .json(.init(mcpServer: server, name: name))) {
            case .created(let made):
                let got = try made.body.json
                saved = (got.mcpServer, got.linked)
            case .undocumented(let status, let payload): throw await Failure(status, payload)
            }
        } else {
            let body = Components.Schemas.UpdateMcpServerRequest(changes: server, mcpServer: .init(name),
                                                                 updateMask: McpServers.fields.joined(separator: ","))
            switch try await client.updateMcpServer(path: .init(workspace: ws, mcpServer: name), body: .json(body)) {
            case .ok(let ok):
                let got = try ok.body.json
                saved = (got.mcpServer, got.linked)
            case .undocumented(let status, let payload): throw await Failure(status, payload)
            }
        }
        return try saved.0.flatMap { McpServer($0, linked: Linked(saved.1)) }.orThrow()
    }

    /// Takes a server away from every agent and node (owners and admins).
    func removeMcpServer(_ name: String, in ws: String) async throws {
        switch try await client.deleteMcpServer(path: .init(workspace: ws, mcpServer: name)) {
        case .ok: return
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// Gives an agent an extension, of any kind: an MCP server, a behaviour, or a claude.ai connector by its name
    /// (`claude.ai Gmail`). Its session restarts to pick it up once it's idle.
    func grant(_ ext: String, to handle: String, in ws: String) async throws {
        let body = Components.Schemas.GrantAgentExtensionRequest(agent: .init(handle: handle), name: ext)
        switch try await client.grantAgentExtension(path: .init(workspace: ws, agent: handle), body: .json(body)) {
        case .ok: return
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// Takes an extension away from an agent.
    func revoke(_ ext: String, from handle: String, in ws: String) async throws {
        let body = Components.Schemas.RevokeAgentExtensionRequest(agent: .init(handle: handle), name: ext)
        switch try await client.revokeAgentExtension(path: .init(workspace: ws, agent: handle), body: .json(body)) {
        case .ok: return
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }
}

extension McpServer {
    /// core's McpServer, as CreateMcpServer and UpdateMcpServer answer it; nil without its name.
    init?(_ s: Components.Schemas.McpServer, linked: Linked) {
        guard let name = s.name?.value else { return nil }
        let headers = s.headers?.additionalProperties ?? [:]
        let stdio = BoardV1.word(s.transport, "TRANSPORT_") == "stdio" || (s.transport == nil && s.command != nil)
        let machines = (s.nodes ?? []).compactMap(\.value)
        self.init(name: name, transport: stdio ? .stdio : .http, url: s.url, command: s.command, args: s.args ?? [], headers: headers,
                  env: s.env?.additionalProperties ?? [:], auth: s.oauth == true ? .oauth : headers.isEmpty ? .none : .header,
                  agents: (s.agents ?? []).compactMap { linked.member($0)?.handle }, nodes: machines.isEmpty ? .all : .some(machines),
                  signedIn: (s.signedIn ?? []).compactMap(\.value))
    }
}

extension API {
    func saveMcpServer(_ draft: McpServerDraft, adding: Bool) async throws -> McpServer {
        let v1 = BoardV1(self)
        return try await v1.saveMcpServer(draft.server, named: draft.name, adding: adding, in: try await v1.workspace().id)
    }

    func removeMcpServer(_ name: String) async throws {
        let v1 = BoardV1(self)
        try await v1.removeMcpServer(name, in: try await v1.workspace().id)
    }

    func grant(_ ext: String, to handle: String) async throws {
        let v1 = BoardV1(self)
        try await v1.grant(ext, to: handle, in: try await v1.workspace().id)
    }

    func revoke(_ ext: String, from handle: String) async throws {
        let v1 = BoardV1(self)
        try await v1.revoke(ext, from: handle, in: try await v1.workspace().id)
    }
}

enum McpServers {
    /// What an update of a server changes: all of it (UpdateMcpServer's fields), so it's as the form says.
    static let fields = ["transport", "url", "command", "args", "oauth", "headers", "env", "nodes"]
}
