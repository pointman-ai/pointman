import SwiftUI

// The waterfall block drawn (EXT-53; the mock James saw, 17979 [18006]; what it taught us, [18005]): a header and the
// trace's stat tiles, then its tree of agents, runs and calls beside their bars on one time axis. It starts folded to
// agents; opening an agent or run fits the axis to it, idle gaps over 30 s fold into a marked break, and repeated calls
// are one row ("Bash ×12") until it's opened. Each bar says how long it took and what it cost; the slowest call of each
// agent says SLOWEST, errors are red, and while the trace is live a playhead marks now and running bars grow to it.
// ↩ or a click opens a span's card (and asks the extension for its input and output: `open`). Only the rows that
// show are laid out, lazily, so a thousand calls under a folded agent cost nothing.
//
// The Mac takes its keys (keys.toml's trace.*: j/k, h/l, ↩, Esc, z, /, ⇧H) once its panel has the focus; a click works
// too. A phone is one column, each row's bar under it. Alone in a pane it fills it, its header held while its rows
// scroll; `compact` (EXT-55's Live pane) is one line and the agents' bars, and ↩ or a tap opens the whole trace.
// Shared with the Mac, iPhone and iPad.

struct PaneTraceView: View {
    /// the block's id: inputs name it
    let id: String
    let trace: PaneTrace
    /// alone in its pane: it fills it, and scrolls its own rows under a header that stays
    var fills = false
    /// where it starts: folded to agents, unless this says what's open, selected and carded (renders, tests)
    var start = Start()
    /// a span's card asks the pane for its input and output; core's trace has them already (CoreTraceView)
    var asks = true

    struct Start {
        var open: Set<String> = []
        var selected: String?
        var card: String?
    }

    init(id: String, trace: PaneTrace, fills: Bool = false, start: Start = Start(), asks: Bool = true) {
        self.id = id
        self.asks = asks
        self.trace = trace
        self.fills = fills
        self.start = start
        _open = State(initialValue: start.open)
        _selected = State(initialValue: start.selected)
        _card = State(initialValue: start.card)
    }

    @Environment(\.paneSend) private var send
    @Environment(\.isEnabled) private var enabled
    @Environment(AppModel.self) private var model: AppModel?
    #if os(macOS)
    @Environment(\.panelFocused) private var panelFocused
    #endif

    /// rows opened (agents, runs, groups): none at first, so it's folded to agents
    @State private var open: Set<String> = []
    @State private var selected: String?
    /// the span whose card is open
    @State private var card: String?
    @State private var filter = ""
    /// the row the axis is fitted to by hand (`z`), over the one that's open
    @State private var pinned: String?
    /// spans whose input and output were asked for, and when
    @State private var asked: [String: Date] = [:]
    /// moves when an ask has waited long enough to say there's nothing
    @State private var waited = 0
    @State private var width: CGFloat = 0
    @State private var cache = TreeCache()
    @FocusState private var focus: Focus?

    enum Focus: Hashable { case rows, filter }

    /// below this a row's bar goes under it, one column (a phone, a narrow panel)
    static let narrowBelow: CGFloat = 560

    var body: some View {
        Group {
            if trace.state == .live {
                // the playhead and the running bars move; every few frames is plenty at a trace's pace
                TimelineView(.periodic(from: .now, by: 0.25)) { t in drawn(now: trace.now(at: t.date)) }
            } else {
                drawn(now: trace.now())
            }
        }
        .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { width = $0 }
        .transaction(value: trace) { $0.animation = nil }       // an edit's spans land as they are, nothing slides
        .accessibilityIdentifier("trace-\(id)")
    }

    // MARK: what shows

    private var narrow: Bool { width > 0 && width < Self.narrowBelow }
    private var treeWidth: CGFloat { narrow ? width : min(380, max(220, width * 0.36)) }
    private var laneWidth: CGFloat { narrow ? max(width - Space.m * 2, 40) : max(width - treeWidth - Space.s, 40) }
    private var rowHeight: CGFloat { narrow ? 50 : 32 }

    private func current() -> (tree: PaneTrace.Tree, rows: [PaneTrace.Row], selected: String?) {
        let tree = cache.tree(trace)
        let rows = tree.rows(open: open, filter: filter)
        let sel = selected.flatMap { tree.shown($0, in: rows) } ?? rows.first?.id
        return (tree, rows, sel)
    }

    @ViewBuilder private func drawn(now: Double) -> some View {
        let (tree, rows, sel) = current()
        if trace.compact {
            TraceCompact(trace: trace, tree: tree, now: now, width: laneWidth, openWhole: { PaneTraceView.openWhole(trace, model: model) })
        } else {
            let axis = tree.axis(scope: scopeItem(tree, rows: rows, selected: sel), now: now)
            let note = self.note(rows: rows, tree: tree)
            #if os(macOS)
            let _ = TraceProbe.drawn(id, width: width)
            let _ = TraceProbe.note(id, .init(rows: rows.map(\.id), selected: sel, card: card, pinned: pinned, filter: filter,
                                             filtering: focus == .filter, rowsHaveKeys: focus == .rows, note: note,
                                             axis: (axis.from, axis.to, axis.breaks.count)))
            #endif
            if fills {
                VStack(spacing: 0) {
                    top(tree, now: now, note: note)
                    TraceAxisHeader(axis: axis, narrow: narrow, treeWidth: treeWidth, laneWidth: laneWidth)
                    Divider()
                    ScrollViewReader { proxy in
                        ScrollView {
                            list(tree, rows: rows, selected: sel, axis: axis, now: now)
                                .padding(.bottom, Space.m)
                        }
                        .onChange(of: sel, initial: true) { _, id in if let id { proxy.scrollTo(id) } }
                        .onChange(of: card) { _, id in if let id { withAnimation(.snappy(duration: 0.15)) { proxy.scrollTo("card:\(id)") } } }
                    }
                    .keys(self, focus: $focus, tree: tree, rows: rows, selected: sel)
                }
            } else {
                VStack(spacing: 0) {
                    top(tree, now: now, note: note)
                    TraceAxisHeader(axis: axis, narrow: narrow, treeWidth: treeWidth, laneWidth: laneWidth)
                    Divider()
                    list(tree, rows: rows, selected: sel, axis: axis, now: now)
                        .keys(self, focus: $focus, tree: tree, rows: rows, selected: sel)
                }
                .background(LookSurface(), in: RoundedRectangle(cornerRadius: Radius.card, style: .continuous))
                .overlay(RoundedRectangle(cornerRadius: Radius.card, style: .continuous).strokeBorder(LookEdge()))
                .clipShape(RoundedRectangle(cornerRadius: Radius.card, style: .continuous))
            }
        }
    }

    /// The title and its state, the stat tiles, and the filter.
    private func top(_ tree: PaneTrace.Tree, now: Double, note: String) -> some View {
        VStack(alignment: .leading, spacing: Space.m) {
            HStack(spacing: Space.s) {
                Image(systemName: "sparkle").foregroundStyle(Tone.working)
                (Text("Trace ").fontWeight(.semibold) + Text(trace.titleLinked).foregroundStyle(.secondary))
                    .lineLimit(1).truncationMode(.tail)
                Spacer(minLength: Space.s)
                TraceStatePill(live: trace.state == .live)
            }
            .font(.headline)
            .refTargets(trace.title, trace.refs, level: .header)        // ⌥⌘L: its channel, agents, machines (MB-660)
            TraceStats(trace: trace, now: now)
            HStack(spacing: Space.s) {
                HStack(spacing: Space.xs) {
                    Image(systemName: "magnifyingglass").foregroundStyle(.secondary)
                    TextField(Self.filterPrompt, text: $filter)
                        .textFieldStyle(.plain)
                        .focused($focus, equals: .filter)
                        .onSubmit { leaveFilter(first: true) }
                        #if os(macOS)
                        .onKeyPress(.escape) { filter = ""; leaveFilter(first: false); return .handled }
                        .onKeyPress(.downArrow) { leaveFilter(first: true); return .handled }
                        #endif
                        .accessibilityIdentifier("trace-filter")
                }
                .padding(.horizontal, Space.s).padding(.vertical, 6)
                .background(LookTrack().opacity(0.4), in: RoundedRectangle(cornerRadius: Radius.control, style: .continuous))
                .frame(maxWidth: 340)
                Button { foldAll(tree) } label: {
                    Text("Fold to agents") + Text(Self.keyHint("trace.fold_all")).foregroundStyle(.secondary)
                }
                .buttonStyle(.bordered).controlSize(.small).font(.smallControl).clickable()
                .disabled(open.isEmpty && filter.isEmpty)
                Spacer(minLength: 0)
                if !narrow {
                    Text(note).font(.caption).foregroundStyle(.secondary).lineLimit(1)
                        .accessibilityIdentifier("trace-note")
                }
            }
            .font(.callout)
        }
        .padding(Space.m)
    }

    private static var filterPrompt: String {
        #if os(macOS)
        let k = Keys.shared.symbols("trace.filter")
        return k.isEmpty ? "Filter by name" : "Filter by name   \(k)"
        #else
        return "Filter by name"
        #endif
    }

    private static func keyHint(_ action: String) -> String {
        #if os(macOS)
        let k = Keys.shared.symbols(action)
        return k.isEmpty ? "" : "  \(k)"
        #else
        return ""
        #endif
    }

    /// What the toolbar says at its end: how many spans, how many match, or what the axis is fitted to.
    private func note(rows: [PaneTrace.Row], tree: PaneTrace.Tree) -> String {
        var parts: [String] = []
        if !filter.trimmingCharacters(in: .whitespaces).isEmpty { parts.append("\(rows.count.formatted()) rows match") }
        if let pinned, let item = tree.item(pinned) { parts.append("Fitted to \(title(item, tree)) · z for all") }
        return parts.isEmpty ? "\(trace.spans.count.formatted()) spans" : parts.joined(separator: " · ")
    }

    private func title(_ item: PaneTrace.Item, _ tree: PaneTrace.Tree) -> String {
        switch item {
        case .span(let i): tree.spans[i].name
        case .group(let g): g.title
        }
    }

    /// The rows, and a span's card under its row.
    private func list(_ tree: PaneTrace.Tree, rows: [PaneTrace.Row], selected: String?, axis: TraceAxis, now: Double) -> some View {
        LazyVStack(alignment: .leading, spacing: 0) {
            ForEach(rows) { row in
                TraceRowView(look: look(row, tree: tree, axis: axis, now: now, selected: row.id == selected))
                    .equatable()
                    .frame(height: rowHeight)
                    .contentShape(Rectangle())
                    .onTapGesture { tapped(row, tree: tree) }
                    .overlay(alignment: .leading) {
                        if row.foldable {                                   // the chevron folds without a card
                            Color.clear.frame(width: 22, height: rowHeight).contentShape(Rectangle())
                                .padding(.leading, (narrow ? Space.m : Space.s) + CGFloat(row.depth) * Self.indent)
                                .onTapGesture { flip(row.id) }
                                .accessibilityHidden(true)
                        }
                    }
                    .id(row.id)
                    .accessibilityElement(children: .combine)
                    .accessibilityAddTraits(row.id == selected ? .isSelected : [])
                    .accessibilityIdentifier("trace-row-\(row.id)")
                if card == row.id, case .span(let i) = row.item {
                    TraceCard(span: tree.spans[i], trace: trace, tree: tree, index: i, now: now,
                              asking: asking(tree.spans[i]), close: { card = nil })
                        .frame(maxWidth: narrow ? .infinity : 460, alignment: .leading)
                        .padding(.leading, narrow ? Space.m : treeWidth + Space.s)
                        .padding(.trailing, Space.m)
                        .padding(.vertical, Space.s)
                        .id("card:\(row.id)")
                        .transition(.opacity)
                }
            }
            if rows.isEmpty {
                Text(filter.isEmpty ? "Nothing has started yet." : "No span matches “\(filter)”. Esc clears the filter.")
                    .font(.callout).foregroundStyle(.secondary)
                    .frame(maxWidth: .infinity).padding(Space.l)
            }
        }
    }

    static let indent: CGFloat = 16

    /// What a row draws, worked out here so the row itself only draws (and is skipped when it hasn't changed).
    private func look(_ row: PaneTrace.Row, tree: PaneTrace.Tree, axis: TraceAxis, now: Double, selected: Bool) -> TraceRowView.Look {
        let extent = tree.extent(row.item)
        let end = extent.end ?? now
        let span: PaneTrace.Span?
        if case .span(let i) = row.item { span = tree.spans[i] } else { span = nil }
        let running = extent.end == nil && trace.state == .live
        let folded = row.foldable && !row.open
        var marks: [TraceRowView.Mark] = []
        if folded {
            marks = tree.calls(under: row.item).map { c in
                let s = tree.spans[c]
                return TraceRowView.Mark(start: s.start, end: s.state == .running ? now : max(s.end ?? now, s.start),
                                         tint: s.state == .error ? .error : s.kind == .llm ? .model : .tool)
            }
        }
        let errorsBelow: Int
        let count: Int
        switch row.item {
        case .span(let i): errorsBelow = tree.errorsBelow[i]; count = tree.below[i]
        case .group(let g): errorsBelow = g.errors; count = g.members.count
        }
        var label = TraceText.duration(max(end - extent.start, 0))
        if let cost = span?.cost, !running { label += " · " + TraceText.money(cost) }
        let tint: TraceRowView.Tint = span?.state == .error ? .error
            : span?.kind == .llm ? .model : span?.kind == .tool ? .tool : row.foldable ? .parent : .tool
        let name: String, dim: String, symbol: String
        switch row.item {
        case .span(let i):
            let s = tree.spans[i]
            name = s.name; dim = TraceText.dim(s); symbol = TraceText.symbol(s)
        case .group(let g):
            name = g.title
            dim = g.members.first.flatMap { tree.spans[$0].service } ?? ""
            symbol = TraceText.tool(g.name, service: g.members.first(where: { tree.spans[$0].kind == .tool }).flatMap { tree.spans[$0].service })
        }
        return TraceRowView.Look(
            id: row.id, depth: row.depth, foldable: row.foldable, open: row.open, name: name, dim: dim, symbol: symbol,
            agent: span?.kind == .agent ? span?.agent : nil, kind: span?.kind, error: span?.state == .error,
            errorsBelow: folded ? errorsBelow : 0, count: folded ? count : nil, running: running,
            start: extent.start, end: end, label: label, tint: tint, marks: marks,
            slowest: span != nil && tree.index[row.id].map { tree.slowest.contains($0) } == true,
            selected: selected, axis: axis, playhead: trace.state == .live ? now : nil,
            narrow: narrow, treeWidth: treeWidth, laneWidth: laneWidth)
    }

    // MARK: what's done

    /// The axis's scope: the row fitted by hand (z), else the open agent or run the selection is in.
    private func scopeItem(_ tree: PaneTrace.Tree, rows: [PaneTrace.Row], selected: String?) -> PaneTrace.Item? {
        if let pinned, let item = tree.item(pinned) { return item }
        return tree.scope(for: selected, rows: rows).map(PaneTrace.Item.span)
    }

    private func tapped(_ row: PaneTrace.Row, tree: PaneTrace.Tree) {
        #if os(macOS)
        focus = .rows
        #endif
        selected = row.id
        guard case .span = row.item else { flip(row.id); return }       // a group has no card: it opens
        if card == row.id { card = nil } else { showCard(row.id, tree: tree) }
    }

    private func flip(_ id: String) {
        if open.contains(id) { open.remove(id) } else { open.insert(id) }
    }

    /// A span's card, and `open` sent once for it: the extension puts in what it has of its input and output (and
    /// sends nothing it already has).
    func showCard(_ id: String, tree: PaneTrace.Tree) {
        card = id
        guard asks, tree.span(id) != nil, asked[id] == nil, enabled else { return }
        asked[id] = Date()
        send(.openSpan(block: self.id, span: id))
        Task { @MainActor in
            try? await Task.sleep(for: .seconds(5))
            waited += 1
        }
    }

    /// Whether a card is still waiting for its input and output.
    private func asking(_ s: PaneTrace.Span) -> Bool {
        _ = waited
        guard s.input == nil && s.output == nil, let at = asked[s.id] else { return false }
        return Date().timeIntervalSince(at) < 5
    }

    func move(_ by: Int, rows: [PaneTrace.Row], selected: String?, tree: PaneTrace.Tree) {
        guard !rows.isEmpty else { return }
        let at = rows.firstIndex { $0.id == selected } ?? 0
        let next = rows[min(max(at + by, 0), rows.count - 1)]
        select(next, tree: tree)
    }

    private func select(_ row: PaneTrace.Row, tree: PaneTrace.Tree) {
        selected = row.id
        if card != nil {                                     // the card follows the selection, as in the mock
            if case .span = row.item { showCard(row.id, tree: tree) } else { card = nil }
        }
    }

    /// h: fold the row, or go to the row it's under.
    func left(rows: [PaneTrace.Row], selected: String?, tree: PaneTrace.Tree) {
        guard let row = rows.first(where: { $0.id == selected }) else { return }
        if row.open, open.contains(row.id) {
            open.remove(row.id)
        } else if let up = row.parent, let parent = rows.first(where: { $0.id == up }) {
            select(parent, tree: tree)
        }
    }

    /// l: unfold the row, or go to the first row under it.
    func right(rows: [PaneTrace.Row], selected: String?, tree: PaneTrace.Tree) {
        guard let row = rows.first(where: { $0.id == selected }), row.foldable else { return }
        if !row.open {
            open.insert(row.id)
        } else if let i = rows.firstIndex(where: { $0.id == row.id }), i + 1 < rows.count, rows[i + 1].parent == row.id {
            select(rows[i + 1], tree: tree)
        }
    }

    func enter(rows: [PaneTrace.Row], selected: String?, tree: PaneTrace.Tree) {
        guard let row = rows.first(where: { $0.id == selected }) else { return }
        guard case .span = row.item else { flip(row.id); return }
        if card == row.id { card = nil } else { showCard(row.id, tree: tree) }
    }

    /// Esc: the card, then the filter, then the axis fitted by hand.
    func escape() -> Bool {
        if card != nil { card = nil; return true }
        if !filter.isEmpty { filter = ""; return true }
        if pinned != nil { pinned = nil; return true }
        return false
    }

    /// z: fit the axis to the row; again, back to what's open.
    func fit(selected: String?) {
        pinned = pinned == selected ? nil : selected
    }

    func foldAll(_ tree: PaneTrace.Tree) {
        let (_, rows, sel) = current()
        let top = sel.flatMap { id -> String? in
            var at: String? = id
            var last = id
            let byID = Dictionary(rows.map { ($0.id, $0) }, uniquingKeysWith: { a, _ in a })
            while let x = at, let r = byID[x] { last = x; at = r.parent }
            return last
        }
        open = []
        filter = ""
        card = nil
        pinned = nil
        if let top { selected = top }
    }

    func startFilter() { focus = .filter }

    /// Out of the filter: to the rows, on the first match.
    private func leaveFilter(first: Bool) {
        focus = .rows
        guard first else { return }
        let q = filter.trimmingCharacters(in: .whitespaces).lowercased()
        let (tree, rows, _) = current()
        if let hit = rows.first(where: { row in
            switch row.item {
            case .span(let i): PaneTrace.matches(tree.spans[i], q)
            case .group(let g): g.title.lowercased().contains(q)
            }
        }) { selected = hit.id }
    }

    func focusRows() { focus = .rows }

    #if os(macOS)
    /// It should have the keys: its panel has the focus, and it can take them (not while its pane is still opening).
    var wantsKeys: Bool { panelFocused && enabled }

    /// The keys to its rows while its panel has the focus, and away from it once the panel hasn't (MB-619; James, 1018
    /// [19150]: with the trace's panel focused, ↑↓ and j/k moved the channel above). Asked again a moment later, since a
    /// view just drawn can miss the first ask; a change of mind before then cancels it (`task(id:)`).
    func takeKeys(_ want: Bool) async {
        guard want else {
            if focus != nil { focus = nil }
            return
        }
        if focus == nil { focus = .rows }
        try? await Task.sleep(for: .milliseconds(120))
        if !Task.isCancelled, focus == nil { focus = .rows }
    }
    #endif

    /// A compact trace's ↩: `/trace channel <n>` (patchbay, 17979 [18125]), run in that channel (commands/run), whose answer
    /// opens the whole trace.
    static func openWhole(_ trace: PaneTrace, model: AppModel?) {
        guard let channel = trace.channel, let n = Int(channel.hasPrefix("ch_") ? String(channel.dropFirst(3)) : channel),
              let api = model?.api else { return }
        Task { @MainActor in
            do { _ = try await api.runCommand("/trace channel \(n)", channel: n) }
            catch { model?.notice = LoadFailure(error).message }
        }
    }
}

/// EXT-55's Live pane (loupe, 17979 [18063]): compact traces, running ones first, as the extension orders them. On the
/// Mac its keys pick one (j/k) and ↩ opens the whole trace; a click or tap opens one too.
struct PaneTraceList: View {
    let traces: [(id: String, trace: PaneTrace)]
    /// the one the keys pick is ringed on the Mac; a touch picks by tapping
    #if os(macOS)
    static let ringed = true
    #else
    static let ringed = false
    #endif
    @Environment(AppModel.self) private var model: AppModel?
    @State private var selected: String?
    @FocusState private var keys: Bool
    #if os(macOS)
    @Environment(\.panelFocused) private var panelFocused
    /// greyed while its pane opens: it takes the keys once it can (MB-619)
    @Environment(\.isEnabled) private var isEnabled
    #endif

    var body: some View {
        let sel = traces.first { $0.id == selected }?.id ?? traces.first?.id
        #if os(macOS)
        let _ = TraceProbe.noteList(sel, keys: keys)
        #endif
        LazyVStack(alignment: .leading, spacing: Space.m) {
            ForEach(traces, id: \.id) { t in
                PaneTraceView(id: t.id, trace: t.trace)
                    .overlay {
                        if t.id == sel, traces.count > 1, Self.ringed {
                            RoundedRectangle(cornerRadius: Radius.card, style: .continuous).strokeBorder(Tone.working, lineWidth: 1.5)
                                .allowsHitTesting(false)
                        }
                    }
                    .id(t.id)
            }
        }
        #if os(macOS)
        .focusable()
        .focusEffectDisabled()
        .focused($keys)
        .task(id: panelFocused && isEnabled) {        // the keys while its panel has the focus, none after (MB-619)
            let want = panelFocused && isEnabled
            keys = want
            guard want else { return }
            try? await Task.sleep(for: .milliseconds(120))          // a view just drawn can miss the first ask
            if !Task.isCancelled, !keys { keys = true }
        }
        .onKeyPress(phases: [.down, .repeat]) { _ in
            let at = traces.firstIndex { $0.id == sel } ?? 0
            switch Keys.shared.pressed(in: "trace") {
            case .act("trace.next"): selected = traces[min(at + 1, traces.count - 1)].id
            case .act("trace.previous"): selected = traces[max(at - 1, 0)].id
            case .act("trace.first"): selected = traces.first?.id
            case .act("trace.last"): selected = traces.last?.id
            case .act("trace.card"), .act("trace.unfold"):
                if traces.indices.contains(at) { PaneTraceView.openWhole(traces[at].trace, model: model) }
            case .hold: return .handled
            default: return .ignored
            }
            return .handled
        }
        #endif
        .accessibilityIdentifier("trace-list")
    }
}

#if os(macOS)
/// What each trace shows, by its block's id, for keys-smoke's checks of real key presses: off unless they turn it on.
@MainActor enum TraceProbe {
    struct Seen {
        var rows: [String]
        var selected: String?
        var card: String?
        var pinned: String?
        var filter: String
        var filtering: Bool
        var rowsHaveKeys: Bool
        var note: String
        var axis: (from: Double, to: Double, breaks: Int)
    }

    static var on = false
    static var seen: [String: Seen] = [:]
    /// the Live list's: the trace it has picked, whether it has the keys, and the width the trace was last drawn at
    static var list: (selected: String?, keys: Bool)?
    static var width: [String: CGFloat] = [:]

    static func note(_ id: String, _ s: Seen) {
        if on { seen[id] = s }
    }

    static func drawn(_ id: String, width: CGFloat) {
        if on { self.width[id] = width }
    }

    static func noteList(_ selected: String?, keys: Bool) {
        if on { list = (selected, keys) }
    }

    /// the navigator's (EXT-70): what it lists, the line picked, the channel open on its right, and what has the keys
    /// (`list`, `search`, `trace` or nil)
    static var navigator: (shown: [String], selected: String?, opened: Int?, keys: String?)?
    /// the panel the navigator last asked for (⌥↩)
    static var popped: PanelContent?

    static func noteNavigator(_ shown: [String], selected: String?, opened: Int?, keys: String?) {
        if on { navigator = (shown, selected, opened, keys) }
    }
}
#endif

/// The trees made from each content, kept so a key press doesn't make one again.
private final class TreeCache {
    private var trace: PaneTrace?
    private var made: PaneTrace.Tree?

    func tree(_ t: PaneTrace) -> PaneTrace.Tree {
        if let made, trace == t { return made }
        let tree = PaneTrace.Tree(t)
        trace = t
        made = tree
        return tree
    }
}

// MARK: - keys

private extension View {
    /// The trace's keys on the Mac (keys.toml's trace.*), once its panel has the focus.
    @ViewBuilder func keys(_ v: PaneTraceView, focus: FocusState<PaneTraceView.Focus?>.Binding, tree: PaneTrace.Tree,
                           rows: [PaneTrace.Row], selected: String?) -> some View {
        #if os(macOS)
        modifier(TraceKeys(view: v, focus: focus, tree: tree, rows: rows, selected: selected))
        #else
        self
        #endif
    }
}

#if os(macOS)
private struct TraceKeys: ViewModifier {
    let view: PaneTraceView
    let focus: FocusState<PaneTraceView.Focus?>.Binding
    let tree: PaneTrace.Tree
    let rows: [PaneTrace.Row]
    let selected: String?

    func body(content: Content) -> some View {
        content
            .focusable()
            .focusEffectDisabled()
            .focused(focus, equals: .rows)
            .onKeyPress(phases: [.down, .repeat]) { _ in key() }
            .task(id: view.wantsKeys) { await view.takeKeys(view.wantsKeys) }
    }

    private func key() -> KeyPress.Result {
        switch Keys.shared.pressed(in: "trace") {
        case .act("trace.next"): view.move(1, rows: rows, selected: selected, tree: tree)
        case .act("trace.previous"): view.move(-1, rows: rows, selected: selected, tree: tree)
        case .act("trace.first"): view.move(-rows.count, rows: rows, selected: selected, tree: tree)
        case .act("trace.last"): view.move(rows.count, rows: rows, selected: selected, tree: tree)
        case .act("trace.fold"): view.left(rows: rows, selected: selected, tree: tree)
        case .act("trace.unfold"): view.right(rows: rows, selected: selected, tree: tree)
        case .act("trace.card"): view.enter(rows: rows, selected: selected, tree: tree)
        case .act("trace.close"): return view.escape() ? .handled : .ignored
        case .act("trace.fit"): view.fit(selected: selected)
        case .act("trace.filter"): view.startFilter()
        case .act("trace.fold_all"): view.foldAll(tree)
        case .act: return .ignored
        case .hold: return .handled
        case .pass: return .ignored
        }
        return .handled
    }
}
#endif

// MARK: - parts

/// Live with its dot, or Done.
private struct TraceStatePill: View {
    let live: Bool

    var body: some View {
        let color = live ? Tone.working : Tone.done
        HStack(spacing: 5) {
            if live { Circle().fill(color).frame(width: 7, height: 7) }
            Text(live ? "Live" : "Done")
        }
        .font(.caption.weight(.semibold))
        .foregroundStyle(color)
        .padding(.horizontal, 8).padding(.vertical, 3)
        .background(color.opacity(Fill.chip), in: RoundedRectangle(cornerRadius: Radius.chip, style: .continuous))
        .accessibilityIdentifier("trace-state")
    }
}

/// The six tiles: duration, cost, tokens (cached under), model calls, tool calls, errors.
private struct TraceStats: View {
    let trace: PaneTrace
    let now: Double

    var body: some View {
        let t = trace.totals
        let live = trace.state == .live
        let first = trace.spans.map(\.start).min() ?? 0
        let duration = live ? now - first : t.ms ?? trace.last - first
        let errors = t.errors ?? Double(trace.spans.filter { $0.state == .error }.count)
        EvenRows(narrowest: PaneStat.narrowest, spacing: Space.s) {
            PaneStat(label: "Duration", value: TraceText.duration(duration), delta: nil, tone: nil)
            PaneStat(label: "Cost", value: TraceText.money(t.cost), delta: live ? "as runs end" : nil, tone: nil)
            PaneStat(label: "Tokens", value: TraceText.count(t.tokens),
                     delta: t.tokensCached.map { "\(TraceText.count($0)) cached" }, tone: nil)
            PaneStat(label: "Model calls", value: TraceText.count(t.llmCalls ?? Double(trace.spans.filter { $0.kind == .llm }.count)),
                     delta: nil, tone: nil)
            PaneStat(label: "Tool calls", value: TraceText.count(t.toolCalls ?? Double(trace.spans.filter { $0.kind == .tool }.count)),
                     delta: nil, tone: nil)
            PaneStat(label: "Errors", value: TraceText.count(errors), delta: nil, tone: errors > 0 ? .needsYou : nil)
        }
        .accessibilityIdentifier("trace-stats")
    }
}

/// The axis's times over the bars, and each folded gap marked as a break with how long it was idle.
private struct TraceAxisHeader: View {
    let axis: TraceAxis
    let narrow: Bool
    let treeWidth: CGFloat
    let laneWidth: CGFloat

    var body: some View {
        HStack(spacing: 0) {
            if !narrow {
                Text("SPAN").font(.caption2.weight(.semibold)).tracking(0.6).foregroundStyle(.secondary)
                    .padding(.leading, Space.m)
                    .frame(width: treeWidth, alignment: .leading)
            }
            Canvas { context, size in
                let w = size.width
                for b in axis.breaks {
                    let (a, z) = axis.place(b)
                    let rect = CGRect(x: a * w, y: 4, width: max((z - a) * w, 3), height: size.height - 8)
                    context.fill(Path(roundedRect: rect, cornerRadius: 2), with: .color(.primary.opacity(0.08)))
                    let words = context.resolve(Text("\(TraceText.tick(b.length)) idle").font(.caption2).foregroundStyle(.secondary))
                    let room = words.measure(in: size)
                    if rect.width >= room.width + 4 { context.draw(words, at: CGPoint(x: rect.midX, y: size.height / 2)) }
                    else { context.draw(context.resolve(Text("≈").font(.caption).foregroundStyle(.secondary)), at: CGPoint(x: rect.midX, y: size.height / 2)) }
                }
                for tick in axis.ticks(width: w) {
                    let words = context.resolve(Text(TraceText.tick(tick.ms)).font(.caption).monospacedDigit().foregroundStyle(.secondary))
                    context.draw(words, at: CGPoint(x: tick.x + 4, y: size.height / 2), anchor: .leading)
                }
            }
            // the room the panel gives, not a width worked out before: a panel made narrower left it wider than the
            // panel, off its right edge and over the panel on its left (MB-620)
            .frame(maxWidth: .infinity, minHeight: 26, maxHeight: 26)
            .padding(.leading, narrow ? Space.m : Space.s)
            .padding(.trailing, narrow ? Space.m : 0)
        }
        .frame(height: 28)
        .accessibilityHidden(true)
    }
}

/// One row: its place in the tree, its icon and name, and its bar on the axis.
struct TraceRowView: View, Equatable {
    enum Tint: Hashable { case model, tool, error, parent }

    /// a call under a folded row, marked along its bar
    struct Mark: Hashable {
        let start: Double
        let end: Double
        let tint: Tint
    }

    struct Look: Hashable {
        let id: String
        let depth: Int
        let foldable: Bool
        let open: Bool
        let name: String
        let dim: String
        let symbol: String
        /// an agent's handle: its face
        let agent: String?
        let kind: PaneTrace.Span.Kind?
        let error: Bool
        let errorsBelow: Int
        /// folded: how many are under it
        let count: Int?
        let running: Bool
        let start: Double
        let end: Double
        let label: String
        let tint: Tint
        let marks: [Mark]
        let slowest: Bool
        let selected: Bool
        let axis: TraceAxis
        let playhead: Double?
        let narrow: Bool
        let treeWidth: CGFloat
        let laneWidth: CGFloat
    }

    let look: Look

    var body: some View {
        let l = look
        Group {
            if l.narrow {
                VStack(alignment: .leading, spacing: 2) {
                    tree.frame(maxWidth: .infinity, alignment: .leading).frame(height: 26)
                    TraceLane(look: l).frame(maxWidth: .infinity, minHeight: 18, maxHeight: 18)     // the panel's width (MB-620)
                        .padding(.horizontal, Space.m)
                }
            } else {
                HStack(spacing: Space.s) {
                    tree.frame(width: l.treeWidth, alignment: .leading)
                    TraceLane(look: l).frame(maxWidth: .infinity)                 // the panel's width (MB-620)
                }
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .leading)
        .background(l.selected ? Tone.working.opacity(0.12) : .clear)
        .accessibilityLabel(words)
    }

    private var words: String {
        let l = look
        var w = [l.name, l.dim].filter { !$0.isEmpty }.joined(separator: ", ")
        w += ", \(l.label)"
        if l.error { w += ", error" }
        if l.slowest { w += ", slowest" }
        if l.running { w += ", running" }
        if let n = l.count { w += ", folded, \(n) under it" }
        return w
    }

    private var tree: some View {
        let l = look
        return HStack(spacing: 6) {
            Color.clear.frame(width: CGFloat(l.depth) * PaneTraceView.indent)
                .overlay(alignment: .leading) {
                    HStack(spacing: PaneTraceView.indent - 1) {                 // a guide for each level it's under
                        ForEach(0..<l.depth, id: \.self) { _ in Rectangle().fill(LookEdge()).frame(width: 1) }
                    }
                    .padding(.leading, 7)
                }
            Image(systemName: "chevron.right")
                .font(.caption2.weight(.semibold)).foregroundStyle(.secondary)
                .rotationEffect(.degrees(l.open ? 90 : 0))
                .frame(width: 12)
                .opacity(l.foldable ? 1 : 0)
            icon
            Text(l.name)
                .fontWeight(l.kind == .agent ? .semibold : l.kind == .run ? .medium : .regular)
                .lineLimit(1)
                .layoutPriority(1)
            if !l.dim.isEmpty {
                Text(l.dim).foregroundStyle(.secondary).lineLimit(1).truncationMode(.tail)
            }
            Spacer(minLength: 2)
            if l.error || l.errorsBelow > 0 {
                Image(systemName: "exclamationmark.triangle.fill").foregroundStyle(Tone.needsYou).font(.caption)
                    .help(l.error ? "Error" : "\(l.errorsBelow) error\(l.errorsBelow == 1 ? "" : "s") in it")
            }
            if l.running { Circle().fill(Tone.working).frame(width: 7, height: 7) }
            if let n = l.count {
                Text("+\(n.formatted())").font(.caption.weight(.semibold).monospacedDigit()).foregroundStyle(.secondary)
                    .padding(.horizontal, 6).padding(.vertical, 1)
                    .background(Color.primary.opacity(0.08), in: RoundedRectangle(cornerRadius: Radius.chip, style: .continuous))
            }
        }
        .font(.callout)
        .padding(.leading, l.narrow ? Space.m : Space.s)
        .padding(.trailing, Space.s)
    }

    @ViewBuilder private var icon: some View {
        let l = look
        if let agent = l.agent {
            RefLink(Ref.member(agent)) { HandleAvatar(handle: agent, size: 20) }     // the agent's profile (MB-660)
                .help("Open @\(agent)")
        } else {
            Image(systemName: l.symbol)
                .font(.caption.weight(.semibold))
                .foregroundStyle(l.kind == .llm ? Tone.highlight : l.tint == .error ? Tone.needsYou : l.kind == .run ? .secondary : Tone.working)
                .frame(width: 20, height: 20)
                .background(LookSurface(), in: RoundedRectangle(cornerRadius: 5, style: .continuous))
                .overlay(RoundedRectangle(cornerRadius: 5, style: .continuous).strokeBorder(LookEdge()))
        }
    }
}

extension TraceRowView.Tint {
    var color: Color {
        switch self {
        case .model: Tone.highlight
        case .tool: Tone.working
        case .error: Tone.needsYou
        case .parent: Color.primary
        }
    }
}

/// A row's bar: the axis's grid and breaks, the bar (a folded row's calls marked along it), its time and cost after
/// it (else before it, else inside its end, clear of the playhead where it can be), SLOWEST, and the playhead while
/// it's live.
private struct TraceLane: View {
    let look: TraceRowView.Look

    var body: some View {
        Canvas { context, size in
            let l = look, w = size.width, mid = size.height / 2
            let axis = l.axis
            for tick in axis.ticks(width: w) where tick.x > 0.5 {
                context.fill(Path(CGRect(x: tick.x, y: 0, width: 1, height: size.height)), with: .color(.primary.opacity(0.06)))
            }
            for b in axis.breaks {
                let (a, z) = axis.place(b)
                context.fill(Path(CGRect(x: a * w, y: 0, width: max((z - a) * w, 3), height: size.height)),
                             with: .color(.primary.opacity(0.05)))
            }
            let x0 = axis.x(l.start) * w
            let x1 = max(axis.x(max(l.end, l.start)) * w, x0 + 2)            // an end before its start: clamped
            let left = max(-4, x0), right = min(w + 4, x1)
            let barH: CGFloat = l.narrow ? 12 : 16
            let bar = CGRect(x: left, y: mid - barH / 2, width: max(2, right - left), height: barH)
            let shape = Path(roundedRect: bar, cornerRadius: min(5, barH / 3))
            let color = l.tint.color
            if right >= 0 && left <= w {
                if l.tint == .parent {
                    context.fill(shape, with: .color(.primary.opacity(0.07)))
                    context.stroke(shape, with: .color(.primary.opacity(l.selected ? 0.5 : 0.22)), lineWidth: 1)
                } else if l.running {
                    context.fill(shape, with: .linearGradient(Gradient(colors: [color.opacity(0.18), color.opacity(0.5)]),
                                                              startPoint: CGPoint(x: bar.minX, y: 0), endPoint: CGPoint(x: bar.maxX, y: 0)))
                    context.stroke(shape, with: .color(color.opacity(0.7)), style: StrokeStyle(lineWidth: 1, dash: [3, 2]))
                } else {
                    context.fill(shape, with: .color(color.opacity(l.tint == .error ? 0.3 : 0.2)))
                    context.stroke(shape, with: .color(color.opacity(l.selected ? 1 : 0.6)), lineWidth: 1)
                }
                // a folded row's calls, as marks along its bar
                if !l.marks.isEmpty {
                    var model = Path(), tool = Path(), error = Path()
                    let top = bar.minY + 3, h = max(barH - 6, 3)
                    for m in l.marks {
                        let a = axis.x(m.start) * w, z = max(axis.x(m.end) * w, a + 1)
                        let r = CGRect(x: max(a, bar.minX + 1), y: top, width: max(min(z, bar.maxX - 1) - max(a, bar.minX + 1), 1), height: h)
                        switch m.tint {
                        case .model: model.addRect(r)
                        case .error: error.addRect(r)
                        default: tool.addRect(r)
                        }
                    }
                    context.fill(model, with: .color(Tone.highlight.opacity(0.85)))
                    context.fill(tool, with: .color(Tone.working.opacity(0.85)))
                    context.fill(error, with: .color(Tone.needsYou))
                }
            }
            // its time and cost: after the bar, else before it, else inside its end; with SLOWEST when it's the slowest
            let words = context.resolve(Text(l.label).font(l.narrow ? .caption2 : .caption).monospacedDigit()
                .foregroundStyle(l.error ? AnyShapeStyle(Tone.needsYou) : AnyShapeStyle(.secondary)))
            let size0 = words.measure(in: CGSize(width: w, height: size.height))
            let badge = context.resolve(Text("SLOWEST").font(.caption2.weight(.bold)).tracking(0.5).foregroundStyle(Tone.warm))
            let badgeSize = l.slowest ? badge.measure(in: size) : .zero
            let need = size0.width + 6 + (l.slowest ? badgeSize.width + 14 : 0)
            // now, while it's live: under the labels, which keep clear of it where they can (loupe, 17979 [19322])
            let now: CGFloat? = l.playhead.map { axis.x($0) * w }.flatMap { $0 >= 0 && $0 <= w ? $0 : nil }
            if let now {
                context.fill(Path(CGRect(x: now, y: 0, width: 1.5, height: size.height)), with: .color(Tone.working.opacity(0.75)))
            }
            func clear(_ a: CGFloat) -> Bool { now.map { a + need + 2 < $0 || a - 2 > $0 + 1.5 } ?? true }
            let after = right + need + 4 <= w ? right + 6 : nil
            let before = left - need - 4 >= 0 ? left - need - 2 : nil
            let within = right - max(left, 0) >= need + 8 ? right - need - 4 : nil
            var at: CGFloat?
            var inside = false
            if let a = after, clear(a) { at = a }
            else if let a = before, clear(a) { at = a }
            else if let a = within { at = a; inside = true }
            else if let a = after ?? before { at = a; inside = true }  // nowhere clear of now: on a backing, over it
            if let at {
                if inside {                                              // over the bar's marks: on a backing, to read
                    let back = CGRect(x: at - 4, y: mid - size0.height / 2 - 1, width: size0.width + 8, height: size0.height + 2)
                    context.fill(Path(roundedRect: back, cornerRadius: 4), with: .style(.background))
                }
                context.draw(words, at: CGPoint(x: at, y: mid), anchor: .leading)
                if l.slowest {
                    let r = CGRect(x: at + size0.width + 8, y: mid - badgeSize.height / 2 - 1, width: badgeSize.width + 10, height: badgeSize.height + 2)
                    context.fill(Path(roundedRect: r, cornerRadius: 4), with: .color(Tone.warm.opacity(Fill.chip)))
                    context.draw(badge, at: CGPoint(x: r.midX, y: mid))
                }
            }
        }
        .accessibilityHidden(true)
    }
}

/// A span's card: what it is and its state, how long it took, when it started, its cost and tokens, and its input and
/// output once the extension has put them in.
private struct TraceCard: View {
    let span: PaneTrace.Span
    let trace: PaneTrace
    let tree: PaneTrace.Tree
    let index: Int
    let now: Double
    /// its input and output were asked for a moment ago
    let asking: Bool
    let close: () -> Void

    var body: some View {
        let running = span.state == .running && trace.state == .live
        let end = running ? now : max(span.end ?? now, span.start)
        VStack(alignment: .leading, spacing: Space.s) {
            HStack(alignment: .top, spacing: Space.s) {
                Image(systemName: TraceText.symbol(span))
                    .font(.body.weight(.semibold))
                    .foregroundStyle(span.kind == .llm || span.kind == .agent ? Tone.highlight : Tone.working)
                    .frame(width: 32, height: 32)
                    .background(LookSurface(), in: RoundedRectangle(cornerRadius: Radius.control, style: .continuous))
                    .overlay(RoundedRectangle(cornerRadius: Radius.control, style: .continuous).strokeBorder(LookEdge()))
                VStack(alignment: .leading, spacing: 1) {
                    if let url = span.link {                        // the run's page, the agent's profile (MB-660)
                        RefLink(url) { Text(span.name).font(.headline).foregroundColor(Tone.new).lineLimit(1) }
                    } else {
                        Text(span.name).font(.headline).lineLimit(1)
                    }
                    Text(RefLinks.linked(TraceText.kind(span), span.named)).font(.caption).foregroundStyle(.secondary)
                }
                Spacer(minLength: Space.s)
                state(running)
                Button(action: close) { Image(systemName: "xmark").font(.caption.weight(.semibold)) }
                    .buttonStyle(.plain).foregroundStyle(.secondary).clickable()
                    .help("Close (Esc)")
                    .accessibilityLabel("Close")
            }
            Grid(alignment: .leading, horizontalSpacing: Space.m, verticalSpacing: Space.s) {
                let cells = self.cells(end: end, running: running)
                ForEach(Array(stride(from: 0, to: cells.count, by: 3)), id: \.self) { r in
                    GridRow {
                        ForEach(cells[r..<min(r + 3, cells.count)]) { cell in
                            VStack(alignment: .leading, spacing: 1) {
                                Text(cell.label.uppercased()).font(.caption2.weight(.semibold)).tracking(0.5).foregroundStyle(.secondary)
                                Text(cell.value).font(.callout.monospacedDigit())
                                    .foregroundStyle(cell.quiet ? AnyShapeStyle(.secondary) : AnyShapeStyle(.primary))
                            }
                        }
                    }
                }
            }
            .padding(Space.s)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(Color.primary.opacity(0.04), in: RoundedRectangle(cornerRadius: Radius.control, style: .continuous))
            // a tool's input and output, a model call's answer, a run's prompt (its input: patchbay's `open`)
            switch span.kind {
            case .tool:
                io("Input", span.input, running: running)
                io("Output", span.output, running: running)
            case .llm:
                if span.input != nil { io("Input", span.input, running: running) }
                io("Output", span.output, running: running)
            case .run, .task:
                io("Input", span.input, running: false)
            case .agent:
                EmptyView()
            }
        }
        .padding(Space.m)
        .background(LookSurface(), in: RoundedRectangle(cornerRadius: Radius.card, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: Radius.card, style: .continuous).strokeBorder(LookEdge()))
        .shadow(color: .black.opacity(0.12), radius: 12, y: 4)
        .refTargets(span.name, span.refs)                    // ⌥⌘L on the Mac: its run, agent and machine (MB-660)
        .accessibilityIdentifier("trace-card")
    }

    private func state(_ running: Bool) -> some View {
        let (words, color) = running ? ("Running", Tone.working) : span.state == .error ? ("Error", Tone.needsYou) : ("Done", Tone.done)
        return Text(words).font(.caption.weight(.semibold)).foregroundStyle(color)
            .padding(.horizontal, 8).padding(.vertical, 3)
            .background(color.opacity(Fill.chip), in: RoundedRectangle(cornerRadius: Radius.chip, style: .continuous))
    }

    /// One of its numbers; quiet when it says there's none.
    struct Cell: Identifiable {
        let label: String
        let value: String
        var quiet = false
        var id: String { label }
        init(_ label: String, _ value: String, _ quiet: Bool) { self.label = label; self.value = value; self.quiet = quiet }
    }

    private func cells(end: Double, running: Bool) -> [Cell] {
        var out: [Cell] = [Cell("Duration", TraceText.duration(end - span.start), false)]
        var started = "+" + TraceText.duration(span.start)
        if let at = trace.started?.addingTimeInterval(span.start / 1000) { started += " · " + at.formatted(date: .omitted, time: .standard) }
        out.append(Cell("Started", started, false))
        switch span.kind {
        case .agent, .run, .task:
            out.append(Cell("Cost", running ? "when it ends" : TraceText.money(span.cost), running || span.cost == nil))
            var calls: [Int] = []
            func walk(_ i: Int) { calls.append(i); tree.children[i].forEach(walk) }
            tree.children[index].forEach(walk)
            let under = calls.map { tree.spans[$0] }
            if span.kind == .agent { out.append(Cell("Runs", "\(under.filter { $0.kind == .run }.count)", false)) }
            out.append(Cell("Model calls", "\(under.filter { $0.kind == .llm }.count)", false))
            out.append(Cell("Tool calls", "\(under.filter { $0.kind == .tool }.count)", false))
            out.append(Cell("Errors", "\(under.filter { $0.state == .error }.count)", false))
        case .llm:
            out.append(Cell("Cost", span.cost.map { TraceText.money($0) } ?? "per run only", span.cost == nil))
            out.append(Cell("Tokens in", TraceText.count(span.tokensIn), false))
            out.append(Cell("Tokens out", TraceText.count(span.tokensOut), false))
            out.append(Cell("Cached", TraceText.count(span.tokensCached), false))
        case .tool:
            out.append(Cell("Cost", span.cost.map { TraceText.money($0) } ?? "per run only", span.cost == nil))
        }
        return out
    }

    private func io(_ label: String, _ text: String?, running: Bool) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(label.uppercased()).font(.caption2.weight(.semibold)).tracking(0.5).foregroundStyle(.secondary)
            if let text, !text.isEmpty {
                ScrollView {
                    Text(text).font(.mono(.caption)).textSelection(.enabled)
                        .frame(maxWidth: .infinity, alignment: .leading)
                }
                .frame(maxHeight: 120)
                .fixedSize(horizontal: false, vertical: true)
            } else {
                Text(running ? "Still running" : asking ? "Loading…" : "None recorded")
                    .font(.callout).foregroundStyle(.secondary)
            }
        }
        .accessibilityElement(children: .combine)
        .accessibilityIdentifier("trace-card-\(label.lowercased())")
    }
}

/// A trace's agents, each folded to one bar on one time axis: a compact trace's body (TraceCompact), and a running
/// trace's line in the navigator (EXT-70).
struct TraceAgentBars: View {
    let trace: PaneTrace
    let tree: PaneTrace.Tree
    let now: Double
    let width: CGFloat

    var body: some View {
        let axis = tree.axis(scope: nil, now: now)
        VStack(alignment: .leading, spacing: Space.xs) {
            ForEach(tree.roots, id: \.self) { i in
                let s = tree.spans[i]
                HStack(spacing: Space.s) {
                    Text(s.name).font(.caption).lineLimit(1).frame(width: min(140, width * 0.3), alignment: .leading)
                    TraceLane(look: TraceRowView.Look(
                        id: s.id, depth: 0, foldable: true, open: false, name: s.name, dim: "", symbol: "", agent: s.agent,
                        kind: s.kind, error: s.state == .error, errorsBelow: tree.errorsBelow[i], count: tree.below[i],
                        running: trace.state == .live && s.state == .running, start: s.start,
                        end: s.state == .running && trace.state == .live ? now : max(s.end ?? now, s.start),
                        label: TraceText.duration(max((s.state == .running && trace.state == .live ? now : s.end ?? now) - s.start, 0)),
                        tint: s.state == .error ? .error : .parent,
                        marks: tree.calls(under: .span(i)).map { c in
                            let x = tree.spans[c]
                            return TraceRowView.Mark(start: x.start, end: x.state == .running ? now : max(x.end ?? now, x.start),
                                                     tint: x.state == .error ? .error : x.kind == .llm ? .model : .tool)
                        },
                        slowest: false, selected: false, axis: axis, playhead: trace.state == .live ? now : nil,
                        narrow: true, treeWidth: 0, laneWidth: 0))
                    .frame(height: 16)
                }
            }
        }
    }
}

/// A compact trace (EXT-55's Live pane, loupe 17979 [18063]): one line (its title, agents, how long, its cost, Live or
/// when it ended), then each agent's bar folded. ↩ or a tap opens the whole trace.
private struct TraceCompact: View {
    let trace: PaneTrace
    let tree: PaneTrace.Tree
    let now: Double
    let width: CGFloat
    let openWhole: () -> Void

    var body: some View {
        let first = trace.spans.map(\.start).min() ?? 0
        let agents = tree.roots.filter { tree.spans[$0].kind == .agent }.count
        let machines = trace.machines.count
        let took = trace.state == .live ? now - first : trace.totals.ms ?? trace.last - first
        Button(action: openWhole) {
            VStack(alignment: .leading, spacing: Space.xs) {
                HStack(alignment: .firstTextBaseline, spacing: Space.s) {
                    Image(systemName: "sparkle").foregroundStyle(Tone.working)
                    VStack(alignment: .leading, spacing: 1) {
                        Text(trace.title).fontWeight(.semibold).lineLimit(1)
                        Text(["\(agents) agent\(agents == 1 ? "" : "s")" + (machines > 1 ? " on \(machines) machines" : ""),
                              TraceText.duration(took), TraceText.money(trace.totals.cost)]
                            .joined(separator: " · "))
                            .font(.caption).foregroundStyle(.secondary).lineLimit(1).monospacedDigit()
                    }
                    Spacer(minLength: Space.s)
                    if trace.state == .live {
                        TraceStatePill(live: true)
                    } else if let ended = trace.started?.addingTimeInterval(trace.last / 1000) {
                        Text("ended \(Fmt.ago(ended.timeIntervalSince1970))").font(.caption).foregroundStyle(.secondary).lineLimit(1)
                    }
                }
                .font(.callout)
                TraceAgentBars(trace: trace, tree: tree, now: now, width: width)
            }
            .padding(Space.m)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(LookSurface(), in: RoundedRectangle(cornerRadius: Radius.card, style: .continuous))
            .overlay(RoundedRectangle(cornerRadius: Radius.card, style: .continuous).strokeBorder(LookEdge()))
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain).clickable()
        .disabled(trace.channel == nil)
        .contextMenu { RefMenuItems(trace.refs) }        // its channel, agents and machines (MB-660)
        .accessibilityIdentifier("trace-compact")
    }
}

// MB-660: what a trace names opens it: its channel, a run's page, an agent's profile, the machine it ran on.
extension PaneTrace {
    /// its channel's number: `ch_21420` or `21420`
    var channelNumber: Int? { channel.flatMap { Int($0.drop(while: { !$0.isNumber })) } }

    /// what it names, for a menu: its channel, its agents and the machines they're on
    var refs: [RefTarget] {
        var out: [RefTarget] = []
        if let n = channelNumber { out.append(.channel(n, title: title)) }
        var seen = Set<String>()
        for s in spans where s.kind == .agent { if let a = s.agent, seen.insert(a).inserted { out.append(.member(a)) } }
        out += machines.map { RefTarget($0, Ref.machine($0), symbol: RefKind.machine.glyph) }
        return out
    }

    /// its title, a link to its channel when it has one
    var titleLinked: AttributedString {
        var out = AttributedString(title)
        if let n = channelNumber { out.link = Ref.channel(n) }
        return out
    }
}

extension PaneTrace.Span {
    /// what its name opens: a run's page (span `r:5220` is run_5220), an agent's or a sub-agent's profile
    var link: URL? {
        switch kind {
        case .run:
            guard id.hasPrefix("r:"), let n = Int(id.dropFirst(2)) else { return nil }
            return Ref.run("run_\(n)")
        case .agent, .task: return agent.map { Ref.member($0) }
        case .llm, .tool: return nil
        }
    }

    /// what its card names, for ⌥⌘L: itself (a run, an agent), then its agent and machine
    var refs: [RefTarget] {
        var out: [RefTarget] = []
        if let link { out.append(RefTarget(name, link, symbol: RefTargets.symbol(link))) }
        for n in named { if let url = n.url, url != link { out.append(RefTarget(n.name, url, symbol: RefTargets.symbol(url))) } }
        return out
    }

    /// the agent and the machine its kind line names ("Run · @pm-cli · on mac-m4"), each opening its own
    var named: [(name: String, url: URL?)] {
        var out: [(name: String, url: URL?)] = []
        if let agent { out.append(("@" + agent, Ref.member(agent))) }
        if let machine { out.append((machine, Ref.machine(machine))) }
        return out
    }
}
