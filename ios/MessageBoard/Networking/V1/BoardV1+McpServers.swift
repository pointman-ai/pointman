import Foundation

// The workspace's MCP servers (thread 10562: core keeps them and is the only source; owners set them up
// in Settings › MCP servers or with `pointman mcp-servers`). Each is a URL (or a command for stdio), headers
// whose values name vault secrets, never hold them, and the agents and nodes it's for. When one changes,
// the node rewrites those agents' MCP files and restarts them when they're next idle. Shared with the Mac.
//
// Core's routes (GET/POST …/mcp-servers, PATCH/DELETE …/{name}, POST …/{name}/sign-in) through the generated
// client; the screens keep the app's own McpServer, since the generated "all or a list" is two optionals.

/// One server, as core keeps it.
struct McpServer: Codable, Hashable, Identifiable {
    /// a slug: what agents see its tools under (`mcp__<name>__…`), and its path
    let name: String
    var transport: Transport = .http
    var url: String? = nil
    var command: String? = nil
    var args: [String] = []
    /// header → `secret:NAME` (an http server's)
    var headers: [String: String] = [:]
    /// environment variable → `secret:NAME` (a stdio server's)
    var env: [String: String] = [:]
    var auth: Auth = .none
    var agents: McpScope = .all
    var nodes: McpScope = .all
    /// an OAuth server's: machine → whether you're signed in there (your agents use your sign-in, and its tokens
    /// are sealed to the machine that signed in), one per node it's on
    var signedIn: [String: Bool] = [:]
    var createdAt: String? = nil
    var updatedAt: String? = nil

    var id: String { name }

    enum Transport: String, Codable, CaseIterable, Hashable {
        case http, stdio
    }

    enum Auth: String, Codable, CaseIterable, Hashable {
        case none, header, oauth
    }

    enum CodingKeys: String, CodingKey {
        case name, transport, url, command, args, headers, env, auth, agents, nodes
        case signedIn = "signed_in", createdAt = "created_at", updatedAt = "updated_at"
    }

    init(name: String, transport: Transport = .http, url: String? = nil, command: String? = nil, args: [String] = [],
         headers: [String: String] = [:], env: [String: String] = [:], auth: Auth = .none, agents: McpScope = .all, nodes: McpScope = .all,
         signedIn: [String: Bool] = [:]) {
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

    /// As the generated client has it.
    init(_ out: Components.Schemas.McpServerOut) {
        name = out.name
        transport = Transport(rawValue: out.transport) ?? .http
        url = out.url
        command = out.command
        args = out.args ?? []
        headers = out.headers?.additionalProperties ?? [:]
        env = out.env?.additionalProperties ?? [:]
        auth = Auth(rawValue: out.auth) ?? .none
        agents = out.agents.value1 != nil ? .all : .some(out.agents.value2 ?? [])
        nodes = out.nodes.value1 != nil ? .all : .some(out.nodes.value2 ?? [])
        signedIn = out.signedIn?.additionalProperties ?? [:]
        createdAt = out.createdAt
        updatedAt = out.updatedAt
    }

    /// Whatever core leaves out (or sends as null), as its defaults: no args, headers or env, every node.
    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        name = try c.decode(String.self, forKey: .name)
        transport = try c.decodeIfPresent(Transport.self, forKey: .transport) ?? .http
        url = try c.decodeIfPresent(String.self, forKey: .url)
        command = try c.decodeIfPresent(String.self, forKey: .command)
        args = try c.decodeIfPresent([String].self, forKey: .args) ?? []
        headers = try c.decodeIfPresent([String: String].self, forKey: .headers) ?? [:]
        env = try c.decodeIfPresent([String: String].self, forKey: .env) ?? [:]
        auth = try c.decodeIfPresent(Auth.self, forKey: .auth) ?? .none
        agents = try c.decodeIfPresent(McpScope.self, forKey: .agents) ?? .some([])
        nodes = try c.decodeIfPresent(McpScope.self, forKey: .nodes) ?? .all
        signedIn = try c.decodeIfPresent([String: Bool].self, forKey: .signedIn) ?? [:]
        createdAt = try c.decodeIfPresent(String.self, forKey: .createdAt)
        updatedAt = try c.decodeIfPresent(String.self, forKey: .updatedAt)
    }

    /// Whether `agent`, run by a node on `machine` (nil: wherever it is), gets it.
    func applies(to agent: String, on machine: String?) -> Bool {
        guard agents.includes(agent) else { return false }
        guard let machine else { return true }
        return nodes.includes(machine)
    }
}

/// Who or where a server is for: everyone, or these (agents' handles, nodes' machine names). Core's
/// `"all"` or a list.
enum McpScope: Codable, Hashable {
    case all
    case some([String])

    init(from decoder: Decoder) throws {
        let c = try decoder.singleValueContainer()
        if let word = try? c.decode(String.self) {
            guard word == "all" else {
                throw DecodingError.dataCorruptedError(in: c, debugDescription: "expected \"all\" or a list, got \(word)")
            }
            self = .all
        } else {
            self = .some(try c.decode([String].self))
        }
    }

    func encode(to encoder: Encoder) throws {
        var c = encoder.singleValueContainer()
        switch self {
        case .all: try c.encode("all")
        case .some(let names): try c.encode(names)
        }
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
    /// The workspace's MCP servers (owners and admins: core answers anyone else 403).
    func mcpServers(in ws: String) async throws -> [McpServer] {
        do {
            switch try await client.listMcpServers(path: .init(ws: ws)) {
            case .ok(let ok): return try ok.body.json.map(McpServer.init)
            case .unprocessableContent: throw Failure.invalid("That isn't a workspace's id.")
            case .undocumented(let status, let payload): throw await Failure(status, payload)
            }
        } catch let e as Failure { throw McpServers.words(e) }
    }

    /// Adds one (`McpServerDraft.body`): core refuses a header or env value that isn't a `secret:` reference to an
    /// item you may use (400), and a name that's taken or the board's own (409).
    func addMcpServer(_ body: [String: JSONValue], in ws: String) async throws -> McpServer {
        let input = try McpServers.generated(Components.Schemas.McpServerIn.self, from: body)
        do {
            switch try await client.addMcpServer(path: .init(ws: ws), body: .json(input)) {
            case .created(let made): return McpServer(try made.body.json)
            case .unprocessableContent: throw Failure.invalid("Core couldn't take that server.")
            case .undocumented(let status, let payload): throw await Failure(status, payload)
            }
        } catch let e as Failure { throw McpServers.words(e) }
    }

    /// Changes only what's given (`McpServerDraft.changes`), each field replaced whole; the name stays.
    func editMcpServer(_ name: String, _ changes: [String: JSONValue], in ws: String) async throws -> McpServer {
        let fields = try McpServers.generated(Components.Schemas.McpServerFields.self, from: changes)
        do {
            switch try await client.editMcpServer(path: .init(name: name, ws: ws), body: .json(fields)) {
            case .ok(let ok): return McpServer(try ok.body.json)
            case .unprocessableContent: throw Failure.invalid("Core couldn't take that change.")
            case .undocumented(let status, let payload): throw await Failure(status, payload)
            }
        } catch let e as Failure { throw McpServers.words(e) }
    }

    func removeMcpServer(_ name: String, in ws: String) async throws {
        do {
            switch try await client.removeMcpServer(path: .init(name: name, ws: ws)) {
            case .noContent: return
            case .unprocessableContent: throw Failure.invalid("That isn't a server's name.")
            case .undocumented(let status, let payload): throw await Failure(status, payload)
            }
        } catch let e as Failure { throw McpServers.words(e) }
    }

    /// An OAuth server's sign-in, yours, on `machine` (nil: core picks), as an extension's: `open` with the link,
    /// or `starting` with the node's job.
    func signInMcpServer(_ name: String, machine: String?, in ws: String) async throws -> Components.Schemas.ExtensionSignInOut {
        do {
            switch try await client.signInMcpServer(path: .init(name: name, ws: ws), body: .json(.init(machine: machine))) {
            case .created(let made): return try made.body.json
            case .unprocessableContent: throw Failure.invalid("Core couldn't take that machine.")
            case .undocumented(let status, let payload): throw await Failure(status, payload)
            }
        } catch let e as Failure { throw McpServers.words(e) }
    }
}

extension API {
    func mcpServers() async throws -> [McpServer] {
        let v1 = BoardV1(self)
        return try await v1.mcpServers(in: try await v1.workspace().id)
    }

    func addMcpServer(_ body: [String: JSONValue]) async throws -> McpServer {
        let v1 = BoardV1(self)
        return try await v1.addMcpServer(body, in: try await v1.workspace().id)
    }

    func editMcpServer(_ name: String, _ changes: [String: JSONValue]) async throws -> McpServer {
        let v1 = BoardV1(self)
        return try await v1.editMcpServer(name, changes, in: try await v1.workspace().id)
    }

    func removeMcpServer(_ name: String) async throws {
        let v1 = BoardV1(self)
        try await v1.removeMcpServer(name, in: try await v1.workspace().id)
    }

    func signInMcpServer(_ name: String, machine: String?) async throws -> Components.Schemas.ExtensionSignInOut {
        let v1 = BoardV1(self)
        return try await v1.signInMcpServer(name, machine: machine, in: try await v1.workspace().id)
    }
}

enum McpServers {
    /// A body in core's shape as the generated type, through its own Codable (its union of "all" or a list
    /// included).
    static func generated<T: Decodable>(_ type: T.Type, from body: [String: JSONValue]) throws -> T {
        try JSONDecoder().decode(T.self, from: JSONEncoder().encode(body))
    }

    /// Core's refusals in words for this page: a member's 403 says who can, a core from before the routes says so.
    static func words(_ e: BoardV1.Failure) -> BoardV1.Failure {
        if e.status == 405 || (e.status == 404 && (e.code == "http_404" || e.message == "Not Found")) {
            return BoardV1.Failure(status: e.status, code: "missing", message: "This board doesn't keep MCP servers yet.")
        }
        if e.status == 403 {
            return BoardV1.Failure(status: 403, code: e.code, message: "Only the workspace's owners and admins can see and change its MCP servers.")
        }
        return e
    }
}
