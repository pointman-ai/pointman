import Foundation

// Settings › MCP servers' form (thread 10562): a server as it's being added or changed, what's wrong with it
// yet, and what goes to core: the whole server for an Add, only what changed for an Edit (core replaces each
// field it's given whole). A header's or a variable's value is always a vault secret, by name, never typed here.

struct McpServerDraft: Equatable {
    var name = ""
    var transport: McpServer.Transport = .http
    var url = ""
    var command = ""
    /// the command's arguments as typed: spaces between, quotes around one with a space in it
    var args = ""
    var auth: McpServer.Auth = .none
    /// an http server's headers (auth `header`), or a stdio server's environment: each a name and its secret
    var secrets: [Secret] = []
    var allAgents = true
    var agents: [String] = []
    var allNodes = true
    var nodes: [String] = []

    struct Secret: Identifiable, Equatable {
        var id = UUID()
        /// the header (`Authorization`) or variable (`LINEAR_API_KEY`)
        var key: String
        /// the vault item its value comes from ("" until one is picked)
        var secret: String
    }

    init() {}

    init(_ s: McpServer) {
        name = s.name
        transport = s.transport
        url = s.url ?? ""
        command = s.command ?? ""
        args = Self.joined(s.args)
        auth = s.auth
        let refs = s.transport == .stdio ? s.env : s.headers
        secrets = refs.sorted { $0.key < $1.key }.map { Secret(key: $0.key, secret: Self.secretName($0.value)) }
        allAgents = s.agents.isAll
        agents = s.agents.names
        allNodes = s.nodes.isAll
        nodes = s.nodes.names
    }

    /// A new header, as most servers want it.
    static func header() -> Secret { Secret(key: "Authorization", secret: "") }

    /// A new secret's name for a row: a variable's own (`LINEAR_API_KEY`), else the server's and the header's,
    /// `LINEAR_TOKEN` for an Authorization header, `LINEAR_X_API_KEY` for X-API-Key.
    static func suggestedSecret(server: String, key: String, stdio: Bool) -> String {
        func upper(_ s: String) -> String {
            s.uppercased().map { $0.isLetter || $0.isNumber ? String($0) : "_" }.joined()
        }
        if stdio, !key.isEmpty { return upper(key) }
        let base = server.isEmpty ? "MCP" : upper(server)
        return key.isEmpty || key.caseInsensitiveCompare("Authorization") == .orderedSame ? base + "_TOKEN" : base + "_" + upper(key)
    }

    /// The vault item a reference names: `secret:LINEAR_KEY` → `LINEAR_KEY`.
    static func secretName(_ value: String) -> String {
        value.hasPrefix("secret:") ? String(value.dropFirst("secret:".count)) : value
    }

    /// Whether the secrets go in headers (an http server signed in with one) or the environment (stdio).
    var usesSecrets: Bool { transport == .stdio || auth == .header }

    // MARK: what's wrong

    /// The board's own servers' names (core refuses them, 409), as `pointman mcp-servers import` skips them.
    static func reserved(_ name: String) -> Bool { name == "pointman" || name == "message-board" || name.hasPrefix("pointman-") }

    static func validName(_ name: String) -> Bool { name.wholeMatch(of: /[a-z0-9][a-z0-9_-]{0,31}/) != nil }

    var nameProblem: String? {
        if name.isEmpty { return nil }
        if !Self.validName(name) { return "A name is up to 32 lowercase letters, digits, - and _, starting with a letter or digit." }
        if Self.reserved(name) { return "That name is the board's own." }
        return nil
    }

    var urlProblem: String? {
        guard transport == .http, !url.isEmpty else { return nil }
        guard let u = URL(string: url.trimmingCharacters(in: .whitespaces)), ["http", "https"].contains(u.scheme?.lowercased() ?? ""),
              u.host() != nil else { return "A URL starts with https:// (or http://)." }
        return nil
    }

    func keyProblem(_ s: Secret) -> String? {
        guard !s.key.isEmpty else { return nil }
        if transport == .stdio {
            return s.key.wholeMatch(of: /[A-Za-z_][A-Za-z0-9_]*/) == nil ? "A variable's name is letters, digits and _." : nil
        }
        return s.key.wholeMatch(of: /[A-Za-z0-9!#$%&'*+.^_`|~-]+/) == nil ? "A header's name has no spaces or colons." : nil
    }

    /// The first thing that stops it being saved, in words, or nil when it can be.
    var problem: String? {
        if name.isEmpty { return "Give it a name." }
        if let nameProblem { return nameProblem }
        switch transport {
        case .http:
            if url.trimmingCharacters(in: .whitespaces).isEmpty { return "Give it the server's URL." }
            if let urlProblem { return urlProblem }
        case .stdio:
            if command.trimmingCharacters(in: .whitespaces).isEmpty { return "Give it the command that starts it." }
        }
        guard usesSecrets else { return nil }
        if transport == .http && secrets.isEmpty { return "Add the header it signs in with." }
        for s in secrets {
            if s.key.isEmpty { return transport == .http ? "Name each header." : "Name each variable." }
            if let p = keyProblem(s) { return p }
            if s.secret.isEmpty { return "Pick the secret for \(s.key)." }
        }
        let keys = secrets.map { $0.key.lowercased() }
        if Set(keys).count != keys.count { return transport == .http ? "A header is there twice." : "A variable is there twice." }
        return nil
    }

    // MARK: what goes to core

    /// The server as core takes it, every field: an Add's body, and what an Edit compares.
    var body: [String: JSONValue] {
        let refs = JSONValue.object(Dictionary((usesSecrets ? secrets : []).map {
            ($0.key.trimmingCharacters(in: .whitespaces), JSONValue.string("secret:\($0.secret)"))
        }, uniquingKeysWith: { first, _ in first }))
        var b: [String: JSONValue] = [
            "name": .string(name),
            "transport": .string(transport.rawValue),
            "agents": (allAgents ? McpScope.all : .some(agents)).json,
            "nodes": (allNodes ? McpScope.all : .some(nodes)).json,
        ]
        switch transport {
        case .http:
            b["url"] = .string(url.trimmingCharacters(in: .whitespaces))
            b["auth"] = .string(auth.rawValue)
            b["headers"] = refs
        case .stdio:
            b["command"] = .string(command.trimmingCharacters(in: .whitespaces))
            b["args"] = .array(Self.split(args).map(JSONValue.string))
            b["auth"] = .string(McpServer.Auth.none.rawValue)
            b["env"] = refs
        }
        return b
    }

    /// An Edit's body: each field that's different from `old` (core replaces it whole); nil when nothing changed.
    /// A server moved to the other transport drops what the old one used in core (mcpcore, thread 10562).
    func changes(from old: McpServer) -> [String: JSONValue]? {
        let was = McpServerDraft(old).body
        var now = body
        now["name"] = nil
        var out: [String: JSONValue] = [:]
        for (k, v) in now where was[k] != v { out[k] = v }
        return out.isEmpty ? nil : out
    }

    // MARK: arguments

    /// Typed arguments, split as a shell would: spaces between them, quotes ('…' or "…") around one with spaces.
    static func split(_ text: String) -> [String] {
        var out: [String] = []
        var word = ""
        var quote: Character?
        var inWord = false
        for ch in text {
            if let q = quote {
                if ch == q { quote = nil } else { word.append(ch) }
            } else if ch == "\"" || ch == "'" {
                quote = ch
                inWord = true
            } else if ch.isWhitespace {
                if inWord { out.append(word); word = ""; inWord = false }
            } else {
                word.append(ch)
                inWord = true
            }
        }
        if inWord { out.append(word) }
        return out
    }

    /// Arguments back as they'd be typed: one with a space or a quote in it, quoted.
    static func joined(_ args: [String]) -> String {
        args.map { a in
            guard a.isEmpty || a.contains(where: { $0.isWhitespace || $0 == "\"" || $0 == "'" }) else { return a }
            return a.contains("\"") ? "'\(a)'" : "\"\(a)\""
        }.joined(separator: " ")
    }
}

/// A server in words, for its row and each agent's page.
enum McpText {
    /// Where it points: the URL without its scheme, or the command and its arguments.
    static func target(_ s: McpServer) -> String {
        switch s.transport {
        case .http:
            let url = s.url ?? ""
            return url.replacing(/^https?:\/\//, with: "")
        case .stdio:
            return ([s.command ?? ""] + s.args).joined(separator: " ")
        }
    }

    /// "Every agent", "@loupe and @cairn", "No agents yet".
    static func agents(_ scope: McpScope) -> String {
        switch scope {
        case .all: return "Every agent"
        case .some(let names): return names.isEmpty ? "No agents yet" : list(names.map { "@" + $0 })
        }
    }

    /// "Every machine", "mac-m4 and nixos", "No machine yet".
    static func nodes(_ scope: McpScope) -> String {
        switch scope {
        case .all: return "Every machine"
        case .some(let names): return names.isEmpty ? "No machine yet" : list(names)
        }
    }

    /// How it signs in: "No sign-in", "Authorization from LINEAR_KEY", "OAuth: signed in on mac-m4".
    static func auth(_ s: McpServer) -> String {
        switch s.auth {
        case .none:
            let env = s.env.sorted { $0.key < $1.key }.map { "\($0.key) from \(McpServerDraft.secretName($0.value))" }
            return env.isEmpty ? "No sign-in" : list(env)
        case .header:
            return list(s.headers.sorted { $0.key < $1.key }.map { "\($0.key) from \(McpServerDraft.secretName($0.value))" })
        case .oauth:
            let on = signedInOn(s), off = needsSignIn(s)
            if s.signedIn.isEmpty { return "Signs in with OAuth" }
            if off.isEmpty { return "Signed in on " + list(on) }
            return on.isEmpty ? "Needs you to sign in" : "Signed in on \(list(on)), not \(list(off))"
        }
    }

    static func signedInOn(_ s: McpServer) -> [String] { s.signedIn.filter(\.value).map(\.key).sorted() }

    /// The machines an OAuth server runs on where you haven't signed in yet.
    static func needsSignIn(_ s: McpServer) -> [String] {
        guard s.auth == .oauth else { return [] }
        return s.signedIn.filter { !$0.value }.map(\.key).sorted()
    }

    /// Where a machine's node doesn't give it to its agents, from node health's `mcp-server/<name>` parts (mcpnode,
    /// thread 10562 [10612]): `stopped`, a stdio server where the machine doesn't run them (someone chose that);
    /// `failing`, a secret not there yet or won't open. Each with its `why`, a sentence for people.
    static func notRunning(_ s: McpServer, health: [BoardV1.NodeHealth]) -> [(text: String, failing: Bool)] {
        health.compactMap { m in
            guard let p = m.parts.first(where: { $0.id == "mcp-server/\(s.name)" }), let state = p.state, state != "ok" else { return nil }
            let why = p.why ?? (state == "stopped" ? "off there" : state)
            return ("\(state == "failing" ? "Failing" : "Not") on \(m.machine): \(why)", state == "failing")
        }
    }

    /// The servers an agent gets, by name: those for every agent or naming it, on its machine's node.
    static func servers(for agent: String, on machine: String?, in all: [McpServer]) -> [McpServer] {
        all.filter { $0.applies(to: agent, on: machine) }
    }

    static func list(_ items: [String]) -> String {
        items.count < 2 ? items.joined() : items.dropLast().joined(separator: ", ") + " and " + items.last!
    }
}
