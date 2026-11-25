import SwiftUI

// The trace navigator (EXT-70; James, 17979 [19168]: "Live traces would instead become the trace navigator (where we
// should be able to see most recent + live traces by default) but then allow us to also search and filter … And the
// trace view itself always opens on the right"; loupe's design [19172], Trace 0.2.0's `traces` block, patchbay [19179]).
// The Live pane lists the traces running now, then the last 7 days by day, each a line; a search (a channel's title, an
// agent) and chips (agent, machine, project) narrow it, and a pasted link opens its channel's trace. Picking one opens
// its trace on the right of the same panel, as a thread opens beside its channel; picking another replaces it, Esc
// closes it, and ⌥↩ (or the button) pops it out into a panel of its own. On a phone the trace takes the whole pane, with
// Back. Every machine's list is one (PaneGroupView): a channel's items join, their agents and machines and totals with
// them. Shared with the Mac, iPhone and iPad.

/// A `traces` block: the trace summaries a machine has, newest activity first, and whether there are older ones.
struct PaneTraceSummaries: Hashable {
    var days = 7
    var more = false
    /// a machine is still reading its week of logs (~20 s the first time)
    var loading = false
    var items: [Item] = []

    struct Item: Hashable, Identifiable {
        let id: String
        var channel: Int?
        var title: String
        var state: PaneTrace.State
        var start: Date?
        /// nil while it runs
        var end: Date?
        var agents: [String] = []
        var machines: [String] = []
        var totals = PaneTrace.Totals()

        /// when anything last happened: its end, or now while it runs
        func last(_ now: Date) -> Date { state == .live ? now : end ?? start ?? .distantPast }
    }

    /// Several machines' lists as one: a channel's items joined (its agents and machines put together, its totals added
    /// up, the earliest start, the latest end), live while any is; running ones first, then the latest activity first.
    static func merged(_ lists: [PaneTraceSummaries], now: Date = Date()) -> PaneTraceSummaries {
        var order: [String] = []
        var byKey: [String: Item] = [:]
        for list in lists {
            for item in list.items {
                let key = item.channel.map { "thread:\($0)" } ?? item.id
                guard var had = byKey[key] else {
                    order.append(key)
                    byKey[key] = item
                    continue
                }
                had.agents += item.agents.filter { !had.agents.contains($0) }        // in the order Trace gives them
                had.machines += item.machines.filter { !had.machines.contains($0) }
                had.start = [had.start, item.start].compactMap { $0 }.min()
                had.state = had.state == .live || item.state == .live ? .live : .done
                had.end = had.state == .live ? nil : [had.end, item.end].compactMap { $0 }.max()
                had.totals = Self.sum(had.totals, item.totals)
                if let start = had.start, let end = had.end { had.totals.ms = end.timeIntervalSince(start) * 1000 }   // first to last
                if had.title.isEmpty { had.title = item.title }
                byKey[key] = had
            }
        }
        let items = order.compactMap { byKey[$0] }.sorted { a, b in
            if (a.state == .live) != (b.state == .live) { return a.state == .live }
            return a.last(now) > b.last(now)
        }
        return PaneTraceSummaries(days: lists.map(\.days).max() ?? 7, more: lists.contains(where: \.more),
                                  loading: lists.contains(where: \.loading), items: items)
    }

    static func sum(_ a: PaneTrace.Totals, _ b: PaneTrace.Totals) -> PaneTrace.Totals {
        func add(_ x: Double?, _ y: Double?) -> Double? { x == nil && y == nil ? nil : (x ?? 0) + (y ?? 0) }
        return PaneTrace.Totals(ms: [a.ms, b.ms].compactMap { $0 }.max(), cost: add(a.cost, b.cost), tokens: add(a.tokens, b.tokens),
                                tokensCached: add(a.tokensCached, b.tokensCached), llmCalls: add(a.llmCalls, b.llmCalls),
                                toolCalls: add(a.toolCalls, b.toolCalls), errors: add(a.errors, b.errors))
    }

    /// What a search and the chips leave: every word in its title or an agent's handle (`@` or not), with that agent,
    /// on that machine, in that project's channels.
    func filtered(_ query: String, agent: String? = nil, machine: String? = nil, channels: Set<Int>? = nil) -> [Item] {
        let words = query.lowercased().split(whereSeparator: \.isWhitespace).map { $0.hasPrefix("@") ? String($0.dropFirst()) : String($0) }
        return items.filter { item in
            if let agent, !item.agents.contains(agent) { return false }
            if let machine, !item.machines.contains(machine) { return false }
            if let channels, !(item.channel.map { channels.contains($0) } ?? false) { return false }
            let text = ([item.title] + item.agents).joined(separator: " ").lowercased()
            return words.allSatisfy { text.contains($0) }
        }
    }

    /// a heading's items: Running, Today, Yesterday, or a day
    struct Section: Hashable {
        let title: String
        var items: [Item]
    }

    /// The running ones, then the rest by day: Today, Yesterday, then the date.
    static func sections(_ items: [Item], now: Date = Date(), calendar: Calendar = .current) -> [Section] {
        var out: [Section] = []
        let running = items.filter { $0.state == .live }
        if !running.isEmpty { out.append(Section(title: "Running", items: running)) }
        let yesterday = calendar.date(byAdding: .day, value: -1, to: now) ?? now
        var date = Date.FormatStyle.dateTime.weekday(.wide).day().month(.abbreviated)
        date.timeZone = calendar.timeZone
        for item in items where item.state != .live {
            let day = item.last(now)
            let title = calendar.isDate(day, inSameDayAs: now) ? "Today" : calendar.isDate(day, inSameDayAs: yesterday) ? "Yesterday"
                : day.formatted(date)
            if out.last?.title == title { out[out.count - 1].items.append(item) } else { out.append(Section(title: title, items: [item])) }
        }
        return out
    }

    /// Where the next page starts: the oldest end in the list.
    var oldestEnd: Date? { items.compactMap(\.end).min() }

    /// Every agent and every machine in the list, by name, for the chips.
    var agents: [String] { Array(Set(items.flatMap(\.agents))).sorted() }
    var machines: [String] { Array(Set(items.flatMap(\.machines))).sorted() }
}

/// A board link to a channel or a post, pasted into the navigator's search: the channel it's in (a post's is asked for).
enum TraceLinks {
    /// `pointman://channel/17979?post=18763` or `pointman://message/18763`: (channel, nil) or (nil, post).
    static func parse(_ text: String) -> (channel: Int?, post: Int?)? {
        let t = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard let url = URL(string: t), let scheme = url.scheme, AppModel.schemes.contains(scheme),
              let host = url.host, let n = Int(url.pathComponents.dropFirst().first ?? "") else { return nil }
        switch host {
        case "thread": return (n, nil)
        case "message", "post": return (nil, n)
        default: return nil
        }
    }
}

struct TraceNavigator: View {
    let summaries: PaneTraceSummaries
    /// the compact waterfalls of the traces running now: a live row draws its agents' bars from its channel's
    let live: [(id: String, trace: PaneTrace)]
    /// asks every machine for the traces that ended before then
    let more: (Date) -> Void
    /// a trace already open on the right, its pane given (the renders and keys-smoke; the app opens one through the hub)
    var shown: (channel: Int, pane: PaneSession)? = nil

    @Environment(AppModel.self) private var model: AppModel?
    /// the pane's extension: a picked trace opens as its `trace` pane
    @Environment(\.paneSource) private var source
    #if os(macOS)
    @Environment(\.panelFocused) private var panelFocused
    @Environment(\.isEnabled) private var isEnabled
    #endif
    @State private var query = ""
    @State private var agent: String?
    @State private var machine: String?
    @State private var project: String?
    @State private var projectChannels: Set<Int>?
    /// the route for a project's channels answered once (release 48): the chip shows only then
    @State private var projectsReady = false
    @State private var selected: String?
    /// the channel whose trace is open on the right
    @State private var opened: Int?
    /// the opened trace has the keys (↩ gave them; Esc in it gives them back)
    @State private var keysInTrace = false
    @State private var slot = UUID()
    @State private var width: CGFloat = 0
    @State private var askedBefore: Date?
    @FocusState private var focus: Focus?

    enum Focus: Hashable { case list, search }

    private var ext: String { source?.ext ?? "trace" }
    private var wide: Bool { width >= 760 }
    private var link: (channel: Int?, post: Int?)? { TraceLinks.parse(query) }
    private var listed: [PaneTraceSummaries.Item] {
        link != nil ? [] : summaries.filtered(query, agent: agent, machine: machine, channels: project == nil ? nil : projectChannels ?? [])
    }

    var body: some View {
        let items = listed
        let sel = items.first { $0.id == selected }?.id ?? items.first?.id
        #if os(macOS)
        let _ = TraceProbe.noteNavigator(items.map(\.id), selected: sel, opened: opened,
                                         keys: keysInTrace ? "trace" : focus.map { $0 == .list ? "list" : "search" })
        #endif
        Group {
            if wide {
                HStack(spacing: 0) {
                    list(items, selected: sel)
                        .frame(width: opened == nil ? nil : min(380, max(300, width * 0.32)))
                        .frame(maxWidth: opened == nil ? CGFloat.infinity : nil)
                    if opened != nil {
                        Divider()
                        trace.frame(maxWidth: .infinity, maxHeight: .infinity)
                    }
                }
            } else if opened != nil {
                VStack(spacing: 0) {                                    // a phone: the trace takes the pane, with Back
                    HStack {
                        Button { close() } label: { Label("Traces", systemImage: "chevron.backward") }
                            .buttonStyle(.plain).foregroundStyle(Tone.working).clickable()
                        Spacer()
                    }
                    .padding(Space.s)
                    trace
                }
            } else {
                list(items, selected: sel)
            }
        }
        .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { width = $0 }
        .onAppear { if let shown, opened == nil { opened = shown.channel } }
        .onDisappear { if let hub = model?.paneHub { hub.close(slot) } }
        .task { await checkProjects() }
        #if os(macOS)
        .onKeyPress(phases: [.down, .repeat]) { key($0, items, selected: sel) }
        .task(id: panelFocused && isEnabled && !keysInTrace) {        // the list's keys while its panel has the focus (MB-619)
            let want = panelFocused && isEnabled && !keysInTrace
            if !want { if focus == .list { focus = nil }; return }
            if focus == nil { focus = .list }
            try? await Task.sleep(for: .milliseconds(120))
            if !Task.isCancelled, focus == nil, !keysInTrace { focus = .list }
        }
        #endif
        .accessibilityIdentifier("trace-navigator")
    }

    // MARK: the list

    private func list(_ items: [PaneTraceSummaries.Item], selected sel: String?) -> some View {
        VStack(spacing: 0) {
            controls
            Divider()
            ScrollViewReader { proxy in
                ScrollView {
                    LazyVStack(alignment: .leading, spacing: 0) {
                        if let link { linkRow(link) }
                        ForEach(PaneTraceSummaries.sections(items), id: \.title) { section in
                            Text(section.title.uppercased()).typeStyle(.label).foregroundStyle(.secondary)
                                .padding(.horizontal, Space.m).padding(.top, Space.m).padding(.bottom, Space.xs)
                            ForEach(section.items) { item in
                                row(item, picked: item.id == sel)
                                    .id(item.id)
                                    .contentShape(Rectangle())
                                    .onTapGesture { selected = item.id; open(item) }
                                    .contextMenu { RefMenuItems(Self.refs(item)) }    // its channel, agents, machines (MB-660)
                                    .refTargets(item.title.isEmpty ? "This trace" : item.title, Self.refs(item), live: item.id == sel)
                            }
                        }
                        if items.isEmpty && link == nil {
                            Text(summaries.loading ? "Reading this week's traces…"
                                 : query.isEmpty && agent == nil && machine == nil && project == nil ? "No traces this week."
                                 : "No trace matches. Esc clears the search.")
                                .font(.callout).foregroundStyle(.secondary).frame(maxWidth: .infinity).padding(Space.l)
                        }
                        if summaries.more, link == nil {
                            Button("Older traces") { older() }
                                .buttonStyle(.bordered).controlSize(.small).font(.smallControl).clickable()
                                .frame(maxWidth: .infinity).padding(Space.m)
                                .onAppear { older() }                     // reached the end: the next page
                        }
                    }
                }
                .onChange(of: sel) { _, id in if let id { proxy.scrollTo(id) } }
            }
            #if os(macOS)
            .focusable()
            .focusEffectDisabled()
            .focused($focus, equals: .list)
            #endif
        }
    }

    private var controls: some View {
        VStack(alignment: .leading, spacing: Space.s) {
            HStack(spacing: Space.xs) {
                Image(systemName: "magnifyingglass").foregroundStyle(.secondary)
                TextField(Self.searchPrompt, text: $query)
                    .textFieldStyle(.plain)
                    .focused($focus, equals: .search)
                    .onSubmit { leaveSearch(opening: true) }
                    #if os(macOS)
                    .onKeyPress(.escape) {
                        if query.isEmpty { leaveSearch(opening: false) } else { query = "" }
                        return .handled
                    }
                    .onKeyPress(.downArrow) { leaveSearch(opening: false); return .handled }
                    #endif
                    .accessibilityIdentifier("trace-search")
                if summaries.loading { MarkLoader().controlSize(.small) }
            }
            .padding(.horizontal, Space.s).padding(.vertical, 6)
            .background(LookTrack().opacity(0.4), in: RoundedRectangle(cornerRadius: Radius.control, style: .continuous))
            ScrollView(.horizontal) {
                HStack(spacing: Space.xs) {
                    chip("Agent", value: agent.map { "@\($0)" }, options: summaries.agents.map { (id: $0, title: "@\($0)") }) { agent = $0 }
                    chip("Machine", value: machine, options: summaries.machines.map { (id: $0, title: $0) }) { machine = $0 }
                    if projectsReady {
                        chip("Project", value: project, options: (model?.projects.projects ?? []).compactMap { p in p.ref.map { (id: $0, title: $0) } }) { key in
                            project = key
                            Task { await loadProject(key) }
                        }
                    }
                }
            }
            .scrollIndicators(.never)
        }
        .padding(Space.m)
        .font(.callout)
    }

    private static var searchPrompt: String {
        #if os(macOS)
        let k = Keys.shared.symbols("trace.filter")
        return k.isEmpty ? "Search traces, or paste a link" : "Search traces, or paste a link   \(k)"
        #else
        return "Search traces, or paste a link"
        #endif
    }

    /// A chip: its name, or what's picked, and a menu of choices and Any.
    private func chip(_ name: String, value: String?, options: [(id: String, title: String)], pick: @escaping (String?) -> Void) -> some View {
        Menu {
            Button("Any \(name.lowercased())") { pick(nil) }
            Divider()
            ForEach(options.indices, id: \.self) { i in Button(options[i].title) { pick(options[i].id) } }
        } label: {
            HStack(spacing: 4) {
                Text(value ?? name)
                Image(systemName: "chevron.down").font(.caption2.weight(.semibold))
            }
            .font(.caption.weight(.medium))
            .foregroundStyle(value == nil ? AnyShapeStyle(.secondary) : AnyShapeStyle(Tone.working))
            .padding(.horizontal, 8).padding(.vertical, 4)
            .background((value == nil ? Color.primary : Tone.working).opacity(value == nil ? 0.06 : Fill.chip),
                        in: RoundedRectangle(cornerRadius: Radius.chip, style: .continuous))
        }
        .menuStyle(.button).buttonStyle(.plain).menuIndicator(.hidden).fixedSize()
        .accessibilityIdentifier("trace-chip-\(name.lowercased())")
    }

    /// A trace's line: its title, agents and machines, how long and what it cost, and Live or when it ended; a live one's
    /// agents' bars under it, from its compact waterfall.
    private func row(_ item: PaneTraceSummaries.Item, picked: Bool) -> some View {
        let bars = item.state == .live ? item.channel.flatMap { t in live.first { Self.channel($0.trace.channel) == t }?.trace } : nil
        let agents = Self.agents(item, drawn: bars)
        let took = item.state == .live ? item.start.map { Date().timeIntervalSince($0) * 1000 } ?? 0     // running: until now
            : item.totals.ms ?? item.start.map { (item.end ?? Date()).timeIntervalSince($0) * 1000 } ?? 0
        let meta = ["\(agents.count) agent\(agents.count == 1 ? "" : "s")" + (item.machines.count > 1 ? " on \(item.machines.count) machines" : ""),
                    TraceText.duration(took), TraceText.money(item.totals.cost)].joined(separator: " · ")
        return VStack(alignment: .leading, spacing: 3) {
            HStack(alignment: .firstTextBaseline, spacing: Space.s) {
                Text(item.title.isEmpty ? item.channel.map { "Thread \($0)" } ?? "A trace" : item.title)
                    .fontWeight(.semibold).lineLimit(1)
                Spacer(minLength: Space.s)
                if item.state == .live {
                    HStack(spacing: 4) { Circle().fill(Tone.working).frame(width: 6, height: 6); Text("Live") }
                        .font(.caption.weight(.semibold)).foregroundStyle(Tone.working)
                } else if let end = item.end {
                    Text(Fmt.ago(end.timeIntervalSince1970)).font(.mono(.caption)).foregroundStyle(.secondary).lineLimit(1)
                }
            }
            Text(meta).font(.caption).foregroundStyle(.secondary).lineLimit(1).monospacedDigit()
            if !agents.isEmpty, bars == nil {                              // a running row's bars name its agents
                Text(RefLinks.linked(agents.map { "@\($0)" }.joined(separator: " "), agents.map { ("@" + $0, Ref.member($0)) }))   // each opens (MB-660)
                    .font(.caption).foregroundStyle(.tertiary).lineLimit(1)
            }
            if let bars {
                TraceBars(trace: bars, width: wide && opened != nil ? 320 : max(width - Space.m * 2, 200)).padding(.top, 2)
            }
        }
        .padding(.horizontal, Space.m).padding(.vertical, Space.s)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(picked && PaneTraceList.ringed ? Tone.working.opacity(0.12) : .clear)   // the keys' pick, on the Mac
        .overlay(alignment: .leading) {                                 // the one open on the right: an accent bar of its own
            if opened != nil && opened == item.channel { Rectangle().fill(Tone.working).frame(width: 3) }
        }
        .accessibilityElement(children: .combine)
        .accessibilityIdentifier("trace-item-\(item.id)")
    }

    /// What a trace's row names, for its menu: its channel, then its agents and machines (MB-660).
    static func refs(_ item: PaneTraceSummaries.Item) -> [RefTarget] {
        var out: [RefTarget] = []
        if let t = item.channel { out.append(.channel(t, title: item.title.isEmpty ? nil : item.title)) }
        out += item.agents.map { RefTarget.member($0) }
        out += item.machines.map { RefTarget($0, Ref.machine($0), symbol: RefKind.machine.glyph) }
        return out
    }

    private func linkRow(_ link: (channel: Int?, post: Int?)) -> some View {
        Button { Task { await openLink(link) } } label: {
            Label(link.channel.map { "Open thread \($0)'s trace" } ?? "Open the trace of post \(link.post ?? 0)'s thread",
                  systemImage: "arrow.right.circle")
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(Space.m)
        }
        .buttonStyle(.plain).foregroundStyle(Tone.working).clickable()
        .accessibilityIdentifier("trace-link")
    }

    // MARK: the trace on the right

    @ViewBuilder private var trace: some View {
        if let pane = model?.paneHub?.session(slot).flatMap({ Self.isTrace($0, of: opened) ? $0 : nil })   // not the one it replaces
                    ?? shown.flatMap({ $0.channel == opened ? $0.pane : nil }) {
            VStack(spacing: 0) {
                if wide {                                           // a phone has Back instead
                    HStack(spacing: Space.s) {
                        Spacer()
                        #if os(macOS)
                        Button { popOut(opened) } label: { Label("Open in a Panel", systemImage: "rectangle.portrait.and.arrow.right") }
                            .labelStyle(.iconOnly).buttonStyle(.plain).foregroundStyle(.secondary).clickable()
                            .help("Open in a panel of its own (⌥↩)")
                        #endif
                        Button { close() } label: { Image(systemName: "xmark") }
                            .buttonStyle(.plain).foregroundStyle(.secondary).clickable()
                            .help("Close (Esc)")
                    }
                    .padding(.horizontal, Space.m).padding(.top, Space.s)
                }
                PaneView(pane: pane, connected: model?.paneHub?.connected ?? true)   // a given pane (renders) has no stream to wait for
                    #if os(macOS)
                    .environment(\.panelFocused, panelFocused && keysInTrace)    // the keys go in with ↩, out with Esc
                    #endif
            }
            .accessibilityIdentifier("trace-opened")
        } else {
            MarkLoader().frame(maxWidth: .infinity, maxHeight: .infinity)
        }
    }

    /// A running row's agents: those its bars draw (its live trace's), then any more the summary has, each once.
    static func agents(_ item: PaneTraceSummaries.Item, drawn: PaneTrace?) -> [String] {
        let drawing = drawn?.spans.filter { $0.kind == .agent && $0.parent == nil }
            .map { $0.agent ?? ($0.name.hasPrefix("@") ? String($0.name.dropFirst()) : $0.name) } ?? []
        var out: [String] = []
        for a in drawing + item.agents where !out.contains(a) { out.append(a) }
        return out
    }

    /// A trace's channel, as a number (`17979` or `thr_17979`).
    static func channel(_ id: String?) -> Int? {
        guard let id else { return nil }
        return Int(id.hasPrefix("thr_") ? String(id.dropFirst(4)) : id)
    }

    /// The pane's a trace of that channel (a picked one replaces the last when it's open, not before).
    static func isTrace(_ pane: PaneSession, of channel: Int?) -> Bool {
        guard let channel, let r = pane.request else { return true }
        return r.open != "trace" || r.target == .object(["thread": .number(Double(channel))])
    }

    /// A picked trace's request: Trace's `trace` pane for its channel, on every machine that runs it.
    static func request(ext: String, channel: Int) -> PaneRequest {
        PaneRequest(ext: ext, open: "trace", target: .object(["thread": .number(Double(channel))]))
    }

    private func open(_ item: PaneTraceSummaries.Item, keys: Bool = false) {
        guard let channel = item.channel else { return }
        open(channel: channel, keys: keys)
    }

    private func open(channel: Int, keys: Bool) {
        opened = channel
        keysInTrace = keys
        guard let hub = model?.paneHub else { return }
        let r = Self.request(ext: ext, channel: channel)
        Task { try? await hub.open(r, in: slot) }
    }

    private func close() {
        opened = nil
        keysInTrace = false
        model?.paneHub?.close(slot)
        #if os(macOS)
        focus = .list
        #endif
    }

    #if os(macOS)
    /// A channel's trace into a panel of its own, where there's room (PanelsView's openPanel), and gone from the right.
    private func popOut(_ channel: Int?) {
        guard let channel else { return }
        let content = PanelContent(kind: .pane, pane: .ext(ext, open: "trace", target: .object(["thread": .number(Double(channel))])))
        if TraceProbe.on { TraceProbe.popped = content }
        NotificationCenter.default.post(name: Notification.Name("mb.openPanel"), object: content)
        close()
    }
    #endif

    private func openLink(_ link: (channel: Int?, post: Int?)) async {
        var channel = link.channel
        if channel == nil, let post = link.post, let api = model?.api { channel = (try? await api.message(post))?.channelId }
        guard let channel else { return }
        query = ""
        open(channel: channel, keys: true)
    }

    private func older() {
        guard let before = summaries.oldestEnd, before != askedBefore else { return }
        askedBefore = before
        more(before)
    }

    // MARK: projects

    /// The project chip shows once core answers for a project's channels (release 48): until then it's hidden, not broken.
    private func checkProjects() async {
        await model?.refreshProjectKeys()
        guard let key = model?.projects.projects.lazy.compactMap(\.ref).first, let api = model?.api else { return }
        projectsReady = (try? await api.projectChannels(key)) != nil
    }

    private func loadProject(_ key: String?) async {
        guard let key, let api = model?.api else { projectChannels = nil; return }
        projectChannels = (try? await api.projectChannels(key)).map(Set.init)
    }

    // MARK: keys

    private func leaveSearch(opening: Bool) {
        #if os(macOS)
        focus = .list
        #endif
        if opening, let link { Task { await openLink(link) } }
    }

    #if os(macOS)
    /// keys.toml's trace.*: j/k and gg/G move, ↩ opens on the right (and gives it the keys), ⌥↩ pops it out, / searches,
    /// Esc gives the keys back from the trace, then closes it, then clears the search.
    private func key(_ press: KeyPress, _ items: [PaneTraceSummaries.Item], selected sel: String?) -> KeyPress.Result {
        if keysInTrace {                        // the trace's own keys come first; of what it lets through, Esc and ⌥↩
            guard press.key == .escape || press.key == .return && press.modifiers.contains(.option) else { return .ignored }
            switch Keys.shared.pressed(in: "trace") {
            case .act("trace.close"): keysInTrace = false; focus = .list
            case .act("trace.pop_out"): popOut(opened)
            default: return .ignored
            }
            return .handled
        }
        // the trace gave the keys back, so the list has them unless the search does: not `focus == .list`, which
        // AppKit makes true a moment after `focus = .list` (on a busy Mac over 0.2 s), and a second Esc that
        // came sooner was lost, leaving the trace open (MB-779)
        guard focus != .search else { return .ignored }
        let at = items.firstIndex { $0.id == sel } ?? 0
        func pick(_ i: Int) { if items.indices.contains(i) { selected = items[i].id } }
        switch Keys.shared.pressed(in: "trace") {
        case .act("trace.next"): pick(min(at + 1, items.count - 1))
        case .act("trace.previous"): pick(max(at - 1, 0))
        case .act("trace.first"): pick(0)
        case .act("trace.last"): pick(items.count - 1)
        case .act("trace.card"), .act("trace.unfold"):
            if let link { Task { await openLink(link) } } else if items.indices.contains(at) { open(items[at], keys: true) }
        case .act("trace.pop_out"): if items.indices.contains(at) { popOut(items[at].channel) }
        case .act("trace.filter"): focus = .search
        case .act("trace.close"):
            if opened != nil { close() } else if !query.isEmpty || agent != nil || machine != nil || project != nil {
                query = ""; agent = nil; machine = nil; project = nil
            } else { return .ignored }
        case .hold: return .handled
        default: return .ignored
        }
        return .handled
    }
    #endif
}

/// A running trace's agents' bars, as the Live list drew them (TraceAgentBars), under its line in the navigator.
struct TraceBars: View {
    let trace: PaneTrace
    let width: CGFloat

    var body: some View {
        let tree = PaneTrace.Tree(trace)
        TimelineView(.periodic(from: .now, by: 1)) { t in
            TraceAgentBars(trace: trace, tree: tree, now: trace.now(at: t.date), width: width)
        }
    }
}

extension PaneBlock {
    /// a `traces` list's id and what's in it (the navigator's)
    var traceList: (id: String, summaries: PaneTraceSummaries)? {
        if case .traces(let s) = kind { (id, s) } else { nil }
    }
}
