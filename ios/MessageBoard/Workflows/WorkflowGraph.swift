import CoreGraphics
import Observation
import Foundation

// A workflow as a graph (FLOW-12; the spec is FLOW-8's docs/dev/workflow-graph.md): nodes with typed ports, joined by
// run-order wires (what runs next) and data wires (where a value comes from). Core parses the file and answers the graph
// (GetWorkflow's `graph`), the ports of each kind (the schema's `nodes`), problems in one shape, and for a dry run or a
// run each wire's value and each node's outcome: the apps never parse a graph file. Kinds, types, codes and outcomes are
// strings (types.md's rule 3), so a later core's new ones still draw.
//
// What's here: the graph and its parts as core's JSON has them, the ports each node shows (a template's from its text,
// a const's type from its `with`), problems matched to the node, port or wire they name, a run's values by wire and
// time, and the layout: left to right in run order, or where the workflow's layout record puts a node. Nothing here
// draws (WorkflowGraphView does). Shared with the Mac.

struct WorkflowGraph: Equatable {
    struct Node: Equatable, Identifiable {
        /// `[a-z0-9_]+`, the name wires and `{{ }}` use
        let id: String
        /// `trigger.canary`, `post`, `if`, `foreach`…
        let kind: String
        /// its literals: the data inputs filled in the file
        var with: [String: JSONValue] = [:]
    }

    struct Wire: Hashable {
        /// `ask.choice`: a node's id and its output
        let from: String
        /// `real.a`: a node's id and its input
        let to: String
        /// a data wire; else run order
        var data = false
        /// made from a `{{ }}` in a literal, not a wire in the file
        var derived = false

        var fromNode: String { Self.node(from) }
        var fromPort: String { Self.port(from) }
        var toNode: String { Self.node(to) }
        var toPort: String { Self.port(to) }
        /// how problems name it: `ask.choice -> real.a`
        var key: String { "\(from) -> \(to)" }

        static func node(_ end: String) -> String { String(end.prefix { $0 != "." }) }
        static func port(_ end: String) -> String {
            guard let dot = end.firstIndex(of: ".") else { return "" }
            return String(end[end.index(after: dot)...])
        }
    }

    var nodes: [Node] = []
    var wires: [Wire] = []

    func node(_ id: String) -> Node? { nodes.first { $0.id == id } }
}

/// A node's port, as the schema has it for its kind.
struct WorkflowPort: Equatable, Identifiable {
    let name: String
    /// an output; else an input
    var out = false
    /// a run-order port; else data
    var order = false
    /// `text`, `number`, `list`…; empty for run order
    var type = ""
    var required = false
    /// a who-port: a handle written in the file, never a wire or a `{{ }}`
    var literalOnly = false
    var help = ""
    /// one no kind has, that a wire names (a typo core's problems point at)
    var unknown = false

    var id: String { (out ? "out." : "in.") + name }
}

/// A node kind from the schema: its ports, whether it's pure (no run order, evaluated when read), an example, its help.
struct WorkflowNodeKind: Equatable {
    let kind: String
    var ports: [WorkflowPort] = []
    var pure = false
    var example = ""
    var help = ""
}

/// The schema's node kinds, by kind, and the ports each node of a graph shows.
struct WorkflowKinds: Equatable {
    var byKind: [String: WorkflowNodeKind] = [:]

    init(_ kinds: [WorkflowNodeKind] = []) {
        for k in kinds { byKind[k.kind] = k }
    }

    var isEmpty: Bool { byKind.isEmpty }

    subscript(kind: String) -> WorkflowNodeKind? { byKind[kind] }

    func isPure(_ kind: String) -> Bool { byKind[kind]?.pure ?? false }

    static func isTrigger(_ kind: String) -> Bool { kind.hasPrefix("trigger.") }

    /// Every port of `node`: its kind's (a template's inputs are the `{name}`s in its text, a const's output has the type
    /// its `with` says), then any a wire names that the kind hasn't, so a wrong one still draws where core points.
    func ports(of node: WorkflowGraph.Node, in graph: WorkflowGraph) -> [WorkflowPort] {
        var ports = byKind[node.kind]?.ports ?? []
        if node.kind == "template" {
            let text = node.with["text"]?.string ?? ""
            var seen = Set<String>()
            let names = text.matches(of: /\{(\w+)\}/).map { String($0.output.1) }.filter { seen.insert($0).inserted }
            ports = ports.filter(\.out) + names.map { WorkflowPort(name: $0, type: "text", required: true) }
        }
        if node.kind == "const" {
            let type = node.with["type"]?.string ?? "text"
            ports = ports.map { $0.out && $0.name == "value" ? WorkflowPort(name: "value", out: true, type: type, help: $0.help) : $0 }
        }
        for w in graph.wires {
            if w.fromNode == node.id, !ports.contains(where: { $0.out && $0.name == w.fromPort }) {
                ports.append(WorkflowPort(name: w.fromPort, out: true, order: !w.data, type: w.data ? "any" : "", unknown: true))
            }
            if w.toNode == node.id, !w.derived, !ports.contains(where: { !$0.out && $0.name == w.toPort }) {
                ports.append(WorkflowPort(name: w.toPort, order: !w.data, type: w.data ? "any" : "", unknown: true))
            }
        }
        return ports
    }

    /// The type a data wire carries: its output's.
    func type(of wire: WorkflowGraph.Wire, in graph: WorkflowGraph) -> String {
        guard let node = graph.node(wire.fromNode) else { return "any" }
        return ports(of: node, in: graph).first { $0.out && $0.name == wire.fromPort }?.type ?? "any"
    }
}

/// One problem core found, in one shape everywhere: where it is (a node, `ask.choice`, or `ask.choice -> real.a`), what's
/// wrong, how to fix it; a warning saves, an error doesn't.
struct WorkflowProblem: Equatable {
    var code = ""
    var at = ""
    var message = ""
    var fix = ""
    var warning = false

    /// Whether it's about this node: it, one of its ports, a wire or `{{ }}` into it, or a loop through it.
    func names(node id: String) -> Bool {
        if let wire { return WorkflowGraph.Wire.node(wire.to) == id }
        if let ref { return WorkflowGraph.Wire.node(ref.into) == id }
        if let cycle { return cycle.contains(id) }
        return at == id || at.hasPrefix(id + ".")
    }

    /// About the whole graph (`graph`: no trigger, too many nodes), not one part of it: listed, not marked.
    var whole: Bool { at == "graph" || at.isEmpty }

    /// Whether it's about this wire.
    func names(_ w: WorkflowGraph.Wire) -> Bool {
        if let wire { return wire.from == w.from && wire.to == w.to }
        if let ref { return w.derived && w.from == ref.from && w.to == ref.into }
        if let cycle, !w.data { return zip(cycle, cycle.dropFirst()).contains { $0 == (w.fromNode, w.toNode) } }
        return false
    }

    /// `p -> q -> p`: the nodes a run-order loop goes through (E_CYCLE)
    private var cycle: [String]? {
        let parts = at.components(separatedBy: " -> ")
        guard parts.count > 1, !parts.contains(where: { $0.contains(".") || $0.isEmpty }) else { return nil }
        return parts
    }

    /// `a.b -> c.d`
    private var wire: (from: String, to: String)? {
        let parts = at.components(separatedBy: " -> ")
        guard parts.count == 2, parts.allSatisfy({ $0.contains(".") }), !at.hasPrefix("{{") else { return nil }
        return (parts[0], parts[1])
    }

    /// `{{ a.b }} in c.d`
    private var ref: (from: String, into: String)? {
        guard let m = at.wholeMatch(of: /\{\{\s*([\w.]+)\s*\}\} in ([\w.]+)/) else { return nil }
        return (String(m.output.1), String(m.output.2))
    }
}

/// A dry run's or a run's trace on the graph: each value a wire carried (the nth time it did, from 1) and each node's
/// outcome each time it ran, so the canvas draws the path taken and a loop's values time by time. A run-order wire's
/// entry has no value: a token went along it.
struct WorkflowGraphRun: Equatable {
    struct WireValue: Equatable {
        let from: String
        let to: String
        /// the nth time it carried a value in the run, from 1
        var iteration = 1
        /// what a data wire carried (null too); none on a run-order wire, which a token went along
        var value: JSONValue? = nil
    }

    struct Outcome: Equatable {
        let node: String
        var iteration = 1
        /// `ran`, `skipped`, `failed`, `waiting`; a newer core's own word
        var outcome = "ran"
    }

    var wires: [WireValue] = []
    var nodes: [Outcome] = []

    /// The values `wire` carried, in order.
    func values(_ wire: WorkflowGraph.Wire) -> [WireValue] {
        wires.filter { $0.from == wire.from && $0.to == wire.to }.sorted { $0.iteration < $1.iteration }
    }

    /// A token or a value went along it.
    func carried(_ wire: WorkflowGraph.Wire) -> Bool { wires.contains { $0.from == wire.from && $0.to == wire.to } }

    /// What `wire` carried the `pass`th time (its last when it carried fewer); nil when it carried nothing.
    func value(_ wire: WorkflowGraph.Wire, pass: Int?) -> WireValue? {
        let all = values(wire)
        guard let pass else { return all.last }
        return all.last { $0.iteration <= pass } ?? all.first
    }

    /// The node's outcome the `pass`th time (its last when it ran fewer times); nil when the run never reached it.
    func outcome(_ node: String, pass: Int? = nil) -> String? {
        let all = nodes.filter { $0.node == node }.sorted { $0.iteration < $1.iteration }
        guard let pass else { return all.last?.outcome }
        return (all.last { $0.iteration <= pass } ?? all.first)?.outcome
    }

    /// How many times through its loops the run went, which the canvas steps through: the most times a for-each sent a
    /// token out of `each`. Its last visit, the one that leaves by `finished`, isn't a time through (FLOW-10's runner
    /// visits a 3-item for-each 4 times: loupe, 21258 [21768]). With no for-each, the most times a data wire carried a
    /// value (a node a merge reached twice).
    func passes(in graph: WorkflowGraph) -> Int {
        let loops = graph.nodes.filter { $0.kind == "foreach" }.map { $0.id + ".each" }
        guard loops.isEmpty else {
            return loops.map { each in wires.filter { $0.from == each }.map(\.iteration).max() ?? 0 }.max() ?? 0
        }
        return wires.filter { $0.value != nil }.map(\.iteration).max() ?? 0
    }
}

/// An agent's draft against the revision that runs, as core works it out (GetWorkflow's `diff`, spec section 10): nodes
/// added, removed (as they were: they aren't in the draft's graph) and changed (a node whose kind or literals moved, as
/// the draft has it), and wires added and removed, all in the graph's own shapes. Wires have no id, so nothing here
/// builds or parses a wire's text.
struct WorkflowGraphDiff: Equatable {
    enum Mark: Hashable { case added, changed, removed }

    /// the revision that runs
    var against: Int? = nil
    var nodesAdded: [WorkflowGraph.Node] = []
    var nodesRemoved: [WorkflowGraph.Node] = []
    var nodesChanged: [WorkflowGraph.Node] = []
    var wiresAdded: [WorkflowGraph.Wire] = []
    var wiresRemoved: [WorkflowGraph.Wire] = []

    var isEmpty: Bool {
        nodesAdded.isEmpty && nodesRemoved.isEmpty && nodesChanged.isEmpty && wiresAdded.isEmpty && wiresRemoved.isEmpty
    }

    func mark(node id: String) -> Mark? {
        if nodesAdded.contains(where: { $0.id == id }) { return .added }
        if nodesChanged.contains(where: { $0.id == id }) { return .changed }
        if nodesRemoved.contains(where: { $0.id == id }) { return .removed }
        return nil
    }

    func mark(_ w: WorkflowGraph.Wire) -> Mark? {
        if wiresAdded.contains(where: { $0.from == w.from && $0.to == w.to }) { return .added }
        if wiresRemoved.contains(where: { $0.from == w.from && $0.to == w.to }) { return .removed }
        return nil
    }

    /// The draft's graph with what it removed put back, so the canvas draws all three: removed nodes from the diff's own
    /// shapes, removed wires beside the ones the draft has.
    func drawn(over draft: WorkflowGraph) -> WorkflowGraph {
        var out = draft
        for n in nodesRemoved where out.node(n.id) == nil { out.nodes.append(n) }
        for w in wiresRemoved where !out.wires.contains(where: { $0.from == w.from && $0.to == w.to }) { out.wires.append(w) }
        return out
    }

    /// What moved in a changed node, in words, against the revision that runs: "kind if → foreach", "its literals
    /// changed: text, channel"; without the old one, "its kind or literals changed".
    static func change(_ new: WorkflowGraph.Node, from old: WorkflowGraph.Node?) -> String {
        guard let old else { return "its kind or literals changed" }
        if old.kind != new.kind { return "kind \(old.kind) → \(new.kind)" }
        let keys = Set(old.with.keys).union(new.with.keys).filter { old.with[$0] != new.with[$0] }.sorted()
        return keys.isEmpty ? "its kind or literals changed" : "its literals changed: " + keys.joined(separator: ", ")
    }

    /// "2 nodes added, 1 changed, 1 removed · 3 wires added, 1 removed"
    var summary: String {
        func n(_ count: Int, _ one: String, _ many: String) -> String { "\(count) \(count == 1 ? one : many)" }
        var nodes: [String] = [], wires: [String] = []
        if !nodesAdded.isEmpty { nodes.append(n(nodesAdded.count, "node", "nodes") + " added") }
        if !nodesChanged.isEmpty { nodes.append((nodes.isEmpty ? n(nodesChanged.count, "node", "nodes") + " " : "\(nodesChanged.count) ") + "changed") }
        if !nodesRemoved.isEmpty { nodes.append((nodes.isEmpty ? n(nodesRemoved.count, "node", "nodes") + " " : "\(nodesRemoved.count) ") + "removed") }
        if !wiresAdded.isEmpty { wires.append(n(wiresAdded.count, "wire", "wires") + " added") }
        if !wiresRemoved.isEmpty { wires.append((wires.isEmpty ? n(wiresRemoved.count, "wire", "wires") + " " : "\(wiresRemoved.count) ") + "removed") }
        let parts = [nodes.joined(separator: ", "), wires.joined(separator: ", ")].filter { !$0.isEmpty }
        return parts.isEmpty ? "No changes to the graph" : parts.joined(separator: " · ")
    }
}

// MARK: - core's JSON

extension WorkflowGraph: Decodable {
    private enum Keys: String, CodingKey { case nodes, wires }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: Keys.self)
        nodes = try c.decodeIfPresent([Node].self, forKey: .nodes) ?? []
        wires = try c.decodeIfPresent([Wire].self, forKey: .wires) ?? []
    }
}

extension WorkflowGraph.Node: Decodable {
    private enum Keys: String, CodingKey { case id, kind, with }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: Keys.self)
        id = try c.decodeIfPresent(String.self, forKey: .id) ?? ""
        kind = try c.decodeIfPresent(String.self, forKey: .kind) ?? ""
        with = try c.decodeIfPresent([String: JSONValue].self, forKey: .with) ?? [:]
    }
}

extension WorkflowGraph.Wire: Decodable {
    private enum Keys: String, CodingKey { case from, to, data, derived }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: Keys.self)
        from = try c.decodeIfPresent(String.self, forKey: .from) ?? ""
        to = try c.decodeIfPresent(String.self, forKey: .to) ?? ""
        data = try c.decodeIfPresent(Bool.self, forKey: .data) ?? false
        derived = try c.decodeIfPresent(Bool.self, forKey: .derived) ?? false
    }
}

extension WorkflowPort: Decodable {
    private enum Keys: String, CodingKey { case name, out, order, type, required, literalOnly, help }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: Keys.self)
        name = try c.decodeIfPresent(String.self, forKey: .name) ?? ""
        out = try c.decodeIfPresent(Bool.self, forKey: .out) ?? false
        order = try c.decodeIfPresent(Bool.self, forKey: .order) ?? false
        type = try c.decodeIfPresent(String.self, forKey: .type) ?? ""
        required = try c.decodeIfPresent(Bool.self, forKey: .required) ?? false
        literalOnly = try c.decodeIfPresent(Bool.self, forKey: .literalOnly) ?? false
        help = try c.decodeIfPresent(String.self, forKey: .help) ?? ""
    }
}

extension WorkflowNodeKind: Decodable {
    private enum Keys: String, CodingKey { case kind, ports, pure, example, help }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: Keys.self)
        kind = try c.decodeIfPresent(String.self, forKey: .kind) ?? ""
        ports = try c.decodeIfPresent([WorkflowPort].self, forKey: .ports) ?? []
        pure = try c.decodeIfPresent(Bool.self, forKey: .pure) ?? false
        example = try c.decodeIfPresent(String.self, forKey: .example) ?? ""
        help = try c.decodeIfPresent(String.self, forKey: .help) ?? ""
    }
}

extension WorkflowProblem: Decodable {
    private enum Keys: String, CodingKey { case code, at, message, fix, warning }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: Keys.self)
        code = try c.decodeIfPresent(String.self, forKey: .code) ?? ""
        at = try c.decodeIfPresent(String.self, forKey: .at) ?? ""
        message = try c.decodeIfPresent(String.self, forKey: .message) ?? ""
        fix = try c.decodeIfPresent(String.self, forKey: .fix) ?? ""
        warning = try c.decodeIfPresent(Bool.self, forKey: .warning) ?? false
    }
}

extension WorkflowGraphRun: Decodable {
    private enum Keys: String, CodingKey { case wires, nodes }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: Keys.self)
        wires = try c.decodeIfPresent([WireValue].self, forKey: .wires) ?? []
        nodes = try c.decodeIfPresent([Outcome].self, forKey: .nodes) ?? []
    }
}

extension WorkflowGraphRun.WireValue: Decodable {
    private enum Keys: String, CodingKey { case wire, iteration, value }
    private struct End: Decodable { let from: String?; let to: String? }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: Keys.self)
        let end = try c.decodeIfPresent(End.self, forKey: .wire)
        from = end?.from ?? ""
        to = end?.to ?? ""
        iteration = try c.decodeIfPresent(Int.self, forKey: .iteration) ?? 1
        // a data wire's value is always there, null too; a run-order wire's never is (shipwright, 21258 [21541])
        if c.contains(.value) { value = try c.decodeNil(forKey: .value) ? .null : c.decode(JSONValue.self, forKey: .value) }
    }
}

extension WorkflowGraphRun.Outcome: Decodable {
    private enum Keys: String, CodingKey { case node, iteration, outcome }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: Keys.self)
        node = try c.decodeIfPresent(String.self, forKey: .node) ?? ""
        iteration = try c.decodeIfPresent(Int.self, forKey: .iteration) ?? 1
        outcome = try c.decodeIfPresent(String.self, forKey: .outcome) ?? "ran"
    }
}

extension WorkflowGraphDiff: Decodable {
    private enum Keys: String, CodingKey { case against, nodesAdded, nodesRemoved, nodesChanged, wiresAdded, wiresRemoved }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: Keys.self)
        against = try c.decodeIfPresent(Int.self, forKey: .against)
        nodesAdded = try c.decodeIfPresent([WorkflowGraph.Node].self, forKey: .nodesAdded) ?? []
        nodesRemoved = try c.decodeIfPresent([WorkflowGraph.Node].self, forKey: .nodesRemoved) ?? []
        nodesChanged = try c.decodeIfPresent([WorkflowGraph.Node].self, forKey: .nodesChanged) ?? []
        wiresAdded = try c.decodeIfPresent([WorkflowGraph.Wire].self, forKey: .wiresAdded) ?? []
        wiresRemoved = try c.decodeIfPresent([WorkflowGraph.Wire].self, forKey: .wiresRemoved) ?? []
    }
}

// MARK: - where each node sits

/// Where each node is on the canvas, and where its ports are. A node's run-order input sits on its header's left edge
/// and its first run-order output on the right, so a chain runs straight along the headers; its other ports are rows
/// under it, inputs on the left and outputs on the right. Data inputs show when they're required, wired or filled in;
/// the rest are counted (`hidden`) and listed by the node's details.
struct WorkflowGraphLayout: Equatable {
    struct Placed: Equatable {
        var frame: CGRect
        /// the input on the header's left, and the output on its right
        var headIn: String?
        var headOut: String?
        /// the rows under the header: inputs, outputs
        var left: [WorkflowPort] = []
        var right: [WorkflowPort] = []
        /// data inputs not shown: optional, empty and unwired
        var hidden = 0
    }

    static let width: CGFloat = 216
    static let header: CGFloat = 36
    static let row: CGFloat = 20
    static let foot: CGFloat = 8
    /// room between columns for a wire's value on its middle
    static let columnGap: CGFloat = 96
    static let rowGap: CGFloat = 28
    static let margin: CGFloat = 24

    var placed: [String: Placed] = [:]
    /// the nodes by column, left to right, each top to bottom: the keys' order
    var columns: [[String]] = []
    var size: CGSize = .zero

    /// left to right, column by column: where h and l go
    var order: [String] { columns.flatMap { $0 } }

    /// The graph laid out: run order left to right, a node's column one past the longest run-order path to it (a
    /// loop's way back into a foreach's `next` doesn't count), a pure node one column before the first node that reads
    /// it, under that column's run order. A node in `saved` (the workflow's layout record, points) sits there instead.
    static func make(_ graph: WorkflowGraph, kinds: WorkflowKinds, saved: [String: CGPoint] = [:]) -> WorkflowGraphLayout {
        var out = WorkflowGraphLayout()
        let ids = graph.nodes.map(\.id)
        let known = Set(ids)
        let kindOf = Dictionary(graph.nodes.map { ($0.id, $0.kind) }, uniquingKeysWith: { a, _ in a })
        let pure = Set(graph.nodes.filter { kinds.isPure($0.kind) }.map(\.id))
        let ports = Dictionary(graph.nodes.map { ($0.id, kinds.ports(of: $0, in: graph)) }, uniquingKeysWith: { a, _ in a })

        // each node's shape
        for n in graph.nodes {
            let all = ports[n.id] ?? []
            let orderIns = all.filter { !$0.out && $0.order }, orderOuts = all.filter { $0.out && $0.order }
            let wiredIn = Set(graph.wires.filter { $0.toNode == n.id }.map(\.toPort))
            var dataIns: [WorkflowPort] = [], hidden = 0
            for p in all where !p.out && !p.order {
                if p.required || p.unknown || wiredIn.contains(p.name) || n.with[p.name] != nil { dataIns.append(p) } else { hidden += 1 }
            }
            // every action has a `failed` exit; with no wire on it a failure fails the run, so it only shows wired
            let wiredOut = Set(graph.wires.filter { $0.fromNode == n.id }.map(\.fromPort))
            let left = Array(orderIns.dropFirst()) + dataIns
            let right = Array(orderOuts.dropFirst()).filter { $0.name != "failed" || wiredOut.contains($0.name) } + all.filter { $0.out && !$0.order }
            let rows = CGFloat(max(left.count + (hidden > 0 ? 1 : 0), right.count))
            out.placed[n.id] = Placed(frame: CGRect(x: 0, y: 0, width: width, height: header + rows * row + foot),
                                      headIn: orderIns.first?.name, headOut: orderOuts.first?.name, left: left, right: right, hidden: hidden)
        }

        // run order, without a loop's way back; each node's wires in its outputs' order (true before false)
        func rank(_ w: WorkflowGraph.Wire) -> Int {
            ports[w.fromNode]?.filter(\.out).firstIndex { $0.name == w.fromPort } ?? Int.max
        }
        var next: [String: [String]] = [:]
        var hasIn = Set<String>()
        let orderWires = graph.wires.enumerated().filter { !$0.element.data }.sorted { (rank($0.element), $0.offset) < (rank($1.element), $1.offset) }
        for (_, w) in orderWires where known.contains(w.fromNode) && known.contains(w.toNode) {
            hasIn.insert(w.toNode)
            if kindOf[w.toNode] == "foreach", w.toPort == "next" { continue }
            next[w.fromNode, default: []].append(w.toNode)
        }

        // columns: the longest path from the trigger, a cycle core refuses cut where it closes
        var column: [String: Int] = [:]
        var seq: [String: Int] = [:]
        func visit(_ id: String, _ depth: Int, _ path: Set<String>) {
            if path.contains(id) { return }
            if seq[id] == nil { seq[id] = seq.count }
            if let c = column[id], c >= depth { return }
            column[id] = depth
            for to in next[id] ?? [] { visit(to, depth + 1, path.union([id])) }
        }
        let roots = graph.nodes.filter { WorkflowKinds.isTrigger($0.kind) }.map(\.id)
        for r in roots { visit(r, 0, []) }
        // what nothing leads to: in a column of its own past the rest, as core's E_UNREACHABLE has it
        let end = (column.values.max() ?? -1) + 1
        for id in ids where column[id] == nil && !pure.contains(id) && !hasIn.contains(id) { visit(id, end, []) }
        for id in ids where column[id] == nil && !pure.contains(id) { visit(id, end, []) }
        // pure nodes: one column before their first reader
        var changed = true, rounds = 0
        while changed, rounds < ids.count + 1 {
            changed = false
            rounds += 1
            for id in ids where pure.contains(id) {
                let readers = graph.wires.filter { $0.data && $0.fromNode == id }.compactMap { column[$0.toNode] }
                let c = max(0, (readers.min() ?? 1) - 1)
                if column[id] != c { column[id] = c; changed = true }
            }
        }

        // rows: each column's run order top to bottom, level with what leads to it, then its pure nodes under them
        let count = (column.values.max() ?? -1) + 1
        out.columns = Array(repeating: [], count: max(count, 0))
        var preds: [String: [String]] = [:]
        for (from, tos) in next { for to in tos { preds[to, default: []].append(from) } }
        for c in 0..<count {
            let x = margin + CGFloat(c) * (width + columnGap)
            let here = ids.filter { column[$0] == c }
            func wanted(_ id: String) -> CGFloat {
                let ys = (preds[id] ?? []).compactMap { p in column[p].flatMap { $0 < c ? out.placed[p]?.frame.minY : nil } }
                return ys.min() ?? margin
            }
            let flow = here.filter { !pure.contains($0) }.sorted { (wanted($0), seq[$0] ?? 0) < (wanted($1), seq[$1] ?? 0) }
            let helpers = here.filter { pure.contains($0) }
            var bottom = margin - rowGap
            for id in flow {
                let y = max(wanted(id), bottom + rowGap)
                out.placed[id]?.frame.origin = CGPoint(x: x, y: y)
                bottom = y + (out.placed[id]?.frame.height ?? 0)
            }
            for id in helpers {
                let y = bottom + rowGap
                out.placed[id]?.frame.origin = CGPoint(x: x, y: y)
                bottom = y + (out.placed[id]?.frame.height ?? 0)
            }
            out.columns[c] = flow + helpers
        }
        for (id, at) in saved where out.placed[id] != nil { out.placed[id]?.frame.origin = at }
        let frames = out.placed.values.map(\.frame)
        out.size = CGSize(width: (frames.map(\.maxX).max() ?? 0) + margin, height: (frames.map(\.maxY).max() ?? 0) + margin)
        return out
    }

    /// Where a wire's end meets its node: an output on the right edge, an input on the left, at its row's middle.
    func anchor(_ end: String, out: Bool) -> CGPoint? {
        let id = WorkflowGraph.Wire.node(end), name = WorkflowGraph.Wire.port(end)
        guard let p = placed[id] else { return nil }
        let f = p.frame
        let x = out ? f.maxX : f.minX
        if (out ? p.headOut : p.headIn) == name { return CGPoint(x: x, y: f.minY + Self.header / 2) }
        let rows = out ? p.right : p.left
        guard let i = rows.firstIndex(where: { $0.name == name }) else { return CGPoint(x: x, y: f.minY + Self.header / 2) }
        return CGPoint(x: x, y: f.minY + Self.header + (CGFloat(i) + 0.5) * Self.row)
    }
}

// MARK: - what the canvas shows

/// The canvas's own state: the node picked out (the keys', or a click's), which wires show, whether the picked node's
/// details are open, and which time through a loop the values are from.
@MainActor
@Observable
final class WorkflowGraphState {
    enum Move { case next, previous, down, up, first, last }

    var selected: String?
    var showOrder = true
    var showData = true
    /// the selected node's ports and values
    var details = false
    /// which time through a loop each wire's value is from, from 1; nil: each wire's last
    var pass: Int?
    /// every data wire's value on it; else only the picked node's wires'
    var allValues = false
    /// moved in to a node (a key or a tap), at full size; else the whole graph fits its canvas, as it opens
    var zoomed = false

    init(selected: String? = nil) {
        self.selected = selected
    }

    /// Picks out another node: h/l along the columns left to right (each top to bottom), j/k in its column. It moves in
    /// from the whole graph to the node.
    func move(_ m: Move, in layout: WorkflowGraphLayout) {
        let order = layout.order
        guard !order.isEmpty else { return }
        zoomed = true
        guard let at = selected, let i = order.firstIndex(of: at) else {
            selected = m == .last || m == .previous ? order.last : order.first
            return
        }
        switch m {
        case .next: selected = order[min(order.count - 1, i + 1)]
        case .previous: selected = order[max(0, i - 1)]
        case .first: selected = order.first
        case .last: selected = order.last
        case .down, .up:
            guard let column = layout.columns.first(where: { $0.contains(at) }), let j = column.firstIndex(of: at) else { return }
            selected = column[m == .down ? min(column.count - 1, j + 1) : max(0, j - 1)]
        }
    }

    /// The next or previous time through a loop, within a run's `passes`; past the last, back to each wire's last.
    func step(_ by: Int, passes: Int) {
        guard passes > 1 else { pass = nil; return }
        let now = pass ?? passes
        pass = min(passes, max(1, now + by))
    }
}
