import SwiftUI

// Machines and their nodes (James's words, channel 1777 [1798]): a machine is the computer, and a
// node is what runs agents on it. Core lists them on API v1 (GET /v1/workspaces/{ws}/nodes): the
// Python node, and nodes on the stream (docs/dev/stream.md; boardsmith's Rust node), which take
// over jobs one kind at a time, so a machine's row says which node does what. The Python node's
// heartbeat (publishing, disk) comes in the same list (V1Models.status). Shared with the Mac.

/// What this Mac's own node says of itself over its local API (MB-730; docs/dev/node-local.md), with no core in the
/// path: shown on its row in place of what core last said, so the row is right at once and when core can't be reached.
struct LocalNodeFacts: Equatable {
    let machine: String
    let version: String
    /// whether the node's own stream to core is up
    let coreUp: Bool
}

extension Optional where Wrapped == [NodeInfo] {
    func with(local: LocalNodeFacts?) -> [NodeInfo]? { self?.with(local: local) }
}

extension Array where Element == NodeInfo {
    /// The list with this machine's node as it says itself: online when its stream to core is up, and its own version.
    func with(local: LocalNodeFacts?) -> [NodeInfo] {
        guard let local else { return self }
        return map { n in
            guard n.machine == local.machine, n.onStream else { return n }
            return NodeInfo(node: n.node, machine: n.machine, version: local.version.isEmpty ? n.version : local.version,
                            via: n.via, protocol: n.protocol, kinds: n.kinds, online: local.coreUp, since: n.since,
                            lastSeen: n.lastSeen, extensions: n.extensions, usage: n.usage,
                            settings: n.settings, settingsVersion: n.settingsVersion, awake: n.awake, platform: n.platform)
        }
    }
}

/// One node, as core knows it.
struct NodeInfo: Codable, Identifiable, Hashable {
    let node: String
    let machine: String
    var version: String? = nil
    /// how it reaches core: "stream" (one WebSocket) or "http" (today's Python node)
    let via: String
    var `protocol`: Int? = nil
    /// the jobs it has taken over (request kinds); nil for the Python node, which does the rest
    var kinds: [String]? = nil
    let online: Bool
    var since: Double? = nil
    var lastSeen: Double? = nil
    /// the extensions it runs, with the forms they need a person to fill in (Support/ExtensionForms.swift)
    var extensions: [NodeExtension]? = nil
    /// what each Claude Code session on it uses, the most memory first (docs/dev/resources.md §1)
    var usage: [SessionUsage]? = nil
    /// node.toml as the node last reported it, its version (a hash of the file) and what it does about keeping awake
    /// now (MB-782); nil from a node that doesn't report them
    var settings: NodeSettingsValue? = nil
    var settingsVersion: String? = nil
    var awake: AwakeStatus? = nil
    /// the machine's OS as the node reports it (Node.platform): "darwin", "linux"…; nil from a node that doesn't say
    var platform: String? = nil

    var id: String { node }
    var onStream: Bool { via == "stream" }
}

/// One session's memory, processes and scratch folder, as its node measures them (resources.md §1):
/// `who` is the agent's handle, or the session's name when it isn't one of the node's agents.
struct SessionUsage: Codable, Hashable, Identifiable {
    let who: String
    let agent: Bool
    var ramMb: Double? = nil
    var procs: Int? = nil
    /// its biggest processes, by name, in MB
    var top: [Process] = []
    var scratchMb: Double? = nil
    /// the scratch folder had more entries than were counted: its size is "or more"
    var scratchPartial: Bool = false

    struct Process: Codable, Hashable {
        let name: String
        let mb: Double
    }

    var id: String { name }
    var name: String { agent ? "@\(who)" : who }

    /// "14 processes · node 820 MB, Xcode 310 MB · scratch 4.1 GB"
    var detail: String {
        var parts: [String] = []
        if let procs { parts.append(procs == 1 ? "1 process" : "\(procs) processes") }
        if !top.isEmpty { parts.append(top.map { "\($0.name) \(Self.size($0.mb))" }.joined(separator: ", ")) }
        if let scratchMb, scratchMb > 0 { parts.append("scratch \(Self.size(scratchMb))\(scratchPartial ? "+" : "")") }
        return parts.joined(separator: " · ")
    }

    /// MB as the node counts them (1024²), as "820 MB" or "4.1 GB"
    static func size(_ mb: Double) -> String {
        mb < 1000 ? "\(Int(mb.rounded())) MB" : String(format: "%.1f GB", mb / 1024)
    }
}

/// A machine: its nodes, and the Python node's heartbeat (publishing, disk) while it has one.
struct MachineNodes: Identifiable {
    let machine: String
    let agent: AgentStatus?
    let nodes: [NodeInfo]

    var id: String { machine }
    var online: Bool { agent?.online ?? nodes.contains(where: \.online) }
    /// every session its online nodes measure, the most memory first (an offline node's are its last)
    var usage: [SessionUsage] {
        nodes.filter(\.online).flatMap { $0.usage ?? [] }.sorted { ($0.ramMb ?? 0) > ($1.ramMb ?? 0) }
    }
}

enum Nodes {
    /// Every machine with its nodes: core's list, with the Python nodes' heartbeats (`status.agents`)
    /// added if the list leaves them out. Machines with a Python node come first, most recently seen
    /// first; a machine with only other nodes comes after.
    static func machines(status: ServerStatus?, nodes listed: [NodeInfo]?) -> [MachineNodes] {
        let agents = status?.agents ?? []
        var order: [String] = []
        var byMachine: [String: [NodeInfo]] = [:]
        var agentFor: [String: AgentStatus] = [:]
        for a in agents {
            let m = machine(of: a)
            if agentFor[m] == nil { agentFor[m] = a; order.append(m) }
        }
        for n in listed ?? [] {
            if byMachine[n.machine] == nil && agentFor[n.machine] == nil { order.append(n.machine) }
            byMachine[n.machine, default: []].append(n)
        }
        for (m, a) in agentFor where !(byMachine[m] ?? []).contains(where: { !$0.onStream }) {
            byMachine[m, default: []].insert(node(a), at: 0)
        }
        var seen = Set<String>()
        return order.filter { seen.insert($0).inserted }.map { m in
            MachineNodes(machine: m, agent: agentFor[m],
                         nodes: (byMachine[m] ?? []).sorted { ($0.onStream ? 1 : 0, $0.node) < ($1.onStream ? 1 : 0, $1.node) })
        }
    }

    /// The machine a Python node runs on: the name it reports (its config's name), else its token's.
    static func machine(of a: AgentStatus) -> String { a.info.hostname ?? a.name }

    /// The same from the typed …/nodes: kinds as their words; nil without a name.
    static func node(_ n: Components.Schemas.Node) -> NodeInfo? {
        guard let name = n.name else { return nil }
        let via = BoardV1.word(n.via, "VIA_") ?? "http", stream = via == "stream"
        let extensions = n.extensions?.compactMap { e -> NodeExtension? in
            guard let id = e.id else { return nil }
            let forms = e.credentials?.compactMap { c -> CredentialForm? in
                guard let form = c.id, let title = c.title, let item = c.secret.flatMap({ $0.id ?? $0.name }) else { return nil }   // its secret, by id (TYPES-20)
                return CredentialForm(id: form, title: title, help: c.help, item: item, value: c.value, placeholder: c.placeholder,
                                      needed: c.needed.map(Int.init), have: c.have.map(Int.init), signIn: c.signIn,
                                      fields: c.fields?.compactMap { f in      // core leaves a false bool out: no plain is hidden, no optional is required
                                          guard let name = f.name else { return nil }
                                          return CredentialField(name: name, title: f.title ?? name, value: f.value, placeholder: f.placeholder,
                                                                 plain: f.plain ?? false, optional: f.optional ?? false)
                                      }, open: c.open)
            }
            return NodeExtension(id: id, version: e.version, state: e.state, credentials: forms)
        }
        let usage = n.usage?.map { u in
            SessionUsage(who: u.who ?? "", agent: u.agent ?? false, ramMb: u.ramMb, procs: u.procs.map(Int.init),
                         top: (u.top ?? []).compactMap { p in p.name.map { SessionUsage.Process(name: $0, mb: p.mb ?? 0) } },
                         scratchMb: u.scratchMb, scratchPartial: u.scratchPartial ?? false)
        }
        return NodeInfo(node: name, machine: MachineNames.shared.key(n.machine) ?? name, version: n.version, via: via,
                        kinds: stream ? (n.kinds ?? []) : nil, online: n.online ?? false, lastSeen: BoardV1.seconds(n.lastSeenAt),
                        extensions: extensions, usage: usage, settings: V1Models.nodeSettings(n.settings),
                        settingsVersion: n.settingsVersion, awake: V1Models.awakeStatus(n.awake), platform: n.platform)
    }

    /// The Python node, from its heartbeat.
    static func node(_ a: AgentStatus) -> NodeInfo {
        NodeInfo(node: a.name, machine: machine(of: a), version: a.info.version, via: "http",
                 online: a.online, lastSeen: a.lastSeen)
    }

    /// What a node does, in words: "every job", or what it has taken over ("pings, renders"); the
    /// Python node does what the others on its machine haven't taken ("everything else").
    static func role(_ n: NodeInfo, on machine: MachineNodes) -> String {
        if let kinds = n.kinds {
            return kinds.isEmpty ? "no jobs yet" : kinds.map(word).joined(separator: ", ")
        }
        let others = machine.nodes.contains { $0.id != n.id && !($0.kinds ?? []).isEmpty }
        return others ? "everything else" : "every job"
    }

    /// A request kind as people would say it.
    static func word(_ kind: String) -> String {
        switch kind {
        case "node_ping": "pings"
        case "spawn", "despawn": "starting agents"
        case "wake": "waking agents"
        case "publish", "file", "rescan": "publishing files"
        case "sequence": "image sequences"
        case "resolve_render": "Resolve renders"
        case "rename_agent": "renaming agents"
        case "vault": "secrets"
        default: kind.replacingOccurrences(of: "_", with: " ")
        }
    }

    /// "Python node" or "Stream node", with its version.
    static func title(_ n: NodeInfo) -> String {
        let what = n.onStream ? "Stream node" : "Python node"
        return [what, n.version.map { "v\($0)" }].compactMap { $0 }.joined(separator: " · ")
    }
}

/// A machine in the Machines list: its own row, then a line for each of its nodes when it has more
/// than one, or when its node is on the stream (so the new node can be seen working).
struct MachineNodesRow: View {
    let machine: MachineNodes

    var body: some View {
        VStack(alignment: .leading, spacing: Space.xs) {
            if let agent = machine.agent {
                MachineRow(agent: agent, awakeNode: machine.settingsNode)
            } else {
                HStack(spacing: Space.m) {
                    MachineDot(online: machine.online)
                    Text(MachineNames.shared.name(machine.machine)).fontWeight(.semibold)
                    if machine.online {
                        AwakeMark(status: machine.settingsNode?.awake, settings: machine.settingsNode?.settings?.keepAwake, size: 12)
                    }
                }
            }
            if machine.nodes.count > 1 || machine.nodes.contains(where: \.onStream) {
                ForEach(machine.nodes) { NodeLine(node: $0, machine: machine) }
                    .padding(.leading, 9 + Space.m)        // under the machine's name, past its dot
            }
        }
    }
}

/// One node under its machine: online or not, which node, and what it does.
struct NodeLine: View {
    @Environment(\.dynamicTypeSize) private var typeSize
    let node: NodeInfo
    let machine: MachineNodes

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: Space.s) {
            MachineDot(online: node.online, size: 7)
            Text(Nodes.title(node)).font(.caption.weight(.medium))
            Text(node.online ? Nodes.role(node, on: machine) : "offline · last seen \(Fmt.ago(node.lastSeen))")
                .font(.caption).foregroundStyle(.secondary)
                .lineLimit(typeSize.isAccessibilitySize ? 3 : 1)
        }
        .accessibilityElement(children: .combine)
    }
}

/// What a machine's agents use (resources.md §1; shipwright and James, channel 6216 [8553]): rows under
/// the machine, one per session, the most memory first: the first five, then the rest on "Show all".
struct MachineUsageRows: View {
    let machine: MachineNodes
    @State private var all = false
    static let first = 5

    var body: some View {
        let usage = machine.usage
        if !usage.isEmpty {
            let total = usage.reduce(0) { $0 + ($1.ramMb ?? 0) }
            Text("Agents' memory · \(SessionUsage.size(total)) in \(usage.count == 1 ? "1 session" : "\(usage.count) sessions")")
                .font(.caption.weight(.medium)).foregroundStyle(.secondary)
                .padding(.leading, 9 + Space.m)
                .accessibilityIdentifier("usage-\(machine.machine)")
            ForEach(all ? usage : Array(usage.prefix(Self.first))) { SessionUsageRow(usage: $0) }
            if usage.count > Self.first {
                Button(all ? "Show fewer" : "Show all \(usage.count)") { all.toggle() }
                    .font(.caption)
                    .padding(.leading, 9 + Space.m)
            }
        }
    }
}

/// One session's line: who, what it holds, and its processes and scratch folder under it.
struct SessionUsageRow: View {
    @Environment(\.dynamicTypeSize) private var typeSize
    let usage: SessionUsage

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: Space.s) {
            VStack(alignment: .leading, spacing: 1) {
                name
                if typeSize.isAccessibilitySize { size }    // the largest sizes: under, not beside
                if !usage.detail.isEmpty {
                    Text(usage.detail).font(.caption).foregroundStyle(.secondary)
                        .lineLimit(typeSize.isAccessibilitySize ? 4 : 1)
                }
            }
            if !typeSize.isAccessibilitySize {
                Spacer(minLength: Space.s)
                size
            }
        }
        .padding(.leading, 9 + Space.m)                    // under the machine's name, past its dot
        .accessibilityElement(children: .combine)
    }

    private var size: some View {
        Text(usage.ramMb.map(SessionUsage.size) ?? "–").font(.callout.monospacedDigit())
    }

    /// who: an agent's handle opens its profile (MB-660); a session that isn't one of the node's agents is a name
    @ViewBuilder private var name: some View {
        let text = Text(usage.name).font(.callout.weight(usage.agent ? .medium : .regular))
            .foregroundStyle(usage.agent ? .primary : .secondary)
            .lineLimit(typeSize.isAccessibilitySize ? 2 : 1).truncationMode(.middle)
        if usage.agent {
            RefLink(Ref.member(usage.who)) { text }
                #if os(macOS)
                .help("Open \(usage.name)")
                #endif
        } else {
            text
        }
    }
}

/// Online (green) or offline (red), as machines show it.
struct MachineDot: View {
    let online: Bool
    var size: CGFloat = 9

    var body: some View {
        // offline is grey: red means "needs you" or "failed"
        Circle().fill(online ? Tone.done : Color.secondary).frame(width: size, height: size)
            .accessibilityLabel(online ? "online" : "offline")
    }
}
