import SwiftUI

// A workflow's graph on a canvas (FLOW-12; the spec is docs/dev/workflow-graph.md): its nodes with their ports, the
// run-order wires solid in the text's colour (black by day), the data wires dashed in their type's colour (dotted when
// a `{{ }}` in a literal made them), a switch for each kind of wire and the types' colour key. A dry run or a run lights
// the path it took, dims what it skipped and puts each data wire's value on it; a loop's values step time by time. A
// node's details list every port: its type, what fills it, and what it carried.
//
// Read-only for now (FLOW-13 edits): on the Mac and the iPad the editor's Make opens on it, with today's step cards a
// switch away (WorkflowMakePage); the iPhone reads it and approves. On the Mac it's the keyboard's (keys.toml's graph.*):
// h/l and j/k move between nodes, Return shows one's details, o and d switch the run-order and the data wires, [ and ]
// step through a loop's times. Shared with the Mac.

extension Workflows {
    /// A node's kind in words: the step's, the trigger's, or the graph's own.
    static func nodeName(_ kind: String) -> String {
        if WorkflowKinds.isTrigger(kind) { return triggerName(String(kind.dropFirst("trigger.".count))) }
        switch kind {
        case "if": return "If"
        case "join": return "Join"
        case "foreach": return "For each"
        case "field": return "Field"
        case "const": return "Value"
        case "template": return "Template"
        default: return stepName(kind)
        }
    }

    static func nodeSymbol(_ kind: String) -> String {
        if WorkflowKinds.isTrigger(kind) { return triggerSymbol(String(kind.dropFirst("trigger.".count))) }
        switch kind {
        case "if": return "arrow.triangle.branch"
        case "join": return "arrow.triangle.merge"
        case "foreach": return "repeat"
        case "call": return "terminal"
        case "field": return "text.magnifyingglass"
        case "const": return "number"
        case "template": return "text.badge.plus"
        default: return stepSymbol(kind)
        }
    }

    /// A value on one line, as a wire's label or a port's: text as it is, a list's items, a record's field count.
    static func value(_ v: JSONValue, cut: Int = 28) -> String {
        let line: String
        switch v {
        case .object(let o): line = o.isEmpty ? "{}" : "{\(o.count) \(o.count == 1 ? "field" : "fields")}"
        case .array(let a): line = "[" + a.map { value($0, cut: cut) }.joined(separator: ", ") + "]"
        case .string(let s): line = name(s)
        default: line = v.display
        }
        return line.count <= cut ? line : String(line.prefix(cut - 1)) + "…"
    }

    /// An outcome in words: Ran, Skipped, Failed, Waiting.
    static func outcome(_ word: String) -> String { word.isEmpty ? "" : word.prefix(1).uppercased() + word.dropFirst() }
}

/// A wire's way across the canvas: a curve from an output on a node's right to an input on another's left; a way back
/// (a loop into a foreach's `next`, or a node in the same column) goes round through the gap between them, or under.
struct WorkflowWireRoute {
    let path: Path
    let end: CGPoint
    /// where its value's label sits
    let mid: CGPoint

    init?(_ w: WorkflowGraph.Wire, in layout: WorkflowGraphLayout) {
        guard let a = layout.anchor(w.from, out: true), let b = layout.anchor(w.to, out: false),
              let fa = layout.placed[w.fromNode]?.frame, let fb = layout.placed[w.toNode]?.frame else { return nil }
        var p = Path()
        p.move(to: a)
        if b.x > a.x + 16 {
            let dx = max(28, (b.x - a.x) / 2)
            let c1 = CGPoint(x: a.x + dx, y: a.y), c2 = CGPoint(x: b.x - dx, y: b.y)
            p.addCurve(to: b, control1: c1, control2: c2)
            mid = CGPoint(x: (a.x + 3 * c1.x + 3 * c2.x + b.x) / 8, y: (a.y + 3 * c1.y + 3 * c2.y + b.y) / 8)
        } else {
            let lane = fb.minY > fa.maxY ? (fa.maxY + fb.minY) / 2
                : fa.minY > fb.maxY ? (fb.maxY + fa.minY) / 2
                : max(fa.maxY, fb.maxY) + 14
            let r: CGFloat = 14
            p.addCurve(to: CGPoint(x: a.x + r, y: lane), control1: CGPoint(x: a.x + 2 * r, y: a.y), control2: CGPoint(x: a.x + 2 * r, y: lane))
            p.addLine(to: CGPoint(x: b.x - r, y: lane))
            p.addCurve(to: b, control1: CGPoint(x: b.x - 2 * r, y: lane), control2: CGPoint(x: b.x - 2 * r, y: b.y))
            mid = CGPoint(x: (a.x + b.x) / 2, y: lane)
        }
        path = p
        end = b
    }
}

/// Where each of the canvas's pieces goes: a node's frame, a label's middle, or the whole canvas (its wires).
private enum GraphSpot: LayoutValueKey {
    enum Spot { case fill, frame(CGRect), center(CGPoint) }
    static let defaultValue = Spot.fill
}

/// The canvas's pieces at their places, at the layout's size.
private struct GraphPlacement: Layout {
    let size: CGSize

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize { size }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        for v in subviews {
            switch v[GraphSpot.self] {
            case .fill: v.place(at: bounds.origin, proposal: ProposedViewSize(size))
            case .frame(let f): v.place(at: CGPoint(x: bounds.minX + f.minX, y: bounds.minY + f.minY), proposal: ProposedViewSize(f.size))
            case .center(let c): v.place(at: CGPoint(x: bounds.minX + c.x, y: bounds.minY + c.y), anchor: .center, proposal: .unspecified)
            }
        }
    }
}

/// The graph drawn: its wires, its nodes, and a run's values on its data wires.
struct WorkflowGraphCanvas: View {
    let graph: WorkflowGraph
    let kinds: WorkflowKinds
    let layout: WorkflowGraphLayout
    var run: WorkflowGraphRun? = nil
    var problems: [WorkflowProblem] = []
    /// an agent's draft: what it added, changed and removed (the graph has its removed nodes and wires put back)
    var diff: WorkflowGraphDiff? = nil
    @Bindable var state: WorkflowGraphState
    /// a node tapped or clicked
    var picked: (String) -> Void = { _ in }

    var body: some View {
        let labels = run.map { Self.labels(graph, kinds: kinds, layout: layout, run: $0, state: state) } ?? []
        GraphPlacement(size: Self.extent(layout, labels)) {
            Canvas { ctx, _ in draw(ctx) }
                .accessibilityHidden(true)
            ForEach(graph.nodes) { n in
                if let placed = layout.placed[n.id] {
                    WorkflowNodeCard(node: n, placed: placed, wired: wired(n.id), outcome: run?.outcome(n.id, pass: state.pass),
                                     traced: run != nil, selected: state.selected == n.id,
                                     problem: problems.contains { !$0.warning && $0.names(node: n.id) },
                                     warned: problems.contains { $0.warning && $0.names(node: n.id) },
                                     mark: diff?.mark(node: n.id))
                        .layoutValue(key: GraphSpot.self, value: .frame(placed.frame))
                        .onTapGesture {
                            state.selected = n.id
                            state.zoomed = true
                            picked(n.id)
                        }
                }
            }
            if state.showData {
                ForEach(labels, id: \.wire) { label in
                    Text(label.text)
                        .font(.caption2.weight(.medium))
                        .lineLimit(1)
                        .padding(.horizontal, 6).padding(.vertical, 2)
                        .background(.background, in: Capsule())
                        .overlay(Capsule().strokeBorder(label.hue, lineWidth: 1.5))
                        .shadow(color: .black.opacity(0.12), radius: 2, y: 1)
                        .layoutValue(key: GraphSpot.self, value: .center(label.at))
                        .accessibilityLabel("\(label.wire): \(label.text)")
                }
            }
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("graph-canvas")
    }

    /// The ports of `id` a wire meets: `in.x`, `out.y`.
    private func wired(_ id: String) -> Set<String> {
        var out = Set<String>()
        for w in graph.wires {
            if w.fromNode == id { out.insert("out." + w.fromPort) }
            if w.toNode == id, !w.derived { out.insert("in." + w.toPort) }
        }
        return out
    }

    struct Label {
        let wire: String
        let text: String
        let at: CGPoint
        let hue: Color

        /// About where it's drawn: caption2 in a capsule, as wide as its text
        var frame: CGRect {
            let w = CGFloat(text.count) * 6.2 + 16, h: CGFloat = 20
            return CGRect(x: at.x - w / 2, y: at.y - h / 2, width: w, height: h)
        }
    }

    /// The data wires' values, the time picked (or their last), each on its wire's middle: the picked node's wires', or
    /// every one's with All values. A data wire a run went along always carried a value, null too (which the generated
    /// client reads as none).
    static func labels(_ graph: WorkflowGraph, kinds: WorkflowKinds, layout: WorkflowGraphLayout, run: WorkflowGraphRun,
                       state: WorkflowGraphState) -> [Label] {
        graph.wires.compactMap { w in
            let touches = state.selected.map { w.fromNode == $0 || w.toNode == $0 } ?? false
            guard w.data, state.allValues || touches, let entry = run.value(w, pass: state.pass),
                  let route = WorkflowWireRoute(w, in: layout) else { return nil }
            // short: a label wider than the gap between two columns covers their ports' names
            return Label(wire: w.key, text: Workflows.value(entry.value ?? .null, cut: 16), at: route.mid,
                         hue: PortHue.of(kinds.type(of: w, in: graph)))
        }
    }

    /// The canvas's size: the nodes', and past them every value label's, so Fit takes in the labels too.
    static func extent(_ layout: WorkflowGraphLayout, _ labels: [Label]) -> CGSize {
        let m = WorkflowGraphLayout.margin / 2
        return CGSize(width: max(layout.size.width, (labels.map(\.frame.maxX).max() ?? 0) + m),
                      height: max(layout.size.height, (labels.map(\.frame.maxY).max() ?? 0) + m))
    }

    private func draw(_ ctx: GraphicsContext) {
        // data under run order, and what the picked node meets over the rest
        let wires = graph.wires.filter { $0.data ? state.showData : state.showOrder }
            .sorted { a, b in (a.data ? 0 : 1, touches(a) ? 1 : 0) < (b.data ? 0 : 1, touches(b) ? 1 : 0) }
        for w in wires {
            guard let route = WorkflowWireRoute(w, in: layout) else { continue }
            let lit = run.map { $0.carried(w) } ?? true
            let bad = problems.contains { !$0.warning && $0.names(w) }
            let mark = diff?.mark(w)
            // a draft's: added green, removed red and struck through; the rest as they are
            let hue: Color = bad || mark == .removed ? Tone.needsYou : mark == .added ? Tone.done
                : w.data ? PortHue.of(kinds.type(of: w, in: graph)) : .primary
            var style = StrokeStyle(lineWidth: w.data ? 1.5 : 2, lineCap: .round, lineJoin: .round)
            if w.data { style.dash = w.derived ? [1, 4] : [6, 4] }
            if mark == .removed { style.dash = [3, 4] }
            if touches(w) || (run != nil && lit) || mark == .added { style.lineWidth += 1 }
            let shade = GraphicsContext.Shading.color(hue.opacity(!lit ? 0.2 : mark == .removed ? 0.7 : 1))
            ctx.stroke(route.path, with: shade, style: style)
            if mark == .removed {
                // a stroke across its middle
                var strike = Path()
                strike.move(to: CGPoint(x: route.mid.x - 5, y: route.mid.y + 6))
                strike.addLine(to: CGPoint(x: route.mid.x + 5, y: route.mid.y - 6))
                ctx.stroke(strike, with: .color(Tone.needsYou), style: StrokeStyle(lineWidth: 2, lineCap: .round))
            }
            if !w.data {
                var head = Path()
                head.move(to: route.end)
                head.addLine(to: CGPoint(x: route.end.x - 8, y: route.end.y - 4.5))
                head.addLine(to: CGPoint(x: route.end.x - 8, y: route.end.y + 4.5))
                head.closeSubpath()
                ctx.fill(head, with: shade)
            }
        }
    }

    private func touches(_ w: WorkflowGraph.Wire) -> Bool {
        guard let s = state.selected else { return false }
        return w.fromNode == s || w.toNode == s
    }
}

/// One node: its kind and id in the header, its run-order input and first exit on the header's edges, its other ports
/// as rows (inputs left, with what fills them; outputs right), each port a dot on the edge: a square for run order, a
/// circle in its type's colour for data (hollow for a who-port, which takes only a handle written in the file).
struct WorkflowNodeCard: View {
    let node: WorkflowGraph.Node
    let placed: WorkflowGraphLayout.Placed
    /// the ports a wire meets (`in.x`, `out.y`)
    var wired: Set<String> = []
    /// in a run, how it went; nil: not reached (or no run shown)
    var outcome: String? = nil
    /// a run is shown: what it didn't reach steps back
    var traced = false
    var selected = false
    /// an error core found in it: it can't be saved so
    var problem = false
    /// a warning: it saves, and core says why it may not do what it seems to
    var warned = false
    /// an agent's draft added it, changed it or removed it
    var mark: WorkflowGraphDiff.Mark? = nil

    private typealias L = WorkflowGraphLayout

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            header
            ForEach(0..<rows, id: \.self) { i in
                HStack(spacing: Space.xs) {
                    if i < placed.left.count { inputRow(placed.left[i]) }
                    else if i == placed.left.count, placed.hidden > 0 {
                        Text("+\(placed.hidden) more").foregroundStyle(.tertiary)
                    }
                    Spacer(minLength: Space.xs)
                    if i < placed.right.count {
                        Text(placed.right[i].name).foregroundStyle(placed.right[i].unknown ? Tone.needsYou : .secondary)
                            .lineLimit(1).layoutPriority(1)
                    }
                }
                .font(.caption)
                .padding(.horizontal, Space.m)
                .frame(height: L.row)
            }
            Spacer(minLength: 0)
        }
        .frame(width: placed.frame.width, height: placed.frame.height, alignment: .topLeading)
        .background {
            ZStack {
                RoundedRectangle(cornerRadius: Radius.card).fill(.background)
                RoundedRectangle(cornerRadius: Radius.card).fill(tint.opacity(Fill.card))
            }
        }
        .overlay(RoundedRectangle(cornerRadius: Radius.card).strokeBorder(edge, style: StrokeStyle(
            lineWidth: selected || problem || outcome == "failed" || mark != nil ? 2 : 1, dash: mark == .removed ? [5, 3] : [])))
        .overlay(alignment: .topLeading) { dots }
        .opacity(traced && (outcome == nil || outcome == "skipped") ? 0.45 : mark == .removed ? 0.6 : 1)
        .contentShape(RoundedRectangle(cornerRadius: Radius.card))
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(words)
        .accessibilityAddTraits(selected ? [.isSelected, .isButton] : .isButton)
        .accessibilityIdentifier("graph-node-\(node.id)")
    }

    private var rows: Int { max(placed.left.count + (placed.hidden > 0 ? 1 : 0), placed.right.count) }

    private var header: some View {
        HStack(spacing: Space.xs) {
            Image(systemName: Workflows.nodeSymbol(node.kind)).foregroundStyle(tint).frame(width: 18)
            Text(Workflows.nodeName(node.kind)).font(.callout.weight(.semibold)).lineLimit(1)
                .strikethrough(mark == .removed)
            Text(node.id).font(.caption.monospaced()).foregroundStyle(.secondary).lineLimit(1)
                .strikethrough(mark == .removed)
            Spacer(minLength: 0)
            if let mark { WorkflowDiffMark(mark: mark) }
            if let outcome, traced { badge(outcome) }
        }
        .padding(.horizontal, Space.m)
        .frame(height: L.header)
    }

    @ViewBuilder private func badge(_ outcome: String) -> some View {
        switch outcome {
        case "ran": Image(systemName: "checkmark").foregroundStyle(Tone.done).fontWeight(.bold)
        case "failed": Image(systemName: "xmark").foregroundStyle(Tone.needsYou).fontWeight(.bold)
        case "waiting": Image(systemName: "clock").foregroundStyle(Tone.warm)
        case "skipped": Text("skipped").font(.caption2).foregroundStyle(.secondary)
        default: Text(outcome).font(.caption2).foregroundStyle(.secondary)
        }
    }

    private func inputRow(_ p: WorkflowPort) -> some View {
        HStack(spacing: Space.xs) {
            Text(p.name).foregroundStyle(p.unknown ? Tone.needsYou : .primary).lineLimit(1)
            if let v = node.with[p.name] {
                Text(Workflows.value(v, cut: 22)).foregroundStyle(.secondary).lineLimit(1).truncationMode(.tail)
            }
        }
    }

    /// The node's look by what it does: a trigger the accent, flow (if, join, for each) warm, pure data neutral.
    private var tint: Color {
        if WorkflowKinds.isTrigger(node.kind) { return Tone.working }
        if ["if", "join", "foreach"].contains(node.kind) { return Tone.warm }
        return .secondary
    }

    private var edge: Color {
        if problem || outcome == "failed" { return Tone.needsYou }
        if selected { return Tone.working }
        if let mark { return WorkflowDiffMark.hue(mark) }
        if warned || (outcome == "waiting" && traced) { return Tone.warm }
        return Color.secondary.opacity(Fill.edge)
    }

    /// The ports' dots on the card's edges, where the wires meet them.
    private var dots: some View {
        ZStack(alignment: .topLeading) {
            if let i = placed.headIn { dot(nil, order: true, x: 0, y: L.header / 2, wired: wired.contains("in." + i)) }
            if let o = placed.headOut { dot(nil, order: true, x: placed.frame.width, y: L.header / 2, wired: wired.contains("out." + o)) }
            ForEach(Array(placed.left.enumerated()), id: \.offset) { i, p in
                dot(p, order: p.order, x: 0, y: L.header + (CGFloat(i) + 0.5) * L.row, wired: wired.contains("in." + p.name))
            }
            ForEach(Array(placed.right.enumerated()), id: \.offset) { i, p in
                dot(p, order: p.order, x: placed.frame.width, y: L.header + (CGFloat(i) + 0.5) * L.row, wired: wired.contains("out." + p.name))
            }
        }
        .allowsHitTesting(false)
    }

    private func dot(_ p: WorkflowPort?, order: Bool, x: CGFloat, y: CGFloat, wired: Bool) -> some View {
        let hue: Color = p?.unknown == true ? Tone.needsYou : order ? .primary : PortHue.of(p?.type ?? "any")
        return Group {
            if order {
                RoundedRectangle(cornerRadius: 1.5).fill(hue).frame(width: 7, height: 7)
            } else if p?.literalOnly == true {
                Circle().strokeBorder(hue, lineWidth: 1.5).background(Circle().fill(.background)).frame(width: 8, height: 8)
            } else {
                Circle().fill(wired ? hue : hue.opacity(0.45)).frame(width: 8, height: 8)
            }
        }
        .position(x: x, y: y)
    }

    /// What VoiceOver says: "Post p, ran. channel #eng. text Daily check at {{ t.at }}".
    private var words: String {
        var parts = ["\(Workflows.nodeName(node.kind)) \(node.id)"]
        if traced { parts[0] += ", " + (outcome.map(Workflows.outcome) ?? "not reached").lowercased() }
        if problem { parts.append("has a problem") } else if warned { parts.append("has a warning") }
        if let mark { parts.append(WorkflowDiffMark.words(mark) + " in the draft") }
        for p in placed.left where !p.order {
            parts.append([p.name, p.type, node.with[p.name].map { Workflows.value($0, cut: 60) }].compactMap { $0 }.joined(separator: " "))
        }
        return parts.joined(separator: ". ")
    }
}

/// A draft's mark on a node or a line: + added (green), ~ changed (amber), − removed (red).
struct WorkflowDiffMark: View {
    let mark: WorkflowGraphDiff.Mark

    static func hue(_ m: WorkflowGraphDiff.Mark) -> Color {
        switch m {
        case .added: Tone.done
        case .changed: Tone.warm
        case .removed: Tone.needsYou
        }
    }

    static func sign(_ m: WorkflowGraphDiff.Mark) -> String {
        switch m {
        case .added: "+"
        case .changed: "~"
        case .removed: "−"
        }
    }

    static func words(_ m: WorkflowGraphDiff.Mark) -> String {
        switch m {
        case .added: "added"
        case .changed: "changed"
        case .removed: "removed"
        }
    }

    var body: some View {
        Text(Self.sign(mark)).font(.caption.weight(.heavy).monospaced())
            .foregroundStyle(Tone.ink)
            .frame(width: 16, height: 16)
            .background(Self.hue(mark), in: Circle())
            .accessibilityLabel(Self.words(mark))
    }
}

/// An agent's draft as a list (spec section 10): each node added, changed (and what moved, against the revision that
/// runs) and removed, then each wire added and removed, as core's `diff` has them.
struct WorkflowGraphDiffList: View {
    let diff: WorkflowGraphDiff
    /// the revision that runs: what a changed node was
    var was: WorkflowGraph? = nil

    struct Line: Identifiable, Equatable {
        let id: String
        let mark: WorkflowGraphDiff.Mark
        let text: String
    }

    /// "+ node big (If)", "~ node sev (Field): its literals changed: path", "− node w (Wake an agent)", "+ wire i.true → n.in"
    static func lines(_ diff: WorkflowGraphDiff, was: WorkflowGraph?) -> [Line] {
        func node(_ n: WorkflowGraph.Node) -> String { "node \(n.id) (\(Workflows.nodeName(n.kind)))" }
        func wire(_ w: WorkflowGraph.Wire) -> String { "wire \(w.from) → \(w.to)" + (w.data ? "" : ", run order") }
        return diff.nodesAdded.map { Line(id: "+n" + $0.id, mark: .added, text: node($0)) }
            + diff.nodesChanged.map { n in
                Line(id: "~n" + n.id, mark: .changed, text: node(n) + ": " + WorkflowGraphDiff.change(n, from: was?.node(n.id)))
            }
            + diff.nodesRemoved.map { Line(id: "-n" + $0.id, mark: .removed, text: node($0)) }
            + diff.wiresAdded.map { Line(id: "+w" + $0.from + ">" + $0.to, mark: .added, text: wire($0)) }
            + diff.wiresRemoved.map { Line(id: "-w" + $0.from + ">" + $0.to, mark: .removed, text: wire($0)) }
    }

    var body: some View {
        VStack(alignment: .leading, spacing: Space.xs) {
            Text(diff.summary).font(.callout).foregroundStyle(.secondary)
                .accessibilityIdentifier("workflow-diff-summary")
            ForEach(Self.lines(diff, was: was)) { line in
                HStack(alignment: .firstTextBaseline, spacing: Space.s) {
                    WorkflowDiffMark(mark: line.mark)
                    Text(line.text).font(.callout).strikethrough(line.mark == .removed)
                        .fixedSize(horizontal: false, vertical: true)
                }
                .accessibilityElement(children: .combine)
                .accessibilityIdentifier("workflow-diff-\(line.id)")
            }
        }
        .textSelection(.enabled)
        .accessibilityIdentifier("workflow-graph-diff")
    }
}

/// Above the canvas: a switch for each kind of wire, the types' colour key, and with a loop's run, which time it shows.
struct WorkflowGraphBar: View {
    let graph: WorkflowGraph
    let kinds: WorkflowKinds
    var run: WorkflowGraphRun? = nil
    var diff: WorkflowGraphDiff? = nil
    @Bindable var state: WorkflowGraphState

    var body: some View {
        WorkflowFlow(spacing: Space.s) {
            wireSwitch("Run order", on: $state.showOrder, data: false, key: "graph.order_wires")
                .accessibilityIdentifier("graph-show-order")
            wireSwitch("Data", on: $state.showData, data: true, key: "graph.data_wires")
                .accessibilityIdentifier("graph-show-data")
            ForEach(types, id: \.self) { t in
                HStack(spacing: 4) {
                    Circle().fill(PortHue.of(t)).frame(width: 8, height: 8)
                    Text(t).font(.caption).foregroundStyle(.secondary)
                }
                .accessibilityElement(children: .combine)
            }
            if graph.wires.contains(where: \.derived) {
                HStack(spacing: 4) {
                    WireSample(data: true, derived: true).frame(width: 22, height: 8)
                    Text("from {{ }}").font(.caption).foregroundStyle(.secondary)
                }
                .accessibilityElement(children: .combine)
            }
            if diff != nil {
                ForEach([WorkflowGraphDiff.Mark.added, .changed, .removed], id: \.self) { m in
                    HStack(spacing: 4) {
                        WorkflowDiffMark(mark: m)
                        Text(WorkflowDiffMark.words(m)).font(.caption).foregroundStyle(.secondary)
                    }
                    .accessibilityElement(children: .combine)
                }
            }
            if run != nil {
                chip("All values", on: state.allValues, key: "graph.all_values") { state.allValues.toggle() }
                    .accessibilityIdentifier("graph-all-values")
            }
            if let run, run.passes(in: graph) > 1 { passes(run.passes(in: graph)) }
            if state.zoomed {
                Button { state.zoomed = false } label: { Label("Fit", systemImage: "arrow.down.right.and.arrow.up.left") }
                    .buttonStyle(.borderless).font(.caption)
                    #if os(macOS)
                    .help(Keys.shared.hint("The whole graph in view", "graph.fit"))
                    #endif
                    .accessibilityIdentifier("graph-fit")
            }
        }
        .accessibilityIdentifier("graph-bar")
    }

    private func chip(_ title: String, on: Bool, key: String, _ act: @escaping () -> Void) -> some View {
        Button(action: act) {
            Text(title).font(.caption.weight(.medium))
                .padding(.horizontal, Space.s).padding(.vertical, 3)
                .background(on ? Tone.working.opacity(Fill.chip) : .clear, in: Capsule())
                .overlay(Capsule().strokeBorder(Color.secondary.opacity(Fill.edge)))
        }
        .buttonStyle(.plain)
        .accessibilityAddTraits(on ? .isSelected : [])
        #if os(macOS)
        .help(Keys.shared.hint(on ? "Only the picked node's wires' values" : "Every wire's value", key))
        #endif
    }

    /// The types this graph's data ports carry, in the key's order.
    private var types: [String] {
        var used = Set<String>()
        for n in graph.nodes { for p in kinds.ports(of: n, in: graph) where !p.order && !p.type.isEmpty { used.insert(p.type) } }
        return PortHue.types.filter(used.contains) + used.subtracting(PortHue.types).sorted()
    }

    private func wireSwitch(_ title: String, on: Binding<Bool>, data: Bool, key: String) -> some View {
        Button { on.wrappedValue.toggle() } label: {
            HStack(spacing: Space.xs) {
                WireSample(data: data).frame(width: 22, height: 8).opacity(on.wrappedValue ? 1 : 0.3)
                Text(title).font(.caption.weight(.medium))
            }
            .padding(.horizontal, Space.s).padding(.vertical, 3)
            .background(on.wrappedValue ? Tone.working.opacity(Fill.chip) : .clear, in: Capsule())
            .overlay(Capsule().strokeBorder(Color.secondary.opacity(Fill.edge)))
        }
        .buttonStyle(.plain)
        .accessibilityAddTraits(on.wrappedValue ? .isSelected : [])
        .accessibilityLabel("\(title) wires")
        .accessibilityValue(on.wrappedValue ? "shown" : "hidden")
        #if os(macOS)
        .help(Keys.shared.hint(on.wrappedValue ? "Hide the \(title.lowercased()) wires" : "Show the \(title.lowercased()) wires", key))
        #endif
    }

    private func passes(_ count: Int) -> some View {
        HStack(spacing: Space.xs) {
            Button { state.step(-1, passes: count) } label: { Image(systemName: "chevron.left") }
                .disabled((state.pass ?? count) <= 1)
                .accessibilityLabel("The time before")
            Text("Time \(state.pass ?? count) of \(count)").font(.caption.monospacedDigit())
                .accessibilityIdentifier("graph-pass")
            Button { state.step(1, passes: count) } label: { Image(systemName: "chevron.right") }
                .disabled((state.pass ?? count) >= count)
                .accessibilityLabel("The next time")
        }
        .buttonStyle(.borderless)
        #if os(macOS)
        .help(Keys.shared.hint("Each time through the loop", "graph.next_pass"))
        #endif
    }
}

/// A short line as a wire of that kind is drawn: solid, dashed, or dotted for one a `{{ }}` made.
private struct WireSample: View {
    var data: Bool
    var derived = false

    var body: some View {
        Canvas { ctx, size in
            var p = Path()
            p.move(to: CGPoint(x: 1, y: size.height / 2))
            p.addLine(to: CGPoint(x: size.width - 1, y: size.height / 2))
            let dash: [CGFloat] = data ? (derived ? [1, 3] : [4, 3]) : []
            ctx.stroke(p, with: .color(data ? .secondary : .primary), style: StrokeStyle(lineWidth: data ? 1.5 : 2, lineCap: .round, dash: dash))
        }
        .accessibilityHidden(true)
    }
}

/// The picked node's details: what it is, its problems with their fixes, then each port: its type in words, what fills
/// it (a literal, a wire from another node's output, a `{{ }}`), and in a run what it carried, each time in a loop.
struct WorkflowNodeDetails: View {
    let node: WorkflowGraph.Node
    let graph: WorkflowGraph
    let kinds: WorkflowKinds
    var run: WorkflowGraphRun? = nil
    var problems: [WorkflowProblem] = []
    var pass: Int? = nil
    /// in an agent's draft: what it did to this node, and the revision that runs (what a changed node was)
    var mark: WorkflowGraphDiff.Mark? = nil
    var was: WorkflowGraph? = nil

    var body: some View {
        VStack(alignment: .leading, spacing: Space.s) {
            HStack(spacing: Space.s) {
                Image(systemName: Workflows.nodeSymbol(node.kind)).foregroundStyle(Tone.working)
                Text(Workflows.nodeName(node.kind)).font(.headline)
                Text(node.id).font(.callout.monospaced()).foregroundStyle(.secondary)
                Spacer(minLength: 0)
                if let o = run?.outcome(node.id, pass: pass) { Text(Workflows.outcome(o)).font(.callout).foregroundStyle(.secondary) }
            }
            if let help = kinds[node.kind]?.help, !help.isEmpty { Text(help).font(.callout).foregroundStyle(.secondary) }
            if let mark {
                HStack(alignment: .firstTextBaseline, spacing: Space.xs) {
                    WorkflowDiffMark(mark: mark)
                    Text(mark == .changed ? "Changed in the draft: " + WorkflowGraphDiff.change(node, from: was?.node(node.id))
                         : mark == .added ? "Added in the draft" : "Removed in the draft: the revision that runs has it")
                        .font(.callout).foregroundStyle(WorkflowDiffMark.hue(mark))
                }
                .accessibilityIdentifier("graph-details-mark")
            }
            ForEach(Array(problems.enumerated()), id: \.offset) { _, p in
                VStack(alignment: .leading, spacing: 2) {
                    Label(p.message, systemImage: p.warning ? "exclamationmark.triangle" : "exclamationmark.circle")
                        .foregroundStyle(p.warning ? Tone.warm : Tone.needsYou)
                    if !p.fix.isEmpty { Text(p.fix).foregroundStyle(.secondary) }
                }
                .font(.callout)
            }
            let ports = kinds.ports(of: node, in: graph)
            section("In", ports.filter { !$0.out })
            section("Out", ports.filter(\.out))
            let unknown = node.with.keys.filter { k in !ports.contains { !$0.out && $0.name == k } }.sorted()
            if !unknown.isEmpty {
                Text("Fields its kind hasn't: \(unknown.joined(separator: ", "))").font(.caption).foregroundStyle(Tone.needsYou)
            }
        }
        .textSelection(.enabled)
        .accessibilityIdentifier("graph-details")
    }

    @ViewBuilder private func section(_ title: String, _ ports: [WorkflowPort]) -> some View {
        if !ports.isEmpty {
            Text(title).font(.caption.weight(.semibold)).foregroundStyle(.secondary).padding(.top, Space.xs)
            ForEach(ports) { p in row(p) }
        }
    }

    private func row(_ p: WorkflowPort) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            HStack(alignment: .firstTextBaseline, spacing: Space.xs) {
                if p.order {
                    RoundedRectangle(cornerRadius: 1.5).fill(.primary).frame(width: 7, height: 7)
                } else {
                    Circle().fill(PortHue.of(p.type)).frame(width: 8, height: 8)
                }
                Text(p.name).font(.callout.monospaced().weight(.medium))
                Text(kind(p)).font(.caption).foregroundStyle(.secondary)
            }
            ForEach(Array(fills(p).enumerated()), id: \.offset) { _, line in
                Text(WorkflowValueLinks.linked(line, handle: p.type == "handle"))
                    .font(.callout).foregroundStyle(.secondary).padding(.leading, 14)
            }
        }
        .accessibilityElement(children: .combine)
        .accessibilityIdentifier("graph-port-\(p.id)")
    }

    /// "text, required", "handle, a handle written here only", "run order"
    private func kind(_ p: WorkflowPort) -> String {
        var parts = [p.order ? "run order" : p.type.isEmpty ? "any" : p.type]
        if p.required, !p.out { parts.append("required") }
        if p.literalOnly { parts.append("a handle written here only") }
        if p.unknown { parts.append("not a port of \(Workflows.nodeName(node.kind))") }
        return parts.joined(separator: ", ")
    }

    /// What fills it, and what it carried.
    private func fills(_ p: WorkflowPort) -> [String] {
        var out: [String] = []
        let end = "\(node.id).\(p.name)"
        if !p.out, let v = node.with[p.name] { out.append("= " + Workflows.value(v, cut: 200)) }
        let wires = graph.wires.filter { p.out ? $0.from == end : $0.to == end }
        for w in wires {
            let other = p.out ? w.to : w.from
            var line = p.out ? "→ \(other)" : (w.derived ? "{{ \(other) }}" : "← \(other)")
            if let run {
                let values = w.data ? run.values(w).map { ($0.iteration, $0.value ?? .null) } : []
                if values.count > 1 {
                    line += ": " + values.map { "\($0.0 == pass ? "▸" : "")\($0.0): \(Workflows.value($0.1, cut: 40))" }.joined(separator: " · ")
                } else if let v = values.first {
                    line += ": " + Workflows.value(v.1, cut: 120)
                } else if !w.data {
                    line += run.carried(w) ? " · went" : " · not taken"
                }
            }
            out.append(line)
        }
        if out.isEmpty, !p.out, !p.order { out.append(p.required ? "empty" : "not filled") }
        return out
    }
}

/// The canvas with its bar above and the picked node's details beside it (or under it, where there's no room), in a
/// box that scrolls both ways. On the Mac it takes the keys when it's clicked, or asked to (`focusAsk`).
struct WorkflowGraphPanel: View {
    let graph: WorkflowGraph
    let kinds: WorkflowKinds
    /// where the workflow's layout record puts its nodes
    var saved: [String: CGPoint] = [:]
    var run: WorkflowGraphRun? = nil
    var problems: [WorkflowProblem] = []
    /// an agent's draft against the revision that runs (`was`): its marks, its removed nodes and wires put back
    var diff: WorkflowGraphDiff? = nil
    var was: WorkflowGraph? = nil
    @Bindable var state: WorkflowGraphState
    /// the keys go to the graph each time this changes
    var focusAsk = 0
    /// the details beside the canvas (the Mac and the iPad), else under it (the iPhone)
    var beside = true
    var maxHeight: CGFloat = 440
    /// it took the keys, or let them go
    var keys: (Bool) -> Void = { _ in }
    /// it takes the keys as it shows (⌥⌘G brought it back)
    var keysOnShow = false
    @FocusState private var focused: Bool
    /// the panel's width, as laid out: under 720 pt the details go under the canvas, which keeps its room
    @State private var width: CGFloat = 0
    /// the canvas's own width, which the whole graph fits as it opens
    @State private var canvasWidth: CGFloat = 0
    /// moved in: full size, or what a pinch made it on the iPad and the iPhone
    @State private var zoom: CGFloat = 1
    @State private var pinch: CGFloat = 1
    /// the inspector's column beside the canvas
    static let inspector: CGFloat = 300
    #if os(iOS)
    /// a phone's width (or an iPad's narrow window): the details go under the canvas
    @Environment(\.horizontalSizeClass) private var sizeClass
    private var side: Bool { beside && sizeClass != .compact && (width == 0 || width >= 720) }
    #else
    private var side: Bool { beside && (width == 0 || width >= 720) }
    #endif

    /// The canvas's size: the nodes', and the value labels' past them (Fit takes them in).
    private func size(_ layout: WorkflowGraphLayout) -> CGSize {
        WorkflowGraphCanvas.extent(layout, run.map { WorkflowGraphCanvas.labels(drawn, kinds: kinds, layout: layout, run: $0, state: state) } ?? [])
    }

    /// The whole graph in the canvas (never past full size), or moved in.
    private func scale(_ layout: WorkflowGraphLayout) -> CGFloat {
        if state.zoomed { return min(1.5, max(0.3, zoom * pinch)) }
        let size = size(layout)
        guard canvasWidth > 0, size.width > 0 else { return 1 }
        return max(0.3, min(1, (canvasWidth - 2) / size.width, maxHeight / size.height))
    }

    var body: some View {
        let layout = WorkflowGraphLayout.make(drawn, kinds: kinds, saved: saved)
        VStack(alignment: .leading, spacing: Space.s) {
            WorkflowGraphBar(graph: drawn, kinds: kinds, run: run, diff: diff, state: state)
            if side {
                HStack(alignment: .top, spacing: Space.m) {
                    canvas(layout)
                    Group {
                        if let node = shownNode { details(node) } else { inspectorEmpty }
                    }
                    .frame(width: Self.inspector)
                }
            } else {
                canvas(layout)
                if let node = shownNode { details(node) }
            }
            #if os(macOS)
            if focused {
                Text(hints).font(.caption).foregroundStyle(.secondary).accessibilityIdentifier("graph-hints")
            }
            #endif
        }
        .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { width = $0 }
        .onChange(of: focused) { _, now in keys(now) }
        .onChange(of: seen, initial: true) { _, now in if WorkflowGraphProbe.on { WorkflowGraphProbe.seen = now } }
        .onDisappear {
            keys(false)
            if WorkflowGraphProbe.on, WorkflowGraphProbe.seen == seen { WorkflowGraphProbe.seen = nil }
        }
    }

    /// the graph drawn: a draft's with what it removed put back
    private var drawn: WorkflowGraph { diff?.drawn(over: graph) ?? graph }

    private var seen: WorkflowGraphProbe.Seen {
        .init(nodes: graph.nodes.count, selected: state.selected, details: state.details, showOrder: state.showOrder,
              showData: state.showData, pass: state.pass, passes: run?.passes(in: drawn) ?? 0, traced: run != nil, keys: focused,
              zoomed: state.zoomed, allValues: state.allValues,
              marks: diff.map { d in drawn.nodes.reduce(into: [String: Int]()) { counts, n in
                  if let m = d.mark(node: n.id) { counts[WorkflowDiffMark.words(m), default: 0] += 1 }
              } } ?? [:])
    }

    /// The inspector's column with no node in it: what goes there, and how.
    private var inspectorEmpty: some View {
        VStack(alignment: .leading, spacing: Space.xs) {
            Text("Pick a node").font(.headline)
            Text("Its ports show here: each one's type, what fills it, and in a run what it carried.")
                .font(.callout).foregroundStyle(.secondary)
            #if os(macOS)
            Text("\(Keys.shared.symbols("workflows.graph")) gives the graph the keys, then \(Keys.shared.symbols("graph.details")).")
                .font(.caption).foregroundStyle(.tertiary)
            #endif
        }
        .padding(Space.m)
        .frame(maxWidth: .infinity, alignment: .leading)
        .overlay(RoundedRectangle(cornerRadius: Radius.card).strokeBorder(Color.secondary.opacity(Fill.edge), style: StrokeStyle(lineWidth: 1, dash: [4, 3])))
        .accessibilityIdentifier("graph-inspector-empty")
    }

    private var shownNode: WorkflowGraph.Node? {
        guard state.details, let id = state.selected else { return nil }
        return drawn.node(id)
    }

    private func canvas(_ layout: WorkflowGraphLayout) -> some View {
        ScrollViewReader { proxy in
            ScrollView([.horizontal, .vertical]) {
                ZStack(alignment: .topLeading) {
                    WorkflowGraphCanvas(graph: drawn, kinds: kinds, layout: layout, run: run, problems: problems, diff: diff, state: state) { _ in
                        state.details = true
                        #if os(macOS)
                        focused = true
                        #endif
                    }
                    .scaleEffect(scale(layout), anchor: .topLeading)
                    .frame(width: size(layout).width * scale(layout), height: size(layout).height * scale(layout), alignment: .topLeading)
                    // where each node is at this scale, for scrolling to it (a scale moves no frames)
                    ForEach(layout.order, id: \.self) { id in
                        if let f = layout.placed[id]?.frame {
                            Color.clear.frame(width: f.width * scale(layout), height: f.height * scale(layout)).id("node-" + id)
                                .padding(.leading, f.minX * scale(layout)).padding(.top, f.minY * scale(layout))
                                .allowsHitTesting(false)
                                .accessibilityHidden(true)
                        }
                    }
                }
            }
            .frame(height: min(size(layout).height * scale(layout), maxHeight))
            #if os(iOS)
            .simultaneousGesture(MagnifyGesture()
                .onChanged { g in
                    if !state.zoomed { zoom = scale(layout); state.zoomed = true }
                    pinch = g.magnification
                }
                .onEnded { _ in
                    zoom = min(1.5, max(0.3, zoom * pinch))
                    pinch = 1
                })
            #endif
            .frame(maxWidth: .infinity, alignment: .leading)
            .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { canvasWidth = $0 }
            .background(.background.opacity(0.6), in: RoundedRectangle(cornerRadius: Radius.card))
            .overlay(RoundedRectangle(cornerRadius: Radius.card).strokeBorder(focused ? Tone.working : Color.secondary.opacity(Fill.edge)))
            #if os(macOS)
            .focusable()
            .focusEffectDisabled()
            .focused($focused)
            .onKeyPress(phases: [.down, .repeat]) { _ in key(layout) }
            #endif
            .onChange(of: state.selected) { _, id in
                guard let id else { return }
                // moved in this time: the scroll waits for the new size to be laid out
                Task { @MainActor in
                    await Task.yield()
                    withAnimation(.snappy(duration: 0.2)) { proxy.scrollTo("node-" + id, anchor: .center) }
                }
            }
            .onChange(of: state.zoomed) { _, now in if !now { zoom = 1 } }
            .onChange(of: focusAsk) { _, _ in
                focused = true
                if state.selected == nil { state.move(.first, in: layout) }
            }
            .onAppear {
                guard keysOnShow else { return }
                if state.selected == nil { state.move(.first, in: layout) }
                Task { @MainActor in focused = true }                 // once it's in its window
            }
        }
    }

    private func details(_ node: WorkflowGraph.Node) -> some View {
        WorkflowNodeDetails(node: node, graph: drawn, kinds: kinds, run: run,
                            problems: problems.filter { $0.names(node: node.id) }, pass: state.pass,
                            mark: diff?.mark(node: node.id), was: was)
            .padding(Space.m)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(.background.opacity(0.7), in: RoundedRectangle(cornerRadius: Radius.card))
            .overlay(RoundedRectangle(cornerRadius: Radius.card).strokeBorder(Color.secondary.opacity(Fill.edge)))
    }

    #if os(macOS)
    private var hints: String {
        [("graph.next", "next node"), ("graph.down", "below"), ("graph.details", "ports and values"),
         ("graph.order_wires", "run order"), ("graph.data_wires", "data")]
            .map { "\(Keys.shared.symbols($0.0)) \($0.1)" }.joined(separator: " · ")
    }

    /// keys.toml's graph.*, while the canvas has the keys.
    private func key(_ layout: WorkflowGraphLayout) -> KeyPress.Result {
        switch Keys.shared.pressed(in: "graph") {
        case .act("graph.next"): state.move(.next, in: layout)
        case .act("graph.previous"): state.move(.previous, in: layout)
        case .act("graph.down"): state.move(.down, in: layout)
        case .act("graph.up"): state.move(.up, in: layout)
        case .act("graph.first"): state.move(.first, in: layout)
        case .act("graph.last"): state.move(.last, in: layout)
        case .act("graph.details"):
            if state.selected == nil { state.move(.first, in: layout) }
            state.details.toggle()
        case .act("graph.order_wires"): state.showOrder.toggle()
        case .act("graph.data_wires"): state.showData.toggle()
        case .act("graph.next_pass"): state.step(1, passes: run?.passes(in: drawn) ?? 0)
        case .act("graph.previous_pass"): state.step(-1, passes: run?.passes(in: drawn) ?? 0)
        case .act("graph.all_values"): state.allValues.toggle()
        case .act("graph.fit"): state.zoomed = false
        case .act, .pass: return .ignored
        case .hold: return .handled
        }
        return .handled
    }
    #endif
}

/// What keys-smoke reads of the graph on screen, since it has no accessibility tree: the last panel drawn, its picked
/// node, its wires, its details, the time through a loop, and whether it has the keys. Only while `on`.
@MainActor enum WorkflowGraphProbe {
    struct Seen: Equatable {
        var nodes: Int
        var selected: String?
        var details: Bool
        var showOrder: Bool
        var showData: Bool
        var pass: Int?
        var passes: Int
        var traced: Bool
        var keys: Bool
        var zoomed: Bool
        var allValues: Bool
        /// a draft's nodes by their mark: added, changed, removed
        var marks: [String: Int] = [:]
    }

    static var on = false
    static var seen: Seen?
}

/// What a node's details name opens it (MB-660): a run, a post, a thread, a call, a job, a terminal, a pane or an
/// approval by its id, someone by their @handle, and a handle field's value as written ("= james").
enum WorkflowValueLinks {
    static func linked(_ line: String, handle: Bool = false) -> AttributedString {
        var names: [(name: String, url: URL?)] = []
        for m in line.matches(of: /\b(run|post|thr|call|job|term|pane|apr)_\d+\b/) {
            let id = String(m.output.0)
            if let url = url(id) { names.append((id, url)) }
        }
        for m in line.matches(of: /@[A-Za-z0-9][A-Za-z0-9_-]*/) { names.append((String(m.output), Ref.member(String(m.output)))) }
        if handle, line.hasPrefix("= ") {
            let value = line.dropFirst(2).trimmingCharacters(in: .whitespaces)
            if !value.isEmpty, !value.hasPrefix("@"), value.wholeMatch(of: /[A-Za-z0-9][A-Za-z0-9_-]*/) != nil {
                names.append((value, Ref.member(value)))
            }
        }
        let at = { (n: String) in line.range(of: n)?.lowerBound ?? line.endIndex }
        return RefLinks.linked(line, names.sorted { at($0.name) < at($1.name) })
    }

    /// an id's address, as the board's links have them (thread 22629 [22754])
    static func url(_ id: String) -> URL? {
        guard let cut = id.firstIndex(of: "_"), let n = Int(id[id.index(after: cut)...]) else { return nil }
        switch id[..<cut] {
        case "run": return Ref.run(id)
        case "post": return URL(string: "pointman://message/\(n)")
        case "thr": return Ref.thread(n)
        case "call": return Ref.call(id)
        case "term": return Ref.terminal(id)
        case "pane": return Ref.pane(id)
        case "job": return Ref.job(id)
        case "apr": return Ref.approval(id)
        default: return nil
        }
    }
}
