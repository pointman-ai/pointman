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
        headers = e.headers?.additionalProperties ?? [:]
        env = e.env?.additionalProperties ?? [:]
        auth = e.oauth == true ? .oauth : headers.isEmpty ? .none : .header
        agents = e.agents ?? []
        nodes = e.scope.map(McpScope.init) ?? .all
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

    init(_ scope: Components.Schemas.WorkspaceExtensionOut.ScopePayload) {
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

    /// as core takes it in a body
    var json: JSONValue {
        switch self {
        case .all: .string("all")
        case .some(let names): .array(names.map(JSONValue.string))
        }
    }
}

extension BoardV1 {
    /// Adds a server, or replaces the one of that name (`McpServerDraft.body`), as an owner or admin. Core
    /// refuses a header or env value that isn't a `secret:` reference to an item you may use (400), and a name
    /// that's the board's own or a packaged extension's (409). Its grants stay as they were.
    func putMcpServer(_ name: String, _ body: [String: JSONValue], in ws: String) async throws -> Extension {
        let input = try McpServers.generated(Components.Schemas.McpExtensionIn.self, from: body)
        switch try await client.putMcpServer(path: .init(name: name, ws: ws), body: .json(input)) {
        case .ok(let ok): return try ok.body.json
        case .unprocessableContent: throw Failure.invalid("Core couldn't take that server.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// Takes a server away from every agent and node (owners and admins): 204. (An extension from its own repo
    /// leaves the catalogue, 200.)
    func removeExtension(_ id: String, in ws: String) async throws {
        switch try await client.removeExtension(path: .init(ext: id, ws: ws)) {
        case .noContent, .ok: return
        case .unprocessableContent: throw Failure.invalid("That isn't an extension's name.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// Gives an agent an extension, of any kind: an MCP server, a behaviour, or a claude.ai connector by its name
    /// (`claude.ai Gmail`). Its session restarts to pick it up once it's idle.
    func grant(_ ext: String, to handle: String, in ws: String) async throws {
        switch try await client.grantExtension(path: .init(name: ext, handle: handle, ws: ws)) {
        case .noContent: return
        case .unprocessableContent: throw Failure.invalid("Core couldn't take that agent.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// Takes an extension away from an agent.
    func revoke(_ ext: String, from handle: String, in ws: String) async throws {
        switch try await client.revokeExtension(path: .init(name: ext, handle: handle, ws: ws)) {
        case .noContent: return
        case .unprocessableContent: throw Failure.invalid("Core couldn't take that agent.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }
}

extension API {
    func putMcpServer(_ name: String, _ body: [String: JSONValue]) async throws -> BoardV1.Extension {
        let v1 = BoardV1(self)
        return try await v1.putMcpServer(name, body, in: try await v1.workspace().id)
    }

    func removeExtension(_ id: String) async throws {
        let v1 = BoardV1(self)
        try await v1.removeExtension(id, in: try await v1.workspace().id)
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
    /// A body in core's shape as the generated type, through its own Codable (its union of "all" or a list
    /// included).
    static func generated<T: Decodable>(_ type: T.Type, from body: [String: JSONValue]) throws -> T {
        try JSONDecoder().decode(T.self, from: JSONEncoder().encode(body))
    }
}
