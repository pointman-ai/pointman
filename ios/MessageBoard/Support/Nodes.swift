import SwiftUI

// Machines and their nodes (James's words, thread 1777 [1798]): a machine is the computer, and a
// node is what runs agents on it. Core lists them on API v1 (GET /v1/workspaces/{ws}/nodes): the
// Python node, and nodes on the stream (docs/dev/stream.md; boardsmith's Rust node), which take
// over jobs one kind at a time, so a machine's row says which node does what. The Python node's
// heartbeat (publishing, disk) comes in the same list (V1Models.status). Shared with the Mac.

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

    var id: String { node }
    var onStream: Bool { via == "stream" }
}

/// A machine: its nodes, and the Python node's heartbeat (publishing, disk) while it has one.
struct MachineNodes: Identifiable {
    let machine: String
    let agent: AgentStatus?
    let nodes: [NodeInfo]

    var id: String { machine }
    var online: Bool { agent?.online ?? nodes.contains(where: \.online) }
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

    /// A node from API v1 (GET /v1/workspaces/{ws}/nodes). A node not on the stream does every job
    /// the others haven't taken, so its `kinds` are left out.
    static func node(_ n: BoardV1.Node) -> NodeInfo {
        let stream = n.via == "stream"
        return NodeInfo(node: n.name, machine: n.machine ?? n.name, version: n.version, via: n.via ?? "http",
                        kinds: stream ? (n.kinds ?? []) : nil, online: n.online, lastSeen: BoardV1.seconds(n.lastSeenAt),
                        extensions: n.extensions?.compactMap { V1Models.decoded($0, as: NodeExtension.self) })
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
                MachineRow(agent: agent)
            } else {
                HStack(spacing: Space.m) {
                    MachineDot(online: machine.online)
                    Text(machine.machine).fontWeight(.semibold)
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

/// Online (green) or offline (red), as machines show it.
struct MachineDot: View {
    let online: Bool
    var size: CGFloat = 9

    var body: some View {
        Circle().fill(online ? Tone.done : Tone.needsYou).frame(width: size, height: size)
            .accessibilityLabel(online ? "online" : "offline")
    }
}
