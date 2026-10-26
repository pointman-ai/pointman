import SwiftUI

// A project's board, the kanban (design: thread 2141, option A's columns): a column per category,
// the cards in the manual order. Drop a card on a column, or on its name in the strip, to move it
// there; drop it on a card to put it just before that one. Every move shows at once, with Undo.
// On the iPhone you page through the columns (the next one peeks in); on the iPad and the Mac
// they all show side by side. Beside it, the Gantt view (MB-81, Gantt*.swift): the Timeline,
// zooming out into the Roadmap, or the Schedule on an upright iPhone. Shared with the Mac.
// The kanban itself (KanbanView) is fed by a source: core's project here (CoreBoard), or a board
// pane's (PaneBoard.swift; panes.md, "Boards"), so a tracker's board looks and behaves like ours.

/// A project's views. The Timeline is the Schedule on an upright iPhone.
enum ProjectView: String {
    case board, timeline
}

struct ProjectBoardView: View {
    @Environment(AppModel.self) private var model
    #if os(iOS)
    @Environment(\.horizontalSizeClass) private var sizeClass
    @Environment(\.verticalSizeClass) private var heightClass
    #else
    /// its Project panel has the focus: ⌘I is its own
    @Environment(\.panelFocused) private var panelFocused
    @Environment(\.inPanel) private var inPanel
    @Environment(\.panelBar) private var panelBar
    #endif
    /// the project this opened on (nil: it opened on the Roadmap)
    let home: String?
    /// opens a card (its item's id)
    var open: (String) -> Void
    /// in a Project panel (Panes/ProjectPane.swift): its pickers sit on top of it, not in the window's toolbar
    var inPane = false
    /// a card is open beside it (the Mac's Project panel): Esc puts that away before it clears the filter
    var cardOpen = false
    @State private var page: ProjectColumn? = .todo
    @State private var failed: String?
    /// Board or the Timeline, and the Timeline's zoom (the days across it): each board's own, so two side by side (a
    /// project's and the Roadmap, thread 2141 [16126]) don't change each other. One opens as a project's board was left.
    @State private var view: ProjectView
    @State private var days: Double
    /// what the Gantt view shows: this project, or (zoomed out) the Roadmap
    @State private var scope: GanttScope
    /// its settings' sheet (the gear, ⌘I on the Mac): Auto mode (MB-526)
    @State private var settings = false

    init(key: String, open: @escaping (String) -> Void, inPane: Bool = false, cardOpen: Bool = false) {
        home = key
        self.open = open
        self.inPane = inPane
        self.cardOpen = cardOpen
        _scope = State(initialValue: .project(key))
        _view = State(initialValue: Self.leftView)
        _days = State(initialValue: Self.leftDays)
    }

    /// The Roadmap across projects (a Project panel, the iPhone-sized iPad's Projects): B, zoomed out.
    init(roadmap open: @escaping (String) -> Void, inPane: Bool = false) {
        home = nil
        self.open = open
        self.inPane = inPane
        _scope = State(initialValue: .roadmap)
        _view = State(initialValue: .timeline)
        _days = State(initialValue: Self.leftDays)
    }

    /// How a project's board was left (the Roadmap leaves nothing: it always opens on its Timeline, zoomed out).
    private static let viewKey = "projectView"
    private static let daysKey = "ganttDays"
    private static var leftView: ProjectView {
        UserDefaults.standard.string(forKey: viewKey).flatMap(ProjectView.init(rawValue:)) ?? .board
    }
    private static var leftDays: Double { UserDefaults.standard.object(forKey: daysKey) as? Double ?? GanttStop.month.days }

    private var projects: ProjectsModel { model.projects }

    /// the project on screen: the one zoomed into, else the one this opened on
    private var key: String { scope.project ?? home ?? projects.projects.first?.ref ?? "" }

    /// the kanban's source: this project's cards, its moves through core (none while it's archived)
    private var board: CoreBoard {
        CoreBoard(projects: projects, key: key, opens: listed, drops: drop, readOnly: archived != nil, filter: filter)
    }

    /// what a link to a milestone, a sprint or a label of this project left it showing (MB-660); none on the Roadmap
    private var filter: ProjectFilter? { scope == .roadmap ? nil : ProjectFilter.asked[key] }

    /// the project on screen, archived (MB-537): read-only, with its banner and Restore
    private var archived: ConnectedProject? { scope == .roadmap ? nil : model.connectedProjects.archivedProject(key) }

    private var wide: Bool {
        #if os(iOS)
        sizeClass == .regular
        #else
        true
        #endif
    }

    /// An iPhone held upright: the Schedule (C) and no Roadmap. Turned sideways: the Timeline (A).
    private var phone: Bool {
        #if os(iOS)
        UIDevice.current.userInterfaceIdiom == .phone
        #else
        false
        #endif
    }

    private var upright: Bool {
        #if os(iOS)
        phone && heightClass != .compact
        #else
        false
        #endif
    }

    var body: some View {
        Group {
            if projects.boards[key] == nil {
                if let failure = projects.failure {
                    LoadFailedView(failure: failure) { await load() }
                } else {
                    // the whole board's room, so its sky is behind all of it: at the loader's own size, the sky was a
                    // square around it and the window's grey the rest (James, 2141 [15646])
                    LoadingView().frame(maxWidth: .infinity, maxHeight: .infinity)
                }
            } else if view == .timeline {
                gantt
            } else {
                KanbanView(source: board, wide: wide, page: $page, refresh: load)
            }
        }
        .background { SkyBackground() }
        #if os(iOS)
        .safeAreaInset(edge: .top, spacing: 0) {
            VStack(alignment: .leading, spacing: Space.xs) {
                // narrower than the Timeline's pickers (an upright iPad's tile): they run off the right, the board kept in place
                pickers.padding(.horizontal, Space.l).padding(.vertical, Space.xs)
                    .frame(minWidth: 0, maxWidth: .infinity, alignment: .leading)
                    .clipped()
                if let archived { ArchivedBanner(project: archived).padding(.horizontal, Space.l).padding(.bottom, Space.xs) }
                if let filter { BoardFilterChip(key: key, filter: filter).padding(.horizontal, Space.l).padding(.bottom, Space.xs) }
            }
        }
        .toolbar(phone && !upright && view == .timeline ? .hidden : .automatic, for: .tabBar)   // sideways, the rows need the height
        #else
        .safeAreaInset(edge: .top, spacing: 0) {
            if inPane {
                // its name over the pickers, as a thread's title is over where it is: in a panel the window's title
                // doesn't say it (2141 [15646])
                VStack(alignment: .leading, spacing: Space.s) {
                    if !(inPanel && panelBar == .always) {           // a strip that's always there has it
                        Text(title).font(.title2.bold()).lineLimit(1).neonGlow(.titles)
                    }
                    pickers.labelsHidden()
                    if let archived { ArchivedBanner(project: archived) }
                    if let filter { BoardFilterChip(key: key, filter: filter, takesEsc: panelFocused && !cardOpen) }
                }
                // a panel narrower than the Timeline's pickers: they run off its right edge, the name and the board kept
                // where they are (wider than its room, the header was centred, cut off on the left: 2141 [16126])
                .frame(minWidth: 0, maxWidth: .infinity, alignment: .leading)
                .clipped()
                .padding(.horizontal, Space.l).padding(.vertical, Space.xs)
                .contextMenu {                                  // a lone panel has no strip with its menu
                    if scope != .roadmap {
                        archiveItem
                        Button {                                  // its own name: its link to copy (MB-660)
                            ThreadMenuItems.copy(Ref.project(key).absoluteString)
                            model.notice = "Copied \(key)'s link"
                        } label: { Label("Copy Link", systemImage: "link") }
                    }
                }
            }
        }
        .toolbar { if !inPane { ToolbarItemGroup(placement: .primaryAction) { pickers } } }
        #endif
        .navigationTitle(title)
        .sheet(isPresented: $settings) { ProjectSettingsView(key: key) }
        #if os(macOS)
        .onReceive(NotificationCenter.default.publisher(for: .projectSettings)) { _ in
            if inPane, panelFocused, scope != .roadmap, archived == nil { settings = true }
        }
        #endif
        .task { await load() }
        .task(id: scope == .roadmap && view == .timeline) { if scope == .roadmap && view == .timeline { await loadRoadmap() } }
        .onAppear(perform: settle)
        .onChange(of: view) { _, now in if home != nil { UserDefaults.standard.set(now.rawValue, forKey: Self.viewKey) } }
        .onChange(of: days) { _, now in if scope != .roadmap { UserDefaults.standard.set(now, forKey: Self.daysKey) } }
        .overlay(alignment: .bottom) { toast }
        .animation(.snappy(duration: 0.25), value: projects.lastMove)
        .animation(.snappy(duration: 0.25), value: projects.lastReplan)
        .animation(.snappy(duration: 0.25), value: filter)
    }

    private var title: String {
        if view == .timeline && scope == .roadmap { return "Roadmap" }
        return projects.projects.first { $0.ref == key }?.title ?? archived?.name ?? key
    }

    // MARK: the Gantt view

    /// A on the iPad, the Mac and a sideways iPhone (B past Quarter, but not on the iPhone); C upright.
    @ViewBuilder private var gantt: some View {
        if upright {
            GanttSchedule(key: key, open: listed)
        } else {
            GanttChart(scope: $scope, days: $days, home: home, names: wide && !phone, allowsRoadmap: !phone,
                       readOnly: archived.map { ArchivedBanner.unchanged($0) }, open: openRow, failed: { failed = $0 })
        }
    }

    /// A row opens its card; a project's lane in the Roadmap zooms into that project.
    private func openRow(_ id: String) {
        if id.hasPrefix("project:") {
            withAnimation(.smooth(duration: 0.45)) {
                scope = .project(String(id.dropFirst("project:".count)))
                days = GanttStop.quarter.days
            }
        } else {
            listed(id)
        }
    }

    /// A card opens, from a list (the engagement log).
    private func listed(_ id: String) {
        model.engagements.note(.item(id), .list)
        open(id)
    }

    /// Board, and the Timeline (the Schedule upright); the Timeline's zoom beside it.
    @ViewBuilder private var pickers: some View {
        HStack(spacing: Space.m) {
            Picker("View", selection: viewPick) {
                Text("Board").tag(ProjectView.board)
                Text(upright ? "Schedule" : "Timeline").tag(ProjectView.timeline)
            }
            .pickerStyle(.segmented)
            .fixedSize()
            .accessibilityIdentifier("project-view")
            #if os(iOS)
            Spacer(minLength: 0)
            #endif
            if view == .timeline && !upright {
                Picker("Zoom", selection: stop) {
                    ForEach(phone ? [GanttStop.week, .month, .quarter] : GanttStop.allCases) { s in
                        Text(s.title).tag(Optional(s))
                    }
                }
                .pickerStyle(.segmented)
                .fixedSize()
                .accessibilityIdentifier("gantt-zoom")
                #if os(macOS)
                Button { zoom(by: GanttZoom.step) } label: { Label("Zoom Out", systemImage: "minus.magnifyingglass") }
                    .labelStyle(.iconOnly)                  // as in the window's toolbar: in a panel it showed its words
                    .keyboardShortcut("-", modifiers: .command)
                    .help("Zoom out (⌘−): past Quarter, the Roadmap")
                Button { zoom(by: 1 / GanttZoom.step) } label: { Label("Zoom In", systemImage: "plus.magnifyingglass") }
                    .labelStyle(.iconOnly)
                    .keyboardShortcut("=", modifiers: .command)
                    .help("Zoom in (⌘+)")
                    // the View menu's Zoom In and Out (⌘+ ⌘−) zoom the timeline while it shows (MacActions)
                    .onAppear { TimelineZoom.showing += 1 }
                    .onDisappear { TimelineZoom.showing -= 1 }
                    .onReceive(NotificationCenter.default.publisher(for: .timelineZoom)) { note in
                        zoom(by: (note.object as? Int ?? 0) > 0 ? 1 / GanttZoom.step : GanttZoom.step)
                    }
                #endif
            }
            if scope != .roadmap && archived == nil {
                Button { settings = true } label: { Label("Project Settings", systemImage: "gearshape") }
                    .labelStyle(.iconOnly)
                    .accessibilityIdentifier("project-settings")
                    #if os(macOS)
                    .help("Project settings: Auto mode (\(Keys.shared.menuKey("project.settings")?.symbol ?? "⌘I"))")
                    #endif
            }
        }
    }

    #if os(macOS)
    /// Archive…, or Restore on an archived board (MB-537), as the panel's own menu has it
    @ViewBuilder private var archiveItem: some View {
        if model.canRestore(key) {
            Button("Restore Project") { Task { await model.restoreProject(key) } }
        } else {
            Button("Archive Project…") { model.askArchive(key) }.disabled(!model.canArchive(key))
        }
    }
    #endif

    private var viewPick: Binding<ProjectView> {
        Binding(get: { view }, set: { now in
            if now == .board, scope == .roadmap { scope = .project(key) }
            view = now
        })
    }

    /// The zoom's stop, or none while it's fitted to the work (as it opens) or pinched between stops.
    private var stop: Binding<GanttStop?> {
        Binding(get: { GanttStop.at(days, roadmap: !phone && scope == .roadmap) },
                set: { s in if let s { withAnimation(.smooth(duration: 0.45)) { days = s.days } } })
    }

    private func zoom(by factor: Double) {
        withAnimation(.smooth(duration: 0.3)) { days = GanttZoom.clamp(days * factor, roadmap: !phone) }
    }

    /// A zoom kept from the Roadmap opens a project at Quarter; the Roadmap opens zoomed out.
    private func settle() {
        if home == nil {
            if days < GanttZoom.roadmapFrom { days = GanttStop.roadmap.days }
        } else if days >= GanttZoom.roadmapFrom || (phone && days > GanttStop.quarter.days) {
            days = GanttStop.quarter.days
        }
    }

    private func loadRoadmap() async {
        guard let (api, ws) = await session() else { return }
        await projects.loadRoadmap(api, ws: ws)
    }

    // MARK: moving

    /// A drop: a card from another column moves there; on a card, it also goes just before it.
    private func drop(_ ids: [String], on column: ProjectColumn, before other: String? = nil) -> Bool {
        guard archived == nil, let id = ids.first, id != other, let item = projects.items[id] else { return false }
        Task {
            guard let (api, ws) = await session() else { return }
            do {
                if item.category != column.rawValue { try await projects.move(id, to: column.rawValue, api: api, ws: ws) }
                if let other { try await projects.place(id, before: other, api: api, ws: ws) }
            } catch {
                failed = LoadFailure(error).message
            }
        }
        return true
    }

    // MARK: Undo

    @ViewBuilder private var toast: some View {
        if let failed {
            MoveToast(text: failed, tone: Tone.needsYou, action: nil) { self.failed = nil }
        } else if view == .timeline, let shown = projects.lastReplan {
            MoveToast(text: shown.text, tone: Tone.new, action: ("Undo", {
                Task {
                    guard let (api, ws) = await session() else { return }
                    do { try await projects.replan(shown.item, shown.end, to: shown.from, api: api, ws: ws, undoing: true) }
                    catch { failed = LoadFailure(error).message }
                }
            })) { if projects.lastReplan == shown { projects.lastReplan = nil } }
            .id(shown.id)
        } else if let shown = projects.lastMove {
            MoveToast(text: shown.text, tone: Tone.new, action: ("Undo", {
                Task {
                    guard let (api, ws) = await session() else { return }
                    do { try await projects.undo(shown, api: api, ws: ws) } catch { failed = LoadFailure(error).message }
                }
            })) { if projects.lastMove == shown { projects.lastMove = nil } }
            .id(shown.id)
        }
    }

    // MARK: loading

    private func session() async -> (API, String)? {
        guard let api = model.api, let ws = try? await model.workspaceID(BoardV1(api)) else { return nil }
        return (api, ws)
    }

    private func load() async {
        guard let (api, ws) = await session() else { return }
        if projects.projects.isEmpty { await projects.loadProjects(api, ws: ws) }
        let first = projects.boards[key] == nil
        await projects.loadBoard(key, api: api, ws: ws)
        if first { await openAtWork() }
        if projects.sprints.isEmpty { await projects.loadPlans(api, ws: ws) }    // the Gantt view's bands and diamonds
    }

    /// The first time, open where the work is: In progress, else In review, else Todo. The pager
    /// only follows a change of `page` once it's laid out, so it's set a beat later.
    private func openAtWork() async {
        let start = board.atWork
        page = nil
        try? await Task.sleep(for: .milliseconds(80))
        page = start
    }
}

extension EnvironmentValues {
    /// The Mac's ask that a board's cards take the keys, as its Project panel's entered (Navigator.boardFocus): the
    /// focused panel's only. Nil elsewhere.
    @Entry var boardKeys: Binding<Bool>? = nil
}

/// One of the places "Move to" can send a card: a column on core's boards, a tool's own state
/// (by name) on a board pane's.
struct BoardTarget: Hashable, Identifiable {
    let title: String
    /// what the move names: a category, or a state
    let to: String

    var id: String { to }
}

/// What a kanban draws and where its gestures go: core's own project (CoreBoard), or a board
/// pane's (PaneBoardSource). Both hand over core's item shape, so the cards are the same.
@MainActor protocol BoardSource {
    /// the columns that show, in order
    var columns: [ProjectColumn] { get }
    /// a column's cards, in order
    func cards(in column: ProjectColumn) -> [BoardV1.Item]
    /// where "Move to" can send a card
    func targets(for item: BoardV1.Item) -> [BoardTarget]
    /// a card's own state, shown on it when it isn't its column's name (a tool's "In QA" under In review)
    func state(of item: BoardV1.Item) -> String?
    /// a card's page in the tool it lives in, for its menu
    func link(for item: BoardV1.Item) -> (title: String, url: URL)?
    /// cards can be dragged and moved (a pane's node is there)
    var takesInput: Bool { get }
    /// how a move shows: nil, as it happens; a pane's glides to its place
    var motion: Animation? { get }
    /// a card dropped on a column, or on a card (just before it). False: it wasn't taken.
    func drop(_ id: String, on column: ProjectColumn, before other: String?) -> Bool
    func move(_ id: String, to target: BoardTarget)
    func open(_ id: String)
    /// someone in the tool the board lives in, by an item's owner handle (a board pane's `groups.people`);
    /// nil: one of the board's own members
    func person(_ handle: String) -> PaneBoard.Person?
    /// New card in a column (a board pane, while its node is there)
    var canCreate: Bool { get }
    /// its cards' menus close and delete them (core's own tasks, MB-576): Close as, Delete…
    var closesTasks: Bool { get }
}

extension BoardSource {
    func person(_ handle: String) -> PaneBoard.Person? { nil }
    var canCreate: Bool { false }
    var closesTasks: Bool { false }

    /// where the work is: In progress, else In review, else Todo (the iPhone opens on it)
    var atWork: ProjectColumn {
        [ProjectColumn.active, .review, .todo].first { !cards(in: $0).isEmpty } ?? .todo
    }
}

/// Core's own project: its cards from ProjectsModel, its moves through core (ProjectBoardView's).
struct CoreBoard: BoardSource {
    let projects: ProjectsModel
    let key: String
    /// opens a card (ProjectBoardView's `open`)
    let opens: (String) -> Void
    /// a drop, made through core (ProjectBoardView's `drop`)
    let drops: ([String], ProjectColumn, String?) -> Bool
    /// archived (MB-537): its cards stay where they are until it's restored
    var readOnly = false
    /// only a milestone's, a sprint's or a label's cards (MB-660)
    var filter: ProjectFilter? = nil

    /// Triage shows only while something's in it; dropped items never do.
    var columns: [ProjectColumn] {
        ProjectColumn.allCases.filter { $0 != .triage || !projects.cards(key, in: .triage).isEmpty }
    }

    func cards(in column: ProjectColumn) -> [BoardV1.Item] { projects.cards(key, in: column, filter: filter) }

    func targets(for item: BoardV1.Item) -> [BoardTarget] {
        ProjectColumn.allCases.filter { $0.rawValue != item.category }.map { BoardTarget(title: $0.title, to: $0.rawValue) }
    }

    func state(of item: BoardV1.Item) -> String? { nil }
    func link(for item: BoardV1.Item) -> (title: String, url: URL)? { nil }
    var takesInput: Bool { !readOnly }
    var closesTasks: Bool { !readOnly }
    var motion: Animation? { nil }

    func drop(_ id: String, on column: ProjectColumn, before other: String?) -> Bool { !readOnly && drops([id], column, other) }

    func move(_ id: String, to target: BoardTarget) {
        if !readOnly, let column = ProjectColumn(rawValue: target.to) { _ = drops([id], column, nil) }
    }

    func open(_ id: String) { opens(id) }
}

/// A board's columns and cards, from a source. Drop a card on a column, or on its name in the
/// strip, to move it there; drop it on a card to put it just before that one. On the iPhone you page
/// through the columns (the next one peeks in); on the iPad and the Mac they all show side by side.
/// Cards keep their ids, so a change slides them rather than drawing the board again; a source with
/// `motion` has them glide from column to column.
struct KanbanView<Source: BoardSource>: View {
    @Environment(AppModel.self) private var model
    @Environment(\.openURL) private var openURL
    let source: Source
    let wide: Bool
    @Binding var page: ProjectColumn?
    /// pull to refresh (nil: it's live, there's nothing to pull)
    var refresh: (() async -> Void)?
    /// New card in a column (`source.canCreate`): its "+", and N on the keyboard's column
    var onNew: ((ProjectColumn) -> Void)? = nil
    @Namespace private var glide
    /// the keyboard's card (James, 5179 [5994]: everything by keyboard): arrows move it, Return opens it
    @State private var selected: String?
    @FocusState private var keys: Bool
    /// the Mac's ask that the cards take the keys, as their Project panel's entered (`boardKeys`)
    @Environment(\.boardKeys) private var asked
    #if os(macOS)
    @Environment(\.panelFocused) private var panelFocused
    #endif

    var body: some View {
        ScrollViewReader { proxy in
            Group { if wide { sideBySide } else { paged } }
                .focusable()
                .focusEffectDisabled()
                .focused($keys)
                .onKeyPress(.upArrow) { step(0, -1) }
                .onKeyPress(.downArrow) { step(0, 1) }
                .onKeyPress(.leftArrow) { step(-1, 0) }
                .onKeyPress(.rightArrow) { step(1, 0) }
                .onKeyPress(.return) {
                    guard let id = selected, !id.hasPrefix("adding:") else { return .ignored }
                    source.open(id)
                    return .handled
                }
                .onKeyPress(characters: ["n"], phases: .down) { press in
                    guard press.modifiers.isEmpty, let onNew, source.canCreate else { return .ignored }
                    onNew(position(of: selected).map { source.columns[$0.column] } ?? source.columns.first ?? .todo)
                    return .handled
                }
                .onChange(of: selected) { _, id in
                    if let id { withAnimation(.snappy(duration: 0.15)) { proxy.scrollTo(id) } }
                }
                .onChange(of: asked?.wrappedValue == true, initial: true) { _, now in
                    guard now, let asked else { return }
                    asked.wrappedValue = false
                    keys = true
                }
                #if os(macOS)
                .onChange(of: keyCard, initial: true) { was, now in keyed(was, now) }
                .onDisappear { keyed(keyCard, nil) }
                #endif
        }
    }

    #if os(macOS)
    /// The card the Mac's task keys act on (keys.toml's task.*, MB-576): this board's selected one, while its panel has
    /// the focus and its cards close.
    private var keyCard: String? { panelFocused && source.closesTasks ? selected : nil }

    private func keyed(_ was: String?, _ now: String?) {
        let projects = model.projects
        if let now { projects.keyTask = now } else if let was, projects.keyTask == was { projects.keyTask = nil }
    }
    #endif

    /// Where a card is: its column's place and its own in that column.
    private func position(of id: String?) -> (column: Int, row: Int)? {
        guard let id else { return nil }
        for (c, column) in source.columns.enumerated() {
            if let r = source.cards(in: column).firstIndex(where: { $0.id == id }) { return (c, r) }
        }
        return nil
    }

    /// The arrows: up and down a column, across to the next column with cards, about the same row.
    private func step(_ dx: Int, _ dy: Int) -> KeyPress.Result {
        let columns = source.columns
        guard let at = position(of: selected) else {
            selected = columns.lazy.compactMap { source.cards(in: $0).first?.id }.first
            return .handled
        }
        if dy != 0 {
            let cards = source.cards(in: columns[at.column])
            selected = cards[min(max(at.row + dy, 0), cards.count - 1)].id
        } else {
            var c = at.column + dx
            while columns.indices.contains(c) {
                let cards = source.cards(in: columns[c])
                if !cards.isEmpty {
                    selected = cards[min(at.row, cards.count - 1)].id
                    if !wide { page = columns[c] }
                    break
                }
                c += dx
            }
        }
        return .handled
    }

    /// The iPhone: the strip of column names on top, one column at a time below.
    private var paged: some View {
        VStack(spacing: 0) {
            ColumnStrip(columns: source.columns, counts: counts, page: $page) { ids, column in drop(ids, on: column) }
            ScrollView(.horizontal) {
                LazyHStack(alignment: .top, spacing: Space.m) {
                    ForEach(source.columns) { column in
                        ScrollView(.vertical) {
                            columnStack(column)
                                .padding(.bottom, Space.xl)
                        }
                        .scrollIndicators(.hidden)
                        .containerRelativeFrame(.horizontal) { width, _ in width * 0.86 }
                        .id(column)
                    }
                }
                .scrollTargetLayout()
            }
            .scrollIndicators(.hidden)
            .scrollTargetBehavior(.viewAligned)
            .scrollPosition(id: $page)
            .contentMargins(.horizontal, Space.l, for: .scrollContent)
            .refreshing(refresh)
        }
    }

    /// The iPad and the Mac: every column side by side, in one scroll view both ways (a scroll view
    /// per column took the navigation bar's inset twice). An empty column is narrower.
    private var sideBySide: some View {
        ScrollView([.horizontal, .vertical]) {
            HStack(alignment: .top, spacing: Space.m) {
                ForEach(source.columns) { column in
                    columnStack(column)
                        .frame(width: counts[column, default: 0] == 0 ? 176 : 248)
                }
            }
            .padding(.horizontal, Space.l)
            .padding(.bottom, Space.xl)
        }
        .defaultScrollAnchor(.topLeading, for: .alignment)      // a short board starts at the top, not mid-pane
        .refreshing(refresh)
    }

    private func columnStack(_ column: ProjectColumn) -> some View {
        let cards = source.cards(in: column)
        return VStack(alignment: .leading, spacing: Space.s) {
            HStack(spacing: Space.s) {
                ColumnDot(column: column)
                Text(column.title).font(.subheadline.weight(.semibold))
                Text("\(cards.count)").font(.subheadline).foregroundStyle(.secondary).monospacedDigit()
                Spacer()
                if let onNew, source.canCreate {
                    Button { onNew(column) } label: { Image(systemName: "plus") }
                        .buttonStyle(.plain).foregroundStyle(.secondary)
                        .help("New card in \(column.title) (N)")
                        .accessibilityLabel("New card in \(column.title)")
                        .accessibilityIdentifier("board-new-\(column.rawValue)")
                }
            }
            .padding(.horizontal, Space.xs)
            .padding(.top, Space.s)
            .accessibilityElement(children: .combine)
            .accessibilityAddTraits(.isHeader)
            ForEach(cards, id: \.id) { item in
                Button {
                    selected = item.id
                    if !item.id.hasPrefix("adding:") { source.open(item.id) }
                } label: {
                    ProjectCard(item: item, state: source.state(of: item), person: { source.person($0) }, selected: keys && selected == item.id)
                }
                    .buttonStyle(.plain)
                    .id(item.id)
                    .modifier(CardGlide(id: item.id, space: glide, on: source.motion != nil))
                    // the drag preview is drawn outside this view's environment, so it's handed the model
                    .modifier(CardDrag(id: item.id, on: source.takesInput) {
                        ProjectCard(item: item, state: source.state(of: item), person: { source.person($0) }).frame(width: 240).environment(model)
                    })
                    .dropDestination(for: String.self) { ids, _ in drop(ids, on: column, before: item.id) }
                    .contextMenu { moveMenu(item) }
                    .accessibilityActions { moveActions(item) }
            }
            if cards.isEmpty {
                Text(column == .done ? "Nothing done yet" : source.takesInput ? "Drop a card here" : "Nothing here")
                    .font(.subheadline).foregroundStyle(.tertiary)
                    .frame(maxWidth: .infinity, minHeight: 64)
                    .overlay(RoundedRectangle(cornerRadius: Radius.card).strokeBorder(style: StrokeStyle(lineWidth: 1, dash: [4, 4])).foregroundStyle(.quaternary))
            }
        }
        .frame(maxWidth: .infinity, alignment: .topLeading)
        .contentShape(Rectangle())
        .dropDestination(for: String.self) { ids, _ in drop(ids, on: column) }
    }

    private var counts: [ProjectColumn: Int] {
        Dictionary(uniqueKeysWithValues: ProjectColumn.allCases.map { ($0, source.cards(in: $0).count) })
    }

    // MARK: moving

    @ViewBuilder private func moveMenu(_ item: BoardV1.Item) -> some View {
        Menu("Move to") {
            ForEach(source.targets(for: item)) { target in
                Button(target.title) { move(item.id, to: target) }
            }
        }
        .disabled(!source.takesInput)
        if source.closesTasks { TaskCloseItems(item: item) }
        if let ref = item.ref {
            Button("Copy \(ref)") { copy(ref) }
            if source is CoreBoard { Button("Copy Link") { copy(Ref.item(ref).absoluteString) } }   // a tool's ref isn't ours (MB-660)
            ShowInCallItem { CallShow.task(ref: ref, title: item.title) }   // while you're in a call (VOICE-16)
        }
        if let link = source.link(for: item) {
            Button(link.title) { openURL(link.url) }
        }
    }

    private func copy(_ text: String) {
        #if os(macOS)
        NSPasteboard.general.clearContents()
        NSPasteboard.general.setString(text, forType: .string)
        #else
        UIPasteboard.general.string = text
        #endif
    }

    @ViewBuilder private func moveActions(_ item: BoardV1.Item) -> some View {
        if source.takesInput {
            ForEach(source.targets(for: item)) { target in
                Button("Move to \(target.title)") { move(item.id, to: target) }
            }
        }
    }

    private func drop(_ ids: [String], on column: ProjectColumn, before other: String? = nil) -> Bool {
        guard let id = ids.first else { return false }
        guard let motion = source.motion else { return source.drop(id, on: column, before: other) }
        return withAnimation(motion) { source.drop(id, on: column, before: other) }
    }

    private func move(_ id: String, to target: BoardTarget) {
        guard let motion = source.motion else { return source.move(id, to: target) }
        withAnimation(motion) { source.move(id, to: target) }
    }
}

/// A card that glides from its old place to its new one, across columns too.
private struct CardGlide: ViewModifier {
    let id: String
    let space: Namespace.ID
    let on: Bool

    func body(content: Content) -> some View {
        if on { content.matchedGeometryEffect(id: id, in: space) } else { content }
    }
}

/// A card that can be dragged (by its id), while its board takes moves.
private struct CardDrag<Preview: View>: ViewModifier {
    let id: String
    let on: Bool
    @ViewBuilder let preview: () -> Preview

    func body(content: Content) -> some View {
        if on { content.draggable(id, preview: preview) } else { content }
    }
}

extension View {
    /// Pull to refresh, when there's something to pull.
    @ViewBuilder func refreshing(_ action: (() async -> Void)?) -> some View {
        if let action { refreshable { await action() } } else { self }
    }
}

/// The column names with their counts, on the iPhone: tap one to page to it, drop a card on it to
/// move the card there.
struct ColumnStrip: View {
    let columns: [ProjectColumn]
    let counts: [ProjectColumn: Int]
    @Binding var page: ProjectColumn?
    let drop: ([String], ProjectColumn) -> Bool
    @State private var over: ProjectColumn?

    var body: some View {
        ScrollViewReader { proxy in
            ScrollView(.horizontal) {
                HStack(spacing: Space.xs) {
                    ForEach(columns) { column in
                        Button { withAnimation(.snappy) { page = column } } label: {
                            HStack(spacing: 5) {
                                Text(column.title)
                                Text("\(counts[column, default: 0])").monospacedDigit().foregroundStyle(.secondary)
                            }
                            .font(.subheadline.weight(.semibold))
                            .foregroundStyle(page == column ? .primary : .secondary)
                            .padding(.horizontal, 10).frame(minHeight: 36)
                            .background(fill(column), in: RoundedRectangle(cornerRadius: Radius.control))
                        }
                        .buttonStyle(.plain)
                        .id(column)
                        .dropDestination(for: String.self) { ids, _ in drop(ids, column) } isTargeted: { on in
                            over = on ? column : (over == column ? nil : over)
                        }
                        .accessibilityAddTraits(page == column ? .isSelected : [])
                    }
                }
                .padding(.horizontal, Space.m).padding(.vertical, Space.s)
            }
            .scrollIndicators(.hidden)
            .onChange(of: page) { _, now in if let now { withAnimation { proxy.scrollTo(now, anchor: .center) } } }
        }
    }

    private func fill(_ column: ProjectColumn) -> AnyShapeStyle {
        if over == column { return AnyShapeStyle(Tone.new.opacity(Fill.chip)) }
        return page == column ? AnyShapeStyle(LookSurface()) : AnyShapeStyle(Color.clear)
    }
}

/// A project's key in a rounded tile, coloured from the key so it's the same everywhere.
struct ProjectKey: View {
    let key: String
    var size: CGFloat = 40

    var body: some View {
        Text(key)
            .font(.system(size: size * (key.count > 2 ? 0.28 : 0.34), weight: .bold, design: .rounded))
            .foregroundStyle(tint)
            .frame(width: size, height: size)
            .background(tint.opacity(Fill.chip), in: RoundedRectangle(cornerRadius: size * 0.26, style: .continuous))
            .accessibilityHidden(true)
    }

    private var tint: Color {
        let hue = Double(key.unicodeScalars.reduce(0) { ($0 &* 31 &+ Int($1.value)) & 0xFFFF } % 360) / 360
        return Color(hue: hue, saturation: 0.55, brightness: 0.75)
    }
}

/// How much of a project or epic is done, from core's `progress` (its tasks by category).
struct ProgressRing: View {
    let progress: [String: Int]?
    var size: CGFloat = 28

    private var fraction: Double {
        guard let p = progress else { return 0 }
        let total = p.filter { $0.key != "dropped" }.values.reduce(0, +)
        return total == 0 ? 0 : Double(p["done"] ?? 0) / Double(total)
    }

    var body: some View {
        ZStack {
            Circle().stroke(.quaternary, lineWidth: 3.5)
            Circle().trim(from: 0, to: fraction).stroke(Tone.done, style: StrokeStyle(lineWidth: 3.5, lineCap: .round))
                .rotationEffect(.degrees(-90))
        }
        .frame(width: size, height: size)
        .accessibilityLabel("\(Int((fraction * 100).rounded())) percent done")
    }
}

/// A category's mark: an empty ring for what's not started, half for in progress, most of it for
/// in review, a green dot for done (the shapes Linear uses, in the board's colours).
struct ColumnDot: View {
    let column: ProjectColumn
    var size: CGFloat = 11

    var body: some View {
        ZStack {
            switch column {
            case .triage, .backlog:
                Circle().strokeBorder(.secondary, style: StrokeStyle(lineWidth: 1.6, dash: [2, 2]))
            case .todo:
                Circle().strokeBorder(.secondary, lineWidth: 1.6)
            case .active, .review:
                Circle().strokeBorder(Tone.working, lineWidth: 1.6)
                Circle().trim(from: 0, to: column == .active ? 0.5 : 0.75)
                    .stroke(Tone.working, lineWidth: size / 2 - 1.6)
                    .rotationEffect(.degrees(-90))
                    .padding(size / 4)
            case .done:
                Circle().fill(Tone.done)
            }
        }
        .frame(width: size, height: size)
        .accessibilityHidden(true)
    }
}

/// A card: its ref and kind, its people, its title, and at most one thing to know about it
/// (ui-rules.md, rule 7: four pieces at most). On a tracker's board, with nothing else to know,
/// that's its own state when it isn't its column's name.
struct ProjectCard: View {
    @Environment(AppModel.self) private var model
    @Environment(\.openURL) private var openURL
    let item: BoardV1.Item
    /// the tool's own state, when it isn't the column's (BoardSource.state(of:))
    var state: String? = nil
    /// a tool's people (BoardSource.person): its owner's name and picture, not one of the board's members
    var person: (String) -> PaneBoard.Person? = { _ in nil }
    /// the keyboard's card (KanbanView's ↑/↓/←/→)
    var selected = false

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack(spacing: 6) {
                if let ref = item.ref { Text(ref).font(.caption.weight(.semibold)).monospacedDigit().foregroundStyle(.secondary) }
                KindMark(kind: item.kind)
                Spacer(minLength: 0)
                people
            }
            Text(item.title).font(.subheadline.weight(.semibold)).foregroundStyle(.primary)
                .multilineTextAlignment(.leading).fixedSize(horizontal: false, vertical: true)
            if let status = CardStatus.of(item, me: model.me?.handle) {
                StatusChip(status: status)
            } else if let state {
                StateChip(state: state, column: ProjectColumn(rawValue: item.category))
            }
            if ProjectsModel.outcome(of: item) != nil { OutcomeChip(item: item) }
        }
        .padding(.horizontal, Space.m).padding(.vertical, 10)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(LookSurface(), in: RoundedRectangle(cornerRadius: Radius.card, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: Radius.card, style: .continuous)
            .strokeBorder(selected ? AnyShapeStyle(Tone.working) : AnyShapeStyle(LookEdge()), lineWidth: selected ? 2 : 1))
        .contentShape(RoundedRectangle(cornerRadius: Radius.card))
        .accessibilityElement(children: .combine)
        .accessibilityHint("Opens it")
        .accessibilityActions {                 // its links, which .combine leaves out (MB-610)
            ForEach(links, id: \.url) { link in Button(link.name) { openURL(link.url) } }
        }
    }

    /// who's on it, at most two: the owner, then its reviewers
    private var shown: [String] {
        Array(([item.ownerHandle].compactMap { $0 } + item.reviewerHandles.filter { $0 != item.ownerHandle }).prefix(2))
    }

    /// what the card names that opens: its people (the board's members), its status's task or person, its original
    private var links: [(name: String, url: URL)] {
        var out: [(name: String, url: URL)] = shown.filter { person($0) == nil }.map { ("Open \($0)'s profile", Ref.member($0)) }
        if let status = CardStatus.of(item, me: model.me?.handle), let url = status.link { out.append(("Open \(StatusChip.named(status))", url)) }
        if let original = ProjectsModel.original(of: item) { out.append(("Open \(original)", Ref.item(original))) }
        return out
    }

    private var people: some View {
        HStack(spacing: -5) {
            ForEach(shown, id: \.self) { handle in
                Group {
                    if let p = person(handle) {
                        PersonAvatar(person: p, size: 20)          // a tool's person: not one of the board's members
                    } else {
                        RefLink(Ref.member(handle)) { Avatar(member: model.members.first { $0.handle == handle }, size: 20) }
                            #if os(macOS)
                            .help("Open \(handle)'s profile")
                            #endif
                    }
                }
                .overlay { if item.workingHandles.contains(handle) { Circle().stroke(Tone.working, lineWidth: 2).padding(-2).allowsHitTesting(false) } }
            }
        }
    }
}

/// Someone in a tool (a board pane's `groups.people`): their picture, else their initials.
struct PersonAvatar: View {
    let person: PaneBoard.Person
    var size: CGFloat = 20

    var body: some View {
        Circle()
            .fill(tint.gradient)
            .frame(width: size, height: size)
            .overlay {
                Text(person.initials).font(.system(size: size * 0.38, weight: .semibold)).foregroundStyle(.white)
                if let url = person.avatar {
                    AsyncImage(url: url) { image in image.resizable().scaledToFill() } placeholder: { Color.clear }
                        .frame(width: size, height: size)
                        .clipShape(Circle())
                }
            }
            .help(person.name)
            .accessibilityLabel(person.name)
    }

    private var tint: Color {
        let hue = Double(person.handle.unicodeScalars.reduce(0) { ($0 &* 31 &+ Int($1.value)) & 0xFFFF } % 360) / 360
        return Color(hue: hue, saturation: 0.5, brightness: 0.7)
    }
}

/// A tool's own state on a card, with its column's mark: "In QA" under In review.
struct StateChip: View {
    let state: String
    let column: ProjectColumn?

    var body: some View {
        HStack(spacing: 5) {
            if let column { ColumnDot(column: column, size: 9) }
            Text(state).lineLimit(1)
        }
        .font(.caption.weight(.medium))
        .padding(.horizontal, 7).padding(.vertical, 4)
        .foregroundStyle(.secondary)
        .background(Color.secondary.opacity(Fill.chip), in: RoundedRectangle(cornerRadius: Radius.chip))
    }
}

/// The task a post is about (MB-526), on the post: `PFE-12 · In progress`, its state's dot before it. A tap opens the
/// task's card as a tapped ref in a post does (`pointman://item/PFE-12`); its title is in the tooltip and the label.
struct TaskChip: View {
    @Environment(\.openURL) private var openURL
    let task: PostTask

    var body: some View {
        Button { if let link = task.link { openURL(link) } } label: {
            TaskChipLabel(task: task).contentShape(RoundedRectangle(cornerRadius: Radius.chip))
        }
        .buttonStyle(.plain)
        .fixedSize()
        #if os(macOS)
        .clickable()
        .help("\(task.ref ?? "Task") · \(task.title): open its card (T on the selected post)")
        #endif
        .accessibilityLabel(Self.words(task))
        .accessibilityHint("Opens the task")
        .accessibilityIdentifier("task-chip")
    }

    /// "Task PFE-12, In progress: Ship the relay"
    static func words(_ task: PostTask) -> String {
        "Task\(task.ref.map { " \($0)" } ?? ""), \(task.state): \(task.title)"
    }
}

/// How a closed task closed (MB-576), on its card: "Not needed", or "Duplicate of MB-123", which opens the original as
/// a tapped ref in a post does (`pointman://item/MB-123`).
struct OutcomeChip: View {
    let item: BoardV1.Item

    var body: some View {
        if let words = ProjectsModel.outcome(of: item) {
            if let original = ProjectsModel.original(of: item) {
                RefLink(Ref.item(original)) { chip(words, "square.on.square", link: true) }
                    .fixedSize()
                    #if os(macOS)
                    .help("Open \(original), the task this duplicates")
                    #endif
                    .accessibilityHint("Opens \(original)")
                    .accessibilityIdentifier("task-duplicate-of")
            } else {
                chip(words, "slash.circle", link: false).accessibilityIdentifier("task-outcome")
            }
        }
    }

    private func chip(_ words: String, _ icon: String, link: Bool) -> some View {
        Label(words, systemImage: icon)
            .font(.caption.weight(.medium))
            .lineLimit(1)
            .imageScale(.small)
            .padding(.horizontal, 7).padding(.vertical, 4)
            .foregroundStyle(link ? AnyShapeStyle(Tone.new) : AnyShapeStyle(.secondary))
            .background(Color.secondary.opacity(Fill.chip), in: RoundedRectangle(cornerRadius: Radius.chip))
            .contentShape(RoundedRectangle(cornerRadius: Radius.chip))
    }
}

/// A task's Move to Project… (MB-627), Close as › Done / Not needed / Duplicate of…, and Delete… for the workspace's
/// owners and admins (MB-576; James, thread 2141 [17201]): in its card's menu on the board, its rows' in My work, the
/// Schedule and the Timeline, and in its own card's ⋯. Close as is off once it's closed (Move to opens it again); Delete…
/// isn't there at all for others (core refuses them anyway).
struct TaskCloseItems: View {
    @Environment(AppModel.self) private var model
    /// in a card's sheet (iOS): the picker and the confirm show over it
    @Environment(\.closeCardSheet) private var cardSheet
    let item: BoardV1.Item

    var body: some View {
        Button("Move to Project…") { model.askMove(item.id, inSheet: cardSheet != nil) }    // ⌥⌘P on the Mac
            .disabled(!model.canMove(item.id))
        Menu("Close as") {
            Button("Done") { close(.done) }
            Button("Not needed") { close(.notNeeded) }
            Button("Duplicate of…") { model.askDuplicate(item.id, inSheet: cardSheet != nil) }
        }
        .disabled(!model.canClose(item.id))
        if model.canDelete(item.id) {
            Button("Delete…", role: .destructive) { model.askDelete(item.id, inSheet: cardSheet != nil) }
        }
    }

    private func close(_ how: TaskClose) {
        Task { await model.closeTask(item.id, as: how) }
    }
}

/// A task chip's look, `PFE-12 · In progress` with its state's dot: on a post (TaskChip) and on search's task rows.
struct TaskChipLabel: View {
    let task: PostTask

    var body: some View {
        HStack(spacing: 5) {
            if let column = ProjectColumn(rawValue: task.category) { ColumnDot(column: column, size: 9) }
            Text(task.ref ?? "Task").fontWeight(.semibold).monospacedDigit().foregroundStyle(Tone.new)
            Text("·").foregroundStyle(.tertiary)
            Text(task.state).foregroundStyle(.secondary)
        }
        .lineLimit(1)
        .font(.caption.weight(.medium))
        .padding(.horizontal, 7).padding(.vertical, 3)
        .background(Color.secondary.opacity(Fill.chip), in: RoundedRectangle(cornerRadius: Radius.chip))
    }
}

/// task, bug or feature, as a small mark and word
struct KindMark: View {
    let kind: String

    var body: some View {
        Label(kind.capitalized, systemImage: kind == "bug" ? "ladybug" : kind == "feature" ? "sparkle" : "circle")
            .labelStyle(.titleAndIcon)
            .font(.caption)
            .foregroundStyle(.secondary)
            .imageScale(.small)
    }
}

/// The one thing a card says about where it stands, in the board's colours: red only when it
/// waits on you (or failed), the accent while someone works on it, the rest quiet.
struct CardStatus: Equatable {
    enum Tone { case needsYou, working, done, quiet }
    let text: String
    let icon: String
    let tone: Tone
    /// what it names, which it opens (MB-610): the task it needs, who's working on it or who it waits on
    var link: URL? = nil
    /// everyone it names, the first too: their profiles from its menu (MB-660, "loupe and 2 more at work")
    var people: [String] = []

    static func of(_ item: BoardV1.Item, me: String?) -> CardStatus? {
        let attention = item.attention ?? []
        if item.category == "review", let me, item.reviewerHandles.contains(me) {
            return CardStatus(text: "Waiting on you", icon: "person.fill", tone: .needsYou)
        }
        if let who = item.workingHandles.first {
            let more = item.workingHandles.count - 1
            return CardStatus(text: more > 0 ? "\(who) and \(more) more at work" : "\(who) is working", icon: "circle.fill", tone: .working,
                              link: Ref.member(who), people: item.workingHandles)
        }
        if let held = item.held {
            return CardStatus(text: "Held: \(held)", icon: "pause.fill", tone: .quiet)
        }
        // what core says it waits on (MB-611's waiting_on), once it sends Refs: its first, as it stands
        if attention.contains("blocked") || attention.contains("waiting"), let first = item.waitingOnRefs.first {
            let person = first.kind == "person" || first.kind == "agent"
            let name = person ? first.shown.replacingOccurrences(of: "@", with: "") : first.name ?? first.shown
            return CardStatus(text: person ? "Waiting on \(name)" : "Needs \(first.state == .noAccess ? first.shown : name)",
                              icon: person ? "hourglass" : "nosign", tone: .quiet, link: first.url)
        }
        if attention.contains("blocked"), let first = item.needKeys.first {
            return CardStatus(text: "Needs \(first)", icon: "nosign", tone: .quiet, link: Ref.item(first))
        }
        if attention.contains("waiting"), let who = item.reviewerHandles.first {
            return CardStatus(text: "Waiting on \(who)", icon: "hourglass", tone: .quiet, link: Ref.member(who))
        }
        if attention.contains("stale") {
            return CardStatus(text: "Quiet for a while", icon: "moon.zzz", tone: .quiet)
        }
        return nil
    }
}

/// A card's status; one that names a task or someone ("Needs MB-12", "Waiting on loupe") opens it (MB-610).
struct StatusChip: View {
    let status: CardStatus

    var body: some View {
        if let link = status.link {
            RefLink(link) { chip.contentShape(RoundedRectangle(cornerRadius: Radius.chip)) }
                .fixedSize()
                #if os(macOS)
                .help("Open \(Self.named(status))")
                #endif
                .accessibilityLabel(status.text)
                .accessibilityHint("Opens \(Self.named(status))")
                .accessibilityIdentifier("status-chip-link")
                .contextMenu {                                // everyone it names, the others too (MB-660)
                    if status.people.count > 1 { RefMenuItems(status.people.map { RefTarget.member($0) }) }
                }
        } else {
            chip
        }
    }

    private var chip: some View {
        Label(status.text, systemImage: status.icon)
            .font(.caption.weight(.medium))
            .lineLimit(1)
            .imageScale(.small)
            .padding(.horizontal, 7).padding(.vertical, 4)
            .foregroundStyle(status.link != nil && status.tone == .quiet ? Tone.new : color)   // a quiet one that opens reads as a link
            .background(color.opacity(Fill.chip), in: RoundedRectangle(cornerRadius: Radius.chip))
    }

    /// what its link opens, in words: "MB-12", "loupe's profile"
    static func named(_ status: CardStatus) -> String {
        guard let url = status.link, let route = AppModel.route(for: url) else { return "it" }
        switch route {
        case .item(let ref): return ref
        case .profile(let handle): return "\(handle)'s profile"
        default: return "it"
        }
    }

    private var color: Color {
        switch status.tone {
        case .needsYou: Tone.needsYou
        case .working: Tone.working
        case .done: Tone.done
        case .quiet: .secondary
        }
    }
}

/// What just happened, with Undo, at the bottom for a few seconds.
struct MoveToast: View {
    let text: String
    let tone: Color
    let action: (String, () -> Void)?
    let dismiss: () -> Void

    var body: some View {
        HStack(spacing: Space.m) {
            Text(text).font(.subheadline.weight(.medium)).lineLimit(2)
            if let action {
                Button(action.0) { action.1(); dismiss() }
                    .font(.subheadline.weight(.semibold))
                    .foregroundStyle(Tone.new)
                    .frame(minHeight: 44)
            }
        }
        .padding(.horizontal, Space.l).padding(.vertical, Space.xs)
        .background(.regularMaterial, in: Capsule())
        .overlay(Capsule().strokeBorder(tone.opacity(Fill.edge)))
        .padding(.bottom, Space.l)
        .transition(.move(edge: .bottom).combined(with: .opacity))
        .task {
            try? await Task.sleep(for: .seconds(6))
            dismiss()
        }
    }
}

// MARK: - a board's filter (MB-660)

/// A project link's filter (`pointman://project/MB?milestone=milestone_3`; loupe, thread 22629 [22809]): its board shows
/// only what's in it, on the Board, the Timeline and the Schedule alike, until the chip's × or Esc clears it. The link's
/// route puts it in ProjectFilter.asked by the project's key (RefLink.swift), where every board of that project reads it.
extension ProjectFilter {
    /// one thing it names, as its chip says it
    struct Part: Hashable {
        let symbol: String
        /// milestone, sprint or label
        let kind: String
        let name: String
    }

    /// What its chip says, a glyph for each: the milestone's title (a diamond, as the Timeline marks it), the sprint's
    /// name, the label. One not loaded yet says its id until it is.
    @MainActor func parts(in projects: ProjectsModel) -> [Part] {
        var out: [Part] = []
        if let milestone {
            out.append(Part(symbol: "diamond.fill", kind: "milestone",
                            name: projects.milestones.first { $0.id == milestone }?.title ?? milestone))
        }
        if let sprint {
            out.append(Part(symbol: "calendar", kind: "sprint", name: projects.sprints.first { $0.id == sprint }?.name ?? sprint))
        }
        if let label { out.append(Part(symbol: "tag", kind: "label", name: label)) }
        return out
    }
}

/// The filter over a board: what it shows only, and × (Esc) for the whole board again.
struct BoardFilterChip: View {
    @Environment(AppModel.self) private var model
    let key: String
    let filter: ProjectFilter
    /// Esc clears it: off while a card beside the board has Esc, or another panel has the keys (the Mac)
    var takesEsc = true

    var body: some View {
        let parts = filter.parts(in: model.projects)
        let words = parts.map { "\($0.kind) \($0.name)" }.joined(separator: ", ")
        HStack(spacing: Space.s) {
            ForEach(parts, id: \.kind) { p in
                Label(p.name, systemImage: p.symbol).lineLimit(1)
            }
            Button { clear() } label: {
                Image(systemName: "xmark.circle.fill").foregroundStyle(.secondary)
                    .frame(width: 24, height: 24)
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .keyboardShortcut(takesEsc ? .cancelAction : nil)
            #if os(macOS)
            .clickable()
            .help("Show the whole board (Esc)")
            #endif
            .accessibilityLabel("Show the whole board")
            .accessibilityIdentifier("board-filter-clear")
        }
        .font(.subheadline.weight(.semibold))
        .foregroundStyle(Tone.new)
        .padding(.leading, Space.m).padding(.trailing, Space.xs)
        .frame(minHeight: 30)
        .background(Tone.new.opacity(Fill.chip), in: Capsule())
        .fixedSize()
        .accessibilityElement(children: .contain)
        .accessibilityLabel("Only \(words)")
        .accessibilityIdentifier("board-filter")
    }

    private func clear() {
        withAnimation(.snappy(duration: 0.25)) { ProjectFilter.asked[key] = nil }
    }
}
