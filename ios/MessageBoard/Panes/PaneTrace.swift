import Foundation

// The waterfall block (docs/dev/panes.md, "The waterfall block"; EXT-53, James 17979 [18056]): agents' work as a
// live trace, decoded by PaneBlocks.swift and drawn by PaneTraceView.swift. This is the part with no drawing in it,
// so the tests can read it: the spans as a tree, ordered by start (not list order: a live trace can break it,
// shipwright 17979 [18084]); repeated calls grouped ("Bash ×12"); the rows that show, folded and filtered; and the
// time axis, fitted to what's open, with idle gaps over 30 s folded into a marked break (the mock taught us all
// three: 17979 [18005]). A pane's only, never a post's. Shared with the Mac.

struct PaneTrace: Hashable {
    enum State: String, Hashable { case live, done }

    var title: String
    var state: State
    /// when it starts: every span's `start_ms` and `end_ms` count from it
    var started: Date?
    var totals: Totals
    var spans: [Span]
    /// EXT-55's Live pane (loupe, 17979 [18063]): a one-line header, folded to agents, and ↩ opens the whole trace
    var compact = false
    /// the channel it traces: ↩ on a compact one runs `/trace channel <n>`
    var channel: String?
    /// the machine whose agents these are (Trace 0.1.3); a trace merged from several has none
    var machine: String?

    struct Totals: Hashable {
        var ms: Double?
        var cost: Double?
        var tokens: Double?
        var tokensCached: Double?
        var llmCalls: Double?
        var toolCalls: Double?
        var errors: Double?
    }

    struct Span: Hashable, Identifiable {
        enum Kind: String, Hashable { case agent, run, llm, tool, task }
        enum State: String, Hashable { case running, ok, error }

        var id: String
        var parent: String?
        let kind: Kind
        var name: String
        var detail = ""
        /// whose: a handle
        var agent: String?
        var model: String?
        var service: String?
        /// ms from the trace's start
        var start: Double
        /// null while it runs
        var end: Double?
        /// null when unknown: a model call's own cost isn't (patchbay, 17979 [17986])
        var cost: Double?
        var tokensIn: Double?
        var tokensOut: Double?
        var tokensCached: Double?
        var state: State
        /// at most 300 characters each, put in once its card asks
        var input: String?
        var output: String?
        /// the machine it ran on: an agent's and a run's (Trace 0.1.3), and every span of a merged trace
        var machine: String?

        /// a model or tool call: the leaves the axis measures work by
        var isCall: Bool { kind == .llm || kind == .tool }
    }

    /// Idle stretches longer than this fold into a break on the axis.
    static let idle: Double = 30_000
    /// the few calls of one tool in a row that make a group
    static let groupFrom = 2

    /// The trace's last moment: the latest start or end any span has, or its totals' length if that's later.
    var last: Double {
        spans.reduce(totals.ms ?? 0) { Swift.max($0, $1.end ?? $1.start, $1.start) }
    }

    /// Now, in the trace's ms: the clock while it's live (never before what's already happened), else its end.
    func now(at date: Date = Date()) -> Double {
        guard state == .live, let started else { return last }
        return Swift.max(last, date.timeIntervalSince(started) * 1000)
    }
}

// MARK: - the tree

extension PaneTrace {
    /// A row's place in the tree: a span, or a group of repeated calls under one parent.
    enum Item: Hashable {
        case span(Int)
        case group(Group)
    }

    /// Calls of one tool in a row, with the model calls that asked for them: "Bash ×12".
    struct Group: Hashable, Identifiable {
        /// "g:" and its first span's id, so it keeps its place (and stays open) as it grows
        let id: String
        /// the tool's name
        let name: String
        /// how many calls of the tool
        let count: Int
        /// its spans, by start
        let members: [Int]
        let start: Double
        /// its last end; nil while one of them runs
        let end: Double?
        let errors: Int
        var title: String { "\(name) ×\(count)" }
    }

    /// The spans as a tree, worked out once for each content the node sends.
    struct Tree {
        let trace: PaneTrace
        var spans: [Span] { trace.spans }
        let index: [String: Int]
        /// the top spans, by start
        let roots: [Int]
        /// each span's children, by start
        let children: [[Int]]
        /// each span's children as rows: repeats grouped
        let items: [[Item]]
        /// each span's top ancestor (an agent's index for its calls)
        let top: [Int]
        /// how many spans are under each
        let below: [Int]
        /// how many of the spans under each ended in an error
        let errorsBelow: [Int]
        /// the groups by id
        let groups: [String: Group]
        /// each agent's slowest finished call
        let slowest: Set<Int>

        init(_ trace: PaneTrace) {
            self.trace = trace
            let spans = trace.spans
            var index: [String: Int] = [:]
            index.reserveCapacity(spans.count)
            for (i, s) in spans.enumerated() where index[s.id] == nil { index[s.id] = i }
            var children = Array(repeating: [Int](), count: spans.count)
            var roots: [Int] = []
            var parentOf = Array(repeating: -1, count: spans.count)
            for (i, s) in spans.enumerated() {
                // a parent the trace hasn't sent (or one after it, or itself) puts it at the top
                if let p = s.parent.flatMap({ index[$0] }), p != i, p < i {
                    children[p].append(i)
                    parentOf[i] = p
                } else {
                    roots.append(i)
                }
            }
            // by start, not by list order (shipwright, 17979 [18084]); ties keep the list's order
            func byStart(_ list: inout [Int]) {
                guard list.count > 1 else { return }
                if zip(list, list.dropFirst()).allSatisfy({ spans[$0].start <= spans[$1].start }) { return }
                list.sort { spans[$0].start != spans[$1].start ? spans[$0].start < spans[$1].start : $0 < $1 }
            }
            byStart(&roots)
            for i in children.indices { byStart(&children[i]) }

            var top = Array(repeating: 0, count: spans.count)
            for i in spans.indices { top[i] = parentOf[i] < 0 ? i : top[parentOf[i]] }   // a parent comes first
            var below = Array(repeating: 0, count: spans.count)
            var errorsBelow = Array(repeating: 0, count: spans.count)
            for i in spans.indices.reversed() where parentOf[i] >= 0 {
                below[parentOf[i]] += below[i] + 1
                errorsBelow[parentOf[i]] += errorsBelow[i] + (spans[i].state == .error ? 1 : 0)
            }

            var groups: [String: Group] = [:]
            var items: [[Item]] = []
            items.reserveCapacity(spans.count)
            for kids in children {
                let rows = Self.grouped(kids, spans: spans, children: children)
                for case .group(let g) in rows { groups[g.id] = g }
                items.append(rows)
            }

            var slowest: [Int: (Int, Double)] = [:]
            for (i, s) in spans.enumerated() where s.isCall && s.state != .running {
                guard let end = s.end else { continue }
                let took = end - s.start
                if took > (slowest[top[i]]?.1 ?? -1) { slowest[top[i]] = (i, took) }
            }

            self.index = index
            self.roots = roots
            self.children = children
            self.items = items
            self.top = top
            self.below = below
            self.errorsBelow = errorsBelow
            self.groups = groups
            self.slowest = Set(slowest.values.map(\.0))
        }

        /// A parent's children as rows: each model call and the tool calls after it are a step, and steps in a row
        /// whose tool calls are all of one tool become one group once they've made `groupFrom` calls of it.
        static func grouped(_ kids: [Int], spans: [Span], children: [[Int]]) -> [Item] {
            var out: [Item] = []
            var steps: [(names: Set<String>, members: [Int], tools: Int)] = []
            func flush() {
                var k = 0
                while k < steps.count {
                    let key = steps[k].names.count == 1 ? steps[k].names.first : nil
                    var j = k
                    while let key, j + 1 < steps.count, steps[j + 1].names == [key] { j += 1 }
                    let members = steps[k...j].flatMap { $0.members }
                    let tools = steps[k...j].reduce(0) { $0 + $1.tools }
                    if let key, tools >= PaneTrace.groupFrom {
                        let ends = members.map { spans[$0].state == .running ? nil : spans[$0].end }
                        let running = ends.contains { $0 == nil }
                        out.append(.group(Group(id: "g:\(spans[members[0]].id)", name: key, count: tools, members: members,
                                                start: members.map { spans[$0].start }.min() ?? 0,
                                                end: running ? nil : ends.compactMap { $0 }.max(),
                                                errors: members.filter { spans[$0].state == .error }.count)))
                    } else {
                        out.append(contentsOf: members.map(Item.span))
                    }
                    k = j + 1
                }
                steps = []
            }
            for c in kids {
                let s = spans[c]
                guard s.isCall, children[c].isEmpty else {         // a run, a task with its own calls: on its own
                    flush()
                    out.append(.span(c))
                    continue
                }
                if s.kind == .llm || steps.isEmpty { steps.append(([], [], 0)) }
                steps[steps.count - 1].members.append(c)
                if s.kind == .tool {
                    steps[steps.count - 1].names.insert(s.name)
                    steps[steps.count - 1].tools += 1
                }
            }
            flush()
            return out
        }

        func span(_ id: String) -> Span? { index[id].map { spans[$0] } }

        /// What's under a row when it's open.
        func items(of item: Item) -> [Item] {
            switch item {
            case .span(let i): items[i]
            case .group(let g): g.members.map(Item.span)
            }
        }

        func rowID(_ item: Item) -> String {
            switch item {
            case .span(let i): spans[i].id
            case .group(let g): g.id
            }
        }

        func item(_ rowID: String) -> Item? {
            if let g = groups[rowID] { return .group(g) }
            return index[rowID].map(Item.span)
        }
    }
}

// MARK: - rows

extension PaneTrace {
    /// One row that shows: a span or a group, how deep, and whether it's open.
    struct Row: Identifiable, Hashable {
        let id: String
        let item: Item
        let depth: Int
        /// it has rows under it
        let foldable: Bool
        let open: Bool
        /// the row it's under
        let parent: String?
    }

    /// Whether a span matches a filter: its name, detail, agent or service has the words (lowercased).
    static func matches(_ s: Span, _ q: String) -> Bool {
        s.name.lowercased().contains(q) || s.detail.lowercased().contains(q) || ("@" + (s.agent ?? "")).lowercased().contains(q)
            || (s.service?.lowercased().contains(q) ?? false)
    }
}

extension PaneTrace.Tree {
    /// The rows that show, top to bottom: only what's open is laid out, so a folded agent's thousand calls cost
    /// nothing. With a filter, the rows that match and the rows they're under (opened for them); a match shows
    /// what's under it as it's folded.
    func rows(open: Set<String>, filter: String = "") -> [PaneTrace.Row] {
        let q = filter.trimmingCharacters(in: .whitespaces).lowercased()
        var keep: Set<String>?
        var hits: Set<String> = []
        if !q.isEmpty {
            var k: Set<String> = []
            for (i, s) in spans.enumerated() where PaneTrace.matches(s, q) {
                hits.insert(s.id)
                var p: Int? = i
                while let at = p, k.insert(spans[at].id).inserted {
                    p = spans[at].parent.flatMap { index[$0] }.flatMap { $0 < at ? $0 : nil }
                }
            }
            for g in groups.values where g.members.contains(where: { k.contains(spans[$0].id) }) {
                k.insert(g.id)
                if g.title.lowercased().contains(q) { hits.insert(g.id) }
            }
            keep = k
        }
        var out: [PaneTrace.Row] = []
        func walk(_ list: [PaneTrace.Item], depth: Int, under: String?, inMatch: Bool) {
            for item in list {
                let id = rowID(item)
                if let keep, !inMatch, !keep.contains(id) { continue }
                let kids = items(of: item)
                let matched = inMatch || hits.contains(id)
                // with a filter, a row that doesn't match itself is opened for the matches under it
                let isOpen = !kids.isEmpty && (keep != nil && !matched ? true : open.contains(id))
                out.append(PaneTrace.Row(id: id, item: item, depth: depth, foldable: !kids.isEmpty, open: isOpen, parent: under))
                if isOpen { walk(kids, depth: depth + 1, under: id, inMatch: matched) }
            }
        }
        walk(roots.map(PaneTrace.Item.span), depth: 0, under: nil, inMatch: false)
        return out
    }

    /// The row a hidden span or group shows in: itself, the group it's in, or the nearest row above it.
    func shown(_ id: String, in rows: [PaneTrace.Row]) -> String? {
        let ids = Set(rows.map(\.id))
        if ids.contains(id) { return id }
        var at = index[id]
        if at == nil, let g = groups[id] { at = g.members.first }
        while let i = at {
            if let g = groups.values.first(where: { $0.members.contains(i) }), ids.contains(g.id) { return g.id }
            if ids.contains(spans[i].id) { return spans[i].id }
            at = spans[i].parent.flatMap { index[$0] }.flatMap { $0 < i ? $0 : nil }
        }
        return rows.first?.id
    }

    /// The span or group a row is: start, end (nil while it runs), and its own state.
    func extent(_ item: PaneTrace.Item) -> (start: Double, end: Double?) {
        switch item {
        case .span(let i): (spans[i].start, spans[i].state == .running ? nil : spans[i].end)
        case .group(let g): (g.start, g.end)
        }
    }

    /// The calls under a row, by start: what a folded row's strip marks.
    func calls(under item: PaneTrace.Item) -> [Int] {
        var out: [Int] = []
        func walk(_ i: Int) {
            if spans[i].isCall { out.append(i) }
            for c in children[i] { walk(c) }
        }
        switch item {
        case .span(let i): for c in children[i] { walk(c) }
        case .group(let g): out = g.members
        }
        return out
    }

    /// The agent or run to fit the axis to: the innermost open one the selected row is in (or is), none at the top.
    func scope(for selected: String?, rows: [PaneTrace.Row]) -> Int? {
        guard let selected, let row = rows.first(where: { $0.id == selected }) else { return nil }
        var id: String? = row.id
        var openHere = row.open
        let byID = Dictionary(rows.map { ($0.id, $0) }, uniquingKeysWith: { a, _ in a })
        while let at = id, let r = byID[at] {
            if openHere, case .span(let i) = r.item, spans[i].kind == .agent || spans[i].kind == .run { return i }
            id = r.parent
            openHere = true                                     // a row's parent shows it, so it's open
        }
        return nil
    }
}

// MARK: - the time axis

/// The time axis: from and to (ms), and idle gaps folded to a sliver each. `x` maps a time to 0…1 across it.
struct TraceAxis: Hashable {
    struct Break: Hashable {
        let from: Double
        let to: Double
        var length: Double { to - from }
    }

    let from: Double
    let to: Double
    let breaks: [Break]
    /// how much of the axis each break takes, in the ms it stands for
    let breakWidth: Double

    init(from: Double, to: Double, breaks: [Break] = []) {
        self.from = from
        self.to = Swift.max(to, from + 1)
        self.breaks = breaks
        let kept = Swift.max(self.to - from - breaks.reduce(0) { $0 + $1.length }, 1)
        breakWidth = breaks.isEmpty ? 0 : Swift.max(kept * 0.025, 1)
    }

    /// the axis's length in its own units: the time kept, and a sliver for each break
    var units: Double { to - from - breaks.reduce(0) { $0 + $1.length } + breakWidth * Double(breaks.count) }

    /// A time's place across the axis, 0 at `from` and 1 at `to` (beyond them outside): a time in a break is in its sliver.
    func x(_ t: Double) -> Double {
        var u = t - from
        for b in breaks {
            if t >= b.to { u -= b.length - breakWidth }
            else if t > b.from { u -= (t - b.from); u += breakWidth * (t - b.from) / b.length; break }
            else { break }
        }
        return u / units
    }

    /// Where a break's sliver starts and ends, 0…1.
    func place(_ b: Break) -> (from: Double, to: Double) { (x(b.from), x(b.to)) }

    /// Ticks at round times about every `every` points across `width`, and where each break ends and the axis starts
    /// (so a folded axis still says when): none in a break, none crowding another, and each with `room` for its label
    /// before the next break or the end.
    func ticks(width: Double, every: Double = 90, room: Double = 44) -> [(ms: Double, x: Double)] {
        guard width > 0 else { return [] }
        let want = Swift.max(2, width / every)
        let steps: [Double] = [100, 200, 500, 1e3, 2e3, 5e3, 1e4, 15e3, 3e4, 6e4, 12e4, 3e5, 6e5, 9e5, 18e5, 36e5, 72e5, 144e5]
        let perUnit = units / want
        let step = steps.first { $0 >= perUnit } ?? steps[steps.count - 1]
        var times: [Double] = [from] + breaks.map(\.to)
        var t = (from / step).rounded(.up) * step
        while t <= to {
            times.append(t)
            t += step
        }
        var out: [(Double, Double)] = []
        var lastX = -Double.infinity
        for t in Set(times).sorted() {
            let px = x(t) * width
            let blocked = breaks.contains { b in
                t > b.from && t < b.to || (x(b.from) * width > px - 4 && x(b.from) * width < px + room)
            }
            if !blocked, px - lastX >= every * 0.6, px <= width - room {
                out.append((t, px))
                lastX = px
            }
        }
        return out
    }

    /// The axis for these spans: fitted to [from, to], with the stretches where none of `calls` runs folded once
    /// they're longer than `PaneTrace.idle`, up to `now` (what's after it hasn't happened yet).
    static func fitted(_ calls: [(start: Double, end: Double)], from: Double, to: Double, now: Double) -> TraceAxis {
        let upTo = Swift.min(to, now)
        var breaks: [Break] = []
        var at = from
        for c in calls.sorted(by: { $0.start < $1.start }) {
            let a = Swift.max(c.start, from), b = Swift.min(Swift.max(c.end, c.start), upTo)
            if a > upTo { break }
            if a - at > PaneTrace.idle { breaks.append(Break(from: at, to: a)) }
            at = Swift.max(at, b)
        }
        if upTo - at > PaneTrace.idle { breaks.append(Break(from: at, to: upTo)) }
        return TraceAxis(from: from, to: to, breaks: breaks)
    }
}

extension PaneTrace.Tree {
    /// The axis for a scope (an agent or run's index, or the whole trace for nil), or a pinned row (`z`): from its start
    /// to its end, or while it's live to now and a quarter more, which grows in steps so rows that don't run stay put.
    func axis(scope: PaneTrace.Item?, now: Double) -> TraceAxis {
        let live = trace.state == .live
        var from = 0.0, end = trace.last
        var calls: [Int]
        if let scope {
            let e = extent(scope)
            from = e.start
            end = e.end ?? now
            calls = self.calls(under: scope)
            if case .span(let i) = scope, spans[i].isCall { calls = [i] }
        } else {
            from = spans.map(\.start).min() ?? 0
            end = spans.reduce(from) { Swift.max($0, $1.end ?? (live ? now : $1.start)) }
            calls = spans.indices.filter { spans[$0].isCall && children[$0].isEmpty }
        }
        let running = live && (scope.map { extent($0).end == nil } ?? true)
        end = Swift.max(end, from + 1000)
        // room after the last bar for its time and cost
        var to = end + (end - from) * 0.06
        if running {
            // headroom past now, in steps of a quarter, so the bars that don't run don't creep
            let length = Swift.max(now - from, 10_000)
            to = Swift.max(end, from + pow(1.25, (log(length * 1.1 / 10_000) / log(1.25)).rounded(.up)) * 10_000)
        }
        let intervals = calls.map { i in (start: spans[i].start, end: spans[i].state == .running ? now : Swift.max(spans[i].end ?? now, spans[i].start)) }
        return TraceAxis.fitted(intervals, from: from, to: to, now: running ? now : end)
    }
}

// MARK: - several machines

// A trace pane opens on every machine that runs Trace (EXT-65; James, 17979 [18763]: "I would expect traces to show
// me all activity across all nodes"), and each machine sends only its own agents. These make them one: a channel's
// waterfall from every machine, and one Live list where a channel with runs on several machines is one trace. Span
// ids repeat across machines (`a:<handle>` after a move; patchbay [18773]), so a merged span's id is its machine and
// its own id, `mac-m4/a:pm-cli`; an input goes back to the pane it came from with the span's own id (loupe [18774]).

extension PaneTrace {
    /// One machine's part: its name, its block's id there, and its trace.
    struct Part {
        let machine: String
        let block: String
        let trace: PaneTrace
    }

    /// A merged span's machine and its own id there; nil for one that isn't merged.
    static func origin(_ id: String) -> (machine: String, span: String)? {
        guard let cut = id.firstIndex(of: "/") else { return nil }
        return (String(id[..<cut]), String(id[id.index(after: cut)...]))
    }

    /// Where an input on a merged span goes: the part (machine and block) it came from, and its own id there.
    static func home(of span: String, in parts: [Part]) -> (part: Part, span: String)? {
        guard let o = origin(span), let part = parts.first(where: { $0.machine == o.machine }) else { return nil }
        return (part, o.span)
    }

    /// Several machines' traces of one channel as one: every span, its id and parent prefixed with its machine, its
    /// times moved onto the earliest `started`, and the totals added up again (each part's are its own machine's).
    /// Live while any part is.
    static func merged(_ parts: [Part]) -> PaneTrace? {
        guard let first = parts.first else { return nil }
        let base = parts.compactMap(\.trace.started).min()
        var spans: [Span] = []
        var length = 0.0
        for p in parts {
            let shift = p.trace.started.flatMap { s in base.map { s.timeIntervalSince($0) * 1000 } } ?? 0
            for var s in p.trace.spans {
                s.id = "\(MachineNames.shared.name(p.machine))/\(s.id)"
                s.parent = s.parent.map { "\(MachineNames.shared.name(p.machine))/\($0)" }
                s.start += shift
                s.end = s.end.map { $0 + shift }
                s.machine = s.machine ?? p.trace.machine ?? p.machine
                spans.append(s)
            }
            length = Swift.max(length, shift + p.trace.last)
        }
        func sum(_ key: KeyPath<Totals, Double?>) -> Double? {
            let given = parts.compactMap { $0.trace.totals[keyPath: key] }
            return given.isEmpty ? nil : given.reduce(0, +)
        }
        let totals = Totals(ms: length, cost: sum(\.cost), tokens: sum(\.tokens), tokensCached: sum(\.tokensCached),
                            llmCalls: sum(\.llmCalls), toolCalls: sum(\.toolCalls), errors: sum(\.errors))
        return PaneTrace(title: parts.first { !$0.trace.title.isEmpty }?.trace.title ?? first.trace.title,
                         state: parts.contains { $0.trace.state == .live } ? .live : .done,
                         started: base, totals: totals, spans: spans,
                         compact: parts.allSatisfy(\.trace.compact), channel: parts.compactMap(\.trace.channel).first,
                         machine: nil)
    }

    /// The machines a merged trace's agents ran on, by name.
    var machines: [String] { Array(Set(spans.compactMap(\.machine))).sorted() }

    /// Every machine's Live list as one: a channel's traces from several machines merged into one (by `channel`; one
    /// without a channel stays its machine's own), the running ones first, newest first, then the ones that ended, the
    /// latest first. Each is keyed by its channel, for its row.
    static func live(_ parts: [Part]) -> [(id: String, trace: PaneTrace)] {
        var order: [String] = []
        var byKey: [String: [Part]] = [:]
        for p in parts {
            let key = p.trace.channel.map { "channel:\($0)" } ?? "\(MachineNames.shared.name(p.machine))/\(p.block)"
            if byKey[key] == nil { order.append(key) }
            byKey[key, default: []].append(p)
        }
        let traces = order.compactMap { key in PaneTrace.merged(byKey[key] ?? []).map { (id: key, trace: $0) } }
        func end(_ t: PaneTrace) -> Date { (t.started ?? .distantPast).addingTimeInterval(t.last / 1000) }
        return traces.sorted { a, b in
            let (x, y) = (a.trace, b.trace)
            if (x.state == .live) != (y.state == .live) { return x.state == .live }
            if x.state == .live { return (x.started ?? .distantPast) > (y.started ?? .distantPast) }
            return end(x) > end(y)
        }
    }
}

// MARK: - words

/// How the trace says its numbers and names: the mock's (EXT-49), which James saw.
enum TraceText {
    /// 964ms, 6.1s, 23s, 8m 49s, 1h 15m
    static func duration(_ ms: Double) -> String {
        let ms = Swift.max(ms, 0)
        if ms < 1000 { return "\(Int(ms.rounded()))ms" }
        let s = ms / 1000
        if s < 10 { return String(format: "%.1fs", s) }
        if s < 60 { return "\(Int(s))s" }
        let m = Int(s / 60)
        if m < 60 { return String(format: "%dm %02ds", m, Int(s) % 60) }
        return String(format: "%dh %02dm", m / 60, m % 60)
    }

    /// an axis tick: 0s, 45s, 15m, 7m 45s, 1h 15m
    static func tick(_ ms: Double) -> String {
        if ms <= 0 { return "0s" }
        if ms < 1000 { return "\(Int(ms))ms" }
        let s = Int((ms / 1000).rounded()), h = s / 3600, m = (s % 3600) / 60, r = s % 60
        if h > 0 { return m > 0 ? "\(h)h \(m)m" : "\(h)h" }
        if m > 0 { return r > 0 ? "\(m)m \(r)s" : "\(m)m" }
        return "\(r)s"
    }

    /// $7.11, $0.004, —
    static func money(_ v: Double?) -> String {
        guard let v else { return "—" }
        if v == 0 { return "$0.00" }
        if v < 0.01 { return String(format: "$%.3f", v) }
        if v < 1000 { return String(format: "$%.2f", v) }
        return "$" + Int(v.rounded()).formatted()
    }

    /// 514, 2.5k, 25k, 2.46M, 216M
    static func count(_ n: Double?) -> String {
        guard let n else { return "—" }
        if n < 1000 { return String(Int(n)) }
        if n < 1e6 { return String(format: n < 1e4 ? "%.1fk" : "%.0fk", n / 1e3) }
        return String(format: n < 1e7 ? "%.2fM" : n < 1e8 ? "%.1fM" : "%.0fM", n / 1e6)
    }

    /// A model's id as people say it: claude-opus-5-5 → Opus 5.5, claude-fable-5-1 → Fable 5.1; anything else as it is.
    static func model(_ id: String?) -> String? {
        guard let id, !id.isEmpty else { return nil }
        let parts = id.split(separator: "-").map(String.init).filter { !($0.count == 8 && Int($0) != nil) }
        guard parts.first == "claude", parts.count >= 2 else { return id }
        let words = parts.dropFirst().filter { Int($0) == nil }.map { $0.prefix(1).uppercased() + $0.dropFirst() }
        let version = parts.dropFirst().filter { Int($0) != nil }.joined(separator: ".")
        return (words + (version.isEmpty ? [] : [version])).joined(separator: " ")
    }

    /// what a row says after its name, dimmed: a model call's tools and model, a tool's detail or service, an
    /// agent's model
    static func dim(_ s: PaneTrace.Span) -> String {
        switch s.kind {
        case .agent: return [model(s.model) ?? s.service ?? s.detail, s.machine ?? ""].filter { !$0.isEmpty }.joined(separator: " · ")
        case .run: return s.detail
        case .llm: return [s.detail, model(s.model) ?? ""].filter { !$0.isEmpty }.joined(separator: " · ")
        case .tool, .task: return s.detail.isEmpty ? s.service ?? "" : s.detail
        }
    }

    /// what it is, for its card and the screen reader: "Tool call · shell", "Model call · Opus 5.5", "Run · @pm-cli"
    static func kind(_ s: PaneTrace.Span) -> String {
        switch s.kind {
        case .agent: return ["Agent", model(s.model), s.machine.map { "on \($0)" }].compactMap { $0 }.joined(separator: " · ")
        case .run: return ["Run", s.agent.map { "@\($0)" }, s.machine.map { "on \($0)" }].compactMap { $0 }.joined(separator: " · ")
        case .llm: return ["Model call", model(s.model)].compactMap { $0 }.joined(separator: " · ")
        case .tool: return ["Tool call", s.service].compactMap { $0 }.joined(separator: " · ")
        case .task: return ["Sub-agent", s.agent.map { "@\($0)" }].compactMap { $0 }.joined(separator: " · ")
        }
    }

    /// An SF Symbol for a span, by its kind and tool (the mock's icons).
    static func symbol(_ s: PaneTrace.Span) -> String {
        switch s.kind {
        case .agent: return "asterisk"
        case .run: return "play.rectangle"
        case .llm: return "asterisk"
        case .task: return "arrow.triangle.branch"
        case .tool: return tool(s.name, service: s.service)
        }
    }

    static func tool(_ name: String, service: String?) -> String {
        switch name {
        case "Bash", "BashOutput", "KillShell": return "apple.terminal"
        case "Read", "NotebookRead": return "doc.text"
        case "Edit", "MultiEdit", "NotebookEdit": return "pencil"
        case "Write": return "square.and.pencil"
        case "Grep", "Glob", "WebSearch", "ToolSearch": return "magnifyingglass"
        case "WebFetch": return "globe"
        case "Monitor": return "waveform.path.ecg"
        case "TaskStop", "KillBash": return "stop.circle"
        case "Task", "Agent": return "arrow.triangle.branch"
        default: break
        }
        switch service?.lowercased() {
        case "pointman": return "bubble.left.and.text.bubble.right"
        case "shell": return "apple.terminal"
        case "web": return "globe"
        case "files": return "doc.text"
        case "github", "git": return "arrow.triangle.pull"
        default: return "wrench.adjustable"
        }
    }
}
