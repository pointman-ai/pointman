import Foundation

// Settings › Extensions' MCP server form (channel 10562): a server as it's being added or changed, what's wrong
// with it yet, and what goes to core: the whole server, an Add's and an Edit's alike (PUT …/extensions/{name}
// replaces it, its grants kept), then a grant for each agent picked and a revoke for each unpicked. A header's or
// a variable's value is always a vault secret, by name, never typed here.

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
    /// the agents it's for: granted each on its own (…/agents/{handle}), not in the server's body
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
        agents = s.agents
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

    /// The board's own servers' names (core refuses them, 409), as `pointman import-mcp` skips them.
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

    /// The server as core takes it (PUT …/extensions/{name}), every field: a URL, OAuth or its headers; or a
    /// command, its arguments and its environment; and where it's meant to be. Never its agents.
    var body: [String: JSONValue] {
        let refs = JSONValue.object(Dictionary((usesSecrets ? secrets : []).map {
            ($0.key.trimmingCharacters(in: .whitespaces), JSONValue.string("secret:\($0.secret)"))
        }, uniquingKeysWith: { first, _ in first }))
        var b: [String: JSONValue] = ["kind": .string("mcp"), "nodes": (allNodes ? McpScope.all : .some(nodes)).json]
        switch transport {
        case .http:
            b["url"] = .string(url.trimmingCharacters(in: .whitespaces))
            b["oauth"] = .bool(auth == .oauth)
            b["headers"] = refs
        case .stdio:
            b["command"] = .string(command.trimmingCharacters(in: .whitespaces))
            b["args"] = .array(Self.split(args).map(JSONValue.string))
            b["env"] = refs
        }
        return b
    }

    /// The server as core keeps it (CreateMcpServer's and UpdateMcpServer's): the other transport's fields empty, the
    /// secrets' references as headers (http) or env (stdio), and where it is: every node, or its machines (none of them:
    /// on no machine).
    var server: Components.Schemas.McpServer {
        let refs = Dictionary((usesSecrets ? secrets : []).map {
            ($0.key.trimmingCharacters(in: .whitespaces), "secret:\($0.secret)")
        }, uniquingKeysWith: { first, _ in first })
        var s = Components.Schemas.McpServer(scope: (allNodes ? McpScope.all : .some(nodes)).scope)
        switch transport {
        case .http:
            s.transport = BoardV1.enumValue("http", "TRANSPORT_")
            s.url = url.trimmingCharacters(in: .whitespaces)
            s.oauth = auth == .oauth
            s.headers = .init(additionalProperties: refs)
        case .stdio:
            s.transport = BoardV1.enumValue("stdio", "TRANSPORT_")
            s.command = command.trimmingCharacters(in: .whitespaces)
            s.args = Self.split(args)
            s.env = .init(additionalProperties: refs)
        }
        return s
    }

    /// Whether there's anything to save over `old`: the server, or who it's for.
    func differs(from old: McpServer) -> Bool {
        body != McpServerDraft(old).body || grants(from: old) != ([], [])
    }

    /// The agents to grant it and to take it from, by handle, against what `old` had (nil: a new one, which has none).
    func grants(from old: McpServer?) -> (add: [String], remove: [String]) {
        let had = Set(old?.agents ?? []), now = Set(agents)
        return (now.subtracting(had).sorted(), had.subtracting(now).sorted())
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
    /// ⌫ on a header's or variable's rows asks first, as Remove Server… does: its question, and the line under it.
    static func removeSecretTitle(key: String, http: Bool) -> String {
        let what = http ? "header" : "variable"
        let key = key.trimmingCharacters(in: .whitespacesAndNewlines)
        return key.isEmpty ? "Remove this \(what)?" : "Remove the \(what) \(key)?"
    }
    static let removeSecretWhy = "It comes off this server's form, and nothing changes until you save. Its secret stays in the vault."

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

    /// "@loupe and @cairn", "No agents yet".
    static func agents(_ handles: [String]) -> String {
        handles.isEmpty ? "No agents yet" : list(handles.sorted().map { "@" + $0 })
    }

    /// "Every machine", "mac-m4 and nixos", "No machine yet".
    static func nodes(_ scope: McpScope) -> String {
        switch scope {
        case .all: return "Every machine"
        case .some(let names): return names.isEmpty ? "No machine yet" : list(names)
        }
    }

    /// How it signs in: "No sign-in", "Authorization from LINEAR_KEY", "Signed in on mac-m4 and nixos".
    /// `machines`: the workspace's, for one that's on every node.
    static func auth(_ s: McpServer, machines: [String] = []) -> String {
        switch s.auth {
        case .none:
            let env = s.env.sorted { $0.key < $1.key }.map { "\($0.key) from \(McpServerDraft.secretName($0.value))" }
            return env.isEmpty ? "No sign-in" : list(env)
        case .header:
            return list(s.headers.sorted { $0.key < $1.key }.map { "\($0.key) from \(McpServerDraft.secretName($0.value))" })
        case .oauth:
            let on = s.signedIn.sorted(), off = notSignedIn(s, machines: machines)
            if on.isEmpty { return "Needs you to sign in" }
            return off.isEmpty ? "Signed in on " + list(on) : "Signed in on \(list(on)), not \(list(off))"
        }
    }

    /// The machines it's meant to be on (every one, for `all`).
    static func machines(_ s: McpServer, of all: [String]) -> [String] {
        s.nodes.isAll ? all : s.nodes.names
    }

    /// Where an OAuth server is meant to be that your token isn't sealed to yet.
    static func notSignedIn(_ s: McpServer, machines: [String]) -> [String] {
        guard s.auth == .oauth else { return [] }
        let have = Set(s.signedIn.map { $0.lowercased() })
        return Self.machines(s, of: machines).filter { !have.contains($0.lowercased()) }.sorted()
    }

    /// Whether to offer Sign In: an OAuth server you haven't signed in to, or one a machine it's for doesn't
    /// have your token on yet. Signing in again seals it to every node it's for.
    static func needsSignIn(_ s: McpServer, machines: [String]) -> Bool {
        s.auth == .oauth && (s.signedIn.isEmpty || !notSignedIn(s, machines: machines).isEmpty)
    }

    /// Where a machine's node doesn't give it to its agents, from node health's `mcp-server/<name>` parts (mcpnode,
    /// channel 10562 [10612]): `stopped`, turned off there; `failing`, a secret not there yet or won't open. Each with its `why`, a sentence for people.
    static func notRunning(_ s: McpServer, health: [BoardV1.NodeHealth]) -> [(text: String, failing: Bool, machine: String)] {
        health.compactMap { m in
            guard let p = m.parts.first(where: { $0.id == "mcp-server/\(s.name)" }), let state = p.state, state != "ok" else { return nil }
            let why = p.why ?? (state == "stopped" ? "off there" : state)
            return ("\(state == "failing" ? "Failing" : "Not") on \(MachineNames.shared.name(m.machine)): \(why)", state == "failing", m.machine)
        }
    }

    // MARK: what a row names, as links (MB-660)

    /// `auth` with each vault secret (by name, never a value) and machine opening it; the same words.
    static func authParts(_ s: McpServer, machines: [String] = []) -> [RefWords.Part] {
        func secrets(_ refs: [String: String]) -> [RefWords.Part] {
            var out: [RefWords.Part] = []
            let sorted = refs.sorted { $0.key < $1.key }
            for (i, r) in sorted.enumerated() {
                if i > 0 { out.append(.words(i == sorted.count - 1 ? " and " : ", ")) }
                let name = McpServerDraft.secretName(r.value)
                // a vault item by its name; anything else (never a value in a link) as the words alone
                let vault = r.value.hasPrefix("secret:") && !name.isEmpty
                out += [.words("\(r.key) from "), vault ? .ref(name, Ref.secret(name)) : .words(name)]
            }
            return out
        }
        switch s.auth {
        case .none:
            return s.env.isEmpty ? [.words("No sign-in")] : secrets(s.env)
        case .header:
            return secrets(s.headers)
        case .oauth:
            let on = s.signedIn.sorted(), off = notSignedIn(s, machines: machines)
            if on.isEmpty { return [.words("Needs you to sign in")] }
            let signed: [RefWords.Part] = [.words("Signed in on ")] + RefWords.list(on.map { ($0, Ref.machine($0)) })
            return off.isEmpty ? signed : signed + [.words(", not ")] + RefWords.list(off.map { ($0, Ref.machine($0)) })
        }
    }

    /// "@loupe and @cairn · mac-m4 and nixos", each agent and machine a link; the same words as `agents` and `nodes`.
    static func whoParts(_ s: McpServer) -> [RefWords.Part] {
        let agents: [RefWords.Part] = s.agents.isEmpty ? [.words("No agents yet")]
            : RefWords.list(s.agents.sorted().map { ("@" + $0, Ref.member($0)) })
        let nodes: [RefWords.Part] = switch s.nodes {
        case .all: [.words("Every machine")]
        case .some(let names): names.isEmpty ? [.words("No machine yet")] : RefWords.list(names.map { ($0, Ref.machine($0)) })
        }
        return agents + [.words(" · ")] + nodes
    }

    /// One machine it isn't running on, the machine a link: "Failing on mac-m4: LINEAR_TOKEN isn't sealed…".
    static func notRunningParts(_ line: (text: String, failing: Bool, machine: String)) -> [RefWords.Part] {
        let before = (line.failing ? "Failing" : "Not") + " on "
        guard line.text.hasPrefix(before + line.machine) else { return [.words(line.text)] }
        return [.words(before), .ref(line.machine, Ref.machine(line.machine)),
                .words(String(line.text.dropFirst(before.count + line.machine.count)))]
    }

    /// The servers an agent gets, by name: those for every agent or naming it, on its machine's node.
    static func servers(for agent: String, on machine: String?, in all: [McpServer]) -> [McpServer] {
        all.filter { $0.applies(to: agent, on: machine) }
    }

    static func list(_ items: [String]) -> String {
        items.count < 2 ? items.joined() : items.dropLast().joined(separator: ", ") + " and " + items.last!
    }
}
