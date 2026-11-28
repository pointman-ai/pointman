import SwiftUI

/// The telemetry board: what the agents used (tokens, working time, woken runs), who wrote to whom,
/// and each machine's CPU, memory, GPU and temperature. The board keeps the layout (which panels,
/// how big, in what order: GetTelemetry, changed with UpdateTelemetryLayout or the
/// update_telemetry_layout MCP tool) and turns each panel into a chart spec, so this is the same chart
/// cards a posted chart draws. Shared with the Mac.
struct TelemetryView: View {
    @Environment(AppModel.self) private var model
    @Environment(\.scenePhase) private var scenePhase
    @Environment(\.paneHidden) private var paneHidden
    @State private var days = 7
    @State private var breakdown = TelemetryBreakdown.agent
    @State private var request = TelemetryRequestState()
    @State private var visible = false
    @State private var windowShows = true
    private var canRefresh: Bool { visible && windowShows && !paneHidden && scenePhase == .active }
    private var panels: [TelemetryPanel] { request.board?.panels ?? [] }
    private var board: TelemetryBoard? { request.board }
    @State private var width: CGFloat = 0
    /// a point tapped on a panel that can show its events (MB-57)
    @State private var picked: DrillPick?
    #if os(macOS)
    @Environment(Navigator.self) private var nav: Navigator?
    #endif

    init(board: TelemetryBoard? = nil) {
        _request = State(initialValue: TelemetryRequestState(board: board))
    }

    private var period: some View {
        Picker("Period", selection: $days) {
            Text("Today").tag(1)
            Text("7 days").tag(7)
            Text("30 days").tag(30)
        }
        .pickerStyle(.segmented)
        .labelsHidden()
    }

    private var controls: some View {
        VStack(alignment: .leading, spacing: Space.s) {
            period
            Picker("Break down by", selection: $breakdown) {
                ForEach(TelemetryBreakdown.allCases) { group in
                    Text(group.title).tag(group)
                }
            }
            .pickerStyle(.menu)
            .accessibilityIdentifier("telemetry-breakdown")
            #if os(iOS)
            .frame(minHeight: 44)
            .contentShape(Rectangle())
            #else
            .frame(minHeight: 24)
            .help("Choose how usage is grouped")
            #endif
        }
    }

    private struct RefreshKey: Equatable {
        let days: Int
        let breakdown: TelemetryBreakdown
        let active: Bool
    }

    /// a chart the board can add, from the ones it has (its layout's `addable`)
    @ViewBuilder private var addPanel: some View {
        if let board, !board.addable.isEmpty {
            Menu {
                ForEach(board.addable) { o in
                    Button { Task { await add(o) } } label: {
                        Text(o.title)
                        if let d = o.description { Text(d) }
                    }
                }
            } label: { Label("Add Panel", systemImage: "plus") }
            #if os(macOS)
            .menuStyle(.button).buttonStyle(.borderless).fixedSize()
            #endif
            .accessibilityIdentifier("add-panel")
        }
    }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 12) {
                #if os(macOS)
                // a panel on the Mac (James, channel 5179 [12954]): its own header, not the window's title or toolbar
                HStack(spacing: 12) {
                    controls
                    addPanel
                }
                #else
                controls
                #endif
                if let error = request.error {
                    VStack(alignment: .leading, spacing: Space.s) {
                        Text(error).font(.callout).foregroundStyle(.secondary)
                        Button("Try Again") { Task { await load() } }
                    }
                }
                TelemetryPanels(panels: panels, width: width,
                                onPick: { events, day in picked = DrillPick(events: events, day: day) },
                                onRemove: { panel in Task { await remove(panel) } })
            }
            .padding()
            .frame(maxWidth: .infinity, alignment: .leading)   // the period picker stays put while the panels load
            .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { width = $0 }
        }
        #if os(iOS)
        .lookSky()                                  // the theme's sky, as the iPhone's other screens
        .navigationTitle("Telemetry")
        .toolbar { if let board, !board.addable.isEmpty { ToolbarItem { addPanel } } }
        #endif
        .overlay { if request.loading && panels.isEmpty { MarkLoader() } }
        .refreshable { await load() }
        .onAppear { visible = true }
        .onDisappear {
            visible = false
            request.cancel()
        }
        #if os(macOS)
        .background(WindowShows { windowShows = $0 })
        #endif
        .onChange(of: canRefresh) { _, active in
            if !active { request.cancel() }
        }
        .task(id: RefreshKey(days: days, breakdown: breakdown, active: canRefresh)) {
            guard canRefresh else { return }
            await load()
            while !Task.isCancelled {
                do { try await Task.sleep(for: .seconds(60)) }
                catch { return }
                await load()
            }
        }
        .sheet(item: $picked) { pick in
            TelemetryEventsSheet(pick: pick) { channel in
                picked = nil
                #if os(macOS)
                nav?.open(.channel(channel, focus: nil))
                #else
                model.open(.channel(channel))
                #endif
            }
        }
    }

    /// Puts a panel on the board (an extension's among them), at its own size, at the end.
    private func add(_ o: TelemetryBoard.Option) async {
        guard let api = model.api, let board else { return }
        await save(api, board.current + [TelemetryBoard.Slot(panel: o.panel, size: o.size ?? "medium")])
    }

    /// Takes a panel off the board.
    private func remove(_ panel: String) async {
        guard let api = model.api, let board else { return }
        await save(api, board.current.filter { $0.panel != panel })
    }

    private func save(_ api: API, _ layout: [TelemetryBoard.Slot]) async {
        do {
            try await api.setTelemetryLayout(layout)
            await load()
        } catch {
            request.error = LoadFailure.line("Couldn't change the board", error)
        }
    }

    private func load() async {
        guard canRefresh, let api = model.api else { return }
        let days = days, breakdown = breakdown
        await request.load { try await api.telemetry(days: days, groupBy: breakdown) }
    }
}

/// The real telemetry grid, without scrolling, lifecycle tasks or native window probes.
/// Render tests use this same view with an explicit width so its first layout is complete.
struct TelemetryPanels: View {
    let panels: [TelemetryPanel]
    let width: CGFloat
    var onPick: (String, Date) -> Void = { _, _ in }
    var onRemove: (String) -> Void = { _ in }
    #if os(macOS)
    private let tapHint = "Click a bar for its events"
    #else
    private let tapHint = "Tap a bar for its events"
    #endif

    /// A grid of 4 columns, or 2 when narrow (a phone, the Mac's middle column): a small panel
    /// takes one, medium half the row, full all of it.
    private var columns: Int { width < 560 ? 2 : 4 }

    var body: some View {
        Grid(horizontalSpacing: 12, verticalSpacing: 12) {
            ForEach(Array(rows.enumerated()), id: \.offset) { _, row in
                GridRow(alignment: .top) {
                    ForEach(row, id: \.panel) { p in
                        ChartCard(spec: p.spec, height: height(p))
                            .environment(\.chartPick, p.drill.map { drill in { day in onPick(drill.events, day) } })
                            .environment(\.chartCellLink) { field, words in       // a machine's name opens it (MB-660)
                                field == "machine" && !words.isEmpty && words != "–" ? Ref.machine(words) : nil
                            }
                            .overlay(alignment: .bottomTrailing) {
                                if p.drill != nil {
                                    Text(tapHint).font(.caption2).foregroundStyle(.secondary).padding(8)
                                }
                            }
                            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
                            .contextMenu {
                                Button("Remove from Board", systemImage: "minus.circle") { onRemove(p.panel) }
                            }
                            .gridCellColumns(span(p))
                    }
                    let left = columns - row.reduce(0) { $0 + span($1) }
                    if left > 0 { Color.clear.frame(height: 0).gridCellColumns(left) }
                }
            }
        }
    }

    private func span(_ p: TelemetryPanel) -> Int {
        switch p.size {
        case "small": 1
        case "medium": 2
        default: columns
        }
    }

    /// Panels in rows that fill the grid, in the board's order.
    private var rows: [[TelemetryPanel]] {
        var out: [[TelemetryPanel]] = [], row: [TelemetryPanel] = [], used = 0
        for p in panels {
            let s = span(p)
            if used + s > columns, !row.isEmpty {
                out.append(row)
                row = []
                used = 0
            }
            row.append(p)
            used += s
        }
        if !row.isEmpty { out.append(row) }
        return out
    }

    /// A ranking (one bar per agent or model) or a table gets room for each row.
    private func height(_ p: TelemetryPanel) -> CGFloat {
        let spec = p.spec
        if spec.type == "stat" { return 90 }
        if spec.type == "table" { return CGFloat(max(2, spec.data.rows.count)) * 28 + 40 }
        guard spec.type == "bar", spec.encoding.y?.type == "nominal" else { return 200 }
        return CGFloat(max(3, spec.data.rows.count)) * 26 + 36
    }
}

/// The typed API's groupBy values, shared by the selector and the request.
enum TelemetryBreakdown: String, CaseIterable, Identifiable {
    case agent, model, harness, machine, total
    var id: String { rawValue }
    var title: String { rawValue.capitalized }
}

/// Serializes refreshes, including pull-to-refresh and layout changes. Cancelled requests must
/// finish before the next starts, and can never replace the newly selected period or grouping.
@MainActor @Observable
final class TelemetryRequestState {
    var board: TelemetryBoard?
    var error: String?
    private(set) var loading = false
    private var current: Task<Void, Never>?
    private var generation = UUID()

    init(board: TelemetryBoard? = nil) { self.board = board }

    func cancel() {
        generation = UUID()
        current?.cancel()
        loading = false
    }

    func load(fetch: @escaping @MainActor () async throws -> TelemetryBoard) async {
        guard !Task.isCancelled else { return }
        let previous = current
        previous?.cancel()
        let id = UUID()
        generation = id
        loading = true
        let task = Task { @MainActor in
            await previous?.value
            guard !Task.isCancelled else { return }
            do {
                let got = try await fetch()
                guard !Task.isCancelled, generation == id else { return }
                board = got
                error = nil
            } catch {
                guard !Task.isCancelled, generation == id else { return }
                self.error = LoadFailure.line("Couldn't load telemetry", error)
            }
        }
        current = task
        await withTaskCancellationHandler {
            await task.value
        } onCancel: {
            task.cancel()
        }
        if generation == id {
            loading = false
            current = nil
        }
    }
}

/// The board: its panels with what to draw, every panel there is (extensions' among them,
/// `rota/accounts@mac-m4`, MB-276), and its saved layout when core sends it.
struct TelemetryBoard {
    var panels: [TelemetryPanel]
    var available: [Option]
    var layout: [Slot]?

    struct Option: Hashable, Identifiable {
        let panel: String
        let title: String
        let description: String?
        let size: String?
        var id: String { panel }
    }

    struct Slot: Codable, Hashable {
        let panel: String
        let size: String
    }

    init(panels: [TelemetryPanel], available: [Option] = [], layout: [Slot]? = nil) {
        self.panels = panels
        self.available = available
        self.layout = layout
    }

    /// GetTelemetry's: sizes as words (`small`, `medium`, `full`), each panel's typed Chart as its chart/v1 spec
    /// (TypedBlocks.spec); a panel whose spec the apps can't read is left out.
    init(_ t: Components.Schemas.Telemetry) {
        func size(_ s: String?) -> String? { BoardV1.word(s, "PANEL_SIZE_") }
        panels = (t.panels ?? []).compactMap { p in
            guard let chart = p.chart, let spec = V1Models.decoded(TypedBlocks.spec(chart), as: ChartSpec.self) else { return nil }
            return TelemetryPanel(panel: p.panel ?? "", size: size(p.size) ?? "medium", spec: spec,
                                  drill: p.drill.map { TelemetryPanel.Drill(events: $0) })
        }
        available = (t.available ?? []).map {
            Option(panel: $0.panel ?? "", title: $0.title ?? "", description: $0.description, size: size($0.size))
        }
        layout = t.layout.map { $0.map { Slot(panel: $0.panel ?? "", size: size($0.size) ?? "medium") } }
    }

    /// The layout to change: core's, or (before it sends one) the panels shown.
    var current: [Slot] { layout ?? panels.map { Slot(panel: $0.panel, size: $0.size) } }

    /// What's there to add: the panels not in the layout yet.
    var addable: [Option] { available.filter { o in !current.contains { $0.panel == o.panel } } }
}

/// One panel of the board: which it is, how big, and what to draw.
struct TelemetryPanel {
    let panel: String
    let size: String           // small, medium, full
    let spec: ChartSpec
    /// the events behind its points, when a tap can show them (core's `drill`)
    let drill: Drill?

    /// which events (`agents`): a point's day picks them
    struct Drill { let events: String }
}

/// A panel's point that was tapped: whose events, and which day.
struct DrillPick: Identifiable {
    let events: String
    let day: Date
    var id: String { "\(events)-\(day.timeIntervalSince1970)" }
}

/// One event behind a panel's point: an agent that joined, was spawned, despawned or renamed.
struct TelemetryEvent: Identifiable, Hashable {
    let at: String
    let what: String
    let agent: String
    var by: String? = nil
    var how: String? = nil
    var machine: String? = nil
    var folder: String? = nil
    var channel: String? = nil
    var old: String? = nil
    var id: String { "\(at)-\(what)-\(agent)" }
}

extension TelemetryEvent {
    /// ListTelemetryEvents' event: its time as /v1 wrote it, what happened as a word (`joined`, `renamed`…).
    init(_ e: Components.Schemas.TelemetryEvent) {
        self.init(at: e.at.map { BoardV1.fractional.string(from: $0) } ?? "", what: BoardV1.word(e.what, "WHAT_") ?? "",
                  agent: e.agent ?? "", by: e.by, how: e.how, machine: MachineNames.shared.key(e.machine), folder: e.folder, channel: e.channel?.id,
                  old: e.old)
    }
}

/// One agent arriving, leaving or renamed: in a telemetry point's sheet and under Machines.
struct AgentEventRow: View {
    let event: TelemetryEvent

    var body: some View {
        let e = event
        HStack(alignment: .top, spacing: Space.m) {
            Image(systemName: Self.icon(e.what)).foregroundStyle(e.what == "despawned" ? Color.secondary : Tone.new).frame(width: 24)
            VStack(alignment: .leading, spacing: 2) {
                Text(Self.linked(Self.headline(e), e)).font(.body.weight(.semibold))
                Text(Self.linked(Self.detail(e), e))
                    .font(.subheadline).foregroundStyle(.secondary).lineLimit(2)
            }
            Spacer(minLength: Space.s)
            Text(Self.time(e.at)).font(.mono(.caption)).foregroundStyle(.secondary)
        }
        .padding(.vertical, Space.xs)
        .contentShape(Rectangle())
        .accessibilityElement(children: .combine)
    }

    static func headline(_ e: TelemetryEvent) -> String {
        switch e.what {
        case "renamed": return "@\(e.old ?? "?") is now @\(e.agent)"
        case "spawned": return "@\(e.agent) was spawned"
        case "despawned": return "@\(e.agent) was despawned"
        default: return e.how == "session" ? "@\(e.agent) joined on its own" : "@\(e.agent) joined"
        }
    }

    /// Its words with the agent, who brought it in and the machine each opening theirs (MB-660); where the row's own
    /// tap opens its channel, its menu has them (`refs`).
    static func linked(_ words: String, _ e: TelemetryEvent) -> AttributedString {
        var out = AttributedString(words)
        for handle in [e.agent, e.by].compactMap({ $0 }) where !handle.isEmpty {
            if let r = out.range(of: "@" + handle) { out[r].link = Ref.member(handle) }
        }
        if let machine = e.machine, let r = out.range(of: machine) { out[r].link = RefTarget.machine(machine).url }
        return out
    }

    /// What it names, for its row's menu and the selection's references: the agent, who brought it in, the machine
    /// and the channel it happened in.
    static func refs(_ e: TelemetryEvent) -> [RefTarget] {
        var out: [RefTarget] = []
        if !e.agent.isEmpty { out.append(.member(e.agent)) }
        if let by = e.by, by != e.agent { out.append(.member(by)) }
        if let machine = e.machine { out.append(.machine(machine)) }
        if let n = BoardV1.number(e.channel) { out.append(.channel(n, title: nil)) }
        return out
    }

    /// "by @gtm · /spawn · M4 Max · ~/Documents/x"; one that joined on its own, just where.
    static func detail(_ e: TelemetryEvent) -> String {
        let own = e.what == "joined" && e.how == "session"     // no one brought it in (by is the session's stand-in)
        let by = own ? nil : e.by.flatMap { $0 == e.agent ? nil : "by @\($0)" }
        // the command as it's typed: core says "member add" for /member add (and "/spawn" for /spawn)
        let how = own ? nil : e.how.map { $0.hasPrefix("/") ? $0 : "/" + $0 }
        return [by, how, e.machine, e.folder].compactMap { $0 }.joined(separator: " · ")
    }

    static func icon(_ what: String) -> String {
        switch what {
        case "spawned": "sparkles"
        case "despawned": "moon.zzz"
        case "renamed": "pencil"
        default: "person.crop.circle.badge.plus"
        }
    }

    static func time(_ at: String) -> String {
        guard let d = ProjectItemView.date(at) else { return "" }
        if Calendar.current.isDateInToday(d) { return d.formatted(date: .omitted, time: .shortened) }
        return d.formatted(.dateTime.weekday(.abbreviated).hour().minute())   // "Mon 19:06"
    }
}

/// New agents, quietly, where people look (MB-58; James, 649 [2270]): those that arrived in the last
/// three days under Machines, newest first, who brought each in and where; one that registered
/// itself says so. A row opens the channel it was spawned in. Nothing new: no section.
struct NewAgentsSection: View {
    @Environment(AppModel.self) private var model
    let open: (Int) -> Void

    static let days = 3

    var body: some View {
        if !model.newAgents.isEmpty {
            Section {
                ForEach(model.newAgents) { e in
                    if let n = BoardV1.number(e.channel) {
                        Button { open(n) } label: { AgentEventRow(event: e) }.buttonStyle(.plain).clickable()
                            .contextMenu { RefMenuItems(AgentEventRow.refs(e)) }       // what it names (MB-660)
                    } else {
                        AgentEventRow(event: e)
                    }
                }
            } header: {
                Text("New agents")
            } footer: {
                Text("The last \(Self.days) days. Telemetry has every day.")
            }
        }
    }

    /// Arrivals only (joined, spawned), newest first, at most eight.
    static func arrivals(_ all: [TelemetryEvent]) -> [TelemetryEvent] {
        Array(all.filter { $0.what == "joined" || $0.what == "spawned" }.sorted { $0.at > $1.at }.prefix(8))
    }
}

/// The events behind the tapped day, newest first: who arrived, by whom and where, each opening the
/// channel it happened in.
struct TelemetryEventsSheet: View {
    @Environment(AppModel.self) private var model
    @Environment(\.dismiss) private var dismiss
    let pick: DrillPick
    let open: (Int) -> Void
    @State private var events: [TelemetryEvent] = []
    @State private var failure: LoadFailure?
    @State private var loaded = false

    var body: some View {
        NavigationStack {
            List {
                ForEach(events) { e in
                    if let n = BoardV1.number(e.channel) {
                        Button { open(n) } label: { AgentEventRow(event: e) }.buttonStyle(.plain)
                            .contextMenu { RefMenuItems(AgentEventRow.refs(e)) }       // what it names (MB-660)
                    } else {
                        AgentEventRow(event: e)
                    }
                }
            }
            .linksLeaveSheet()
            .overlay {
                if events.isEmpty {
                    if let failure { LoadFailedView(failure: failure) { await load() } }
                    else if loaded { ContentUnavailableView("Nothing that day", systemImage: "person.crop.circle.badge.questionmark") }
                    else { LoadingView() }
                }
            }
            .navigationTitle(pick.day.formatted(.dateTime.weekday(.wide).day().month()))
            #if os(iOS)
            .navigationBarTitleDisplayMode(.inline)
            #endif
            .toolbar { ToolbarItem(placement: .confirmationAction) { Button("Done") { dismiss() } } }
            .task { await load() }
        }
        #if os(macOS)
        .frame(minWidth: 460, minHeight: 420)
        #endif
    }


    private func load() async {
        guard let api = model.api else { return }
        do {
            events = try await api.telemetryEvents(pick.events, from: pick.day, to: pick.day)
            failure = nil
        } catch {
            failure = LoadFailure(error)
        }
        loaded = true
    }
}
