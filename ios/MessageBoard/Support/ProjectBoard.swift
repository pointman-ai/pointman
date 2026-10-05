import SwiftUI

// A project's board, the kanban (design: thread 2141, option A's columns): a column per category,
// the cards in the manual order. Drop a card on a column, or on its name in the strip, to move it
// there; drop it on a card to put it just before that one. Every move shows at once, with Undo.
// On the iPhone you page through the columns (the next one peeks in); on the iPad and the Mac
// they all show side by side. Beside it, the Gantt view (MB-81, Gantt*.swift): the Timeline,
// zooming out into the Roadmap, or the Schedule on an upright iPhone. Shared with the Mac.

/// A project's views. The Timeline is the Schedule on an upright iPhone.
enum ProjectView: String {
    case board, timeline
}

struct ProjectBoardView: View {
    @Environment(AppModel.self) private var model
    #if os(iOS)
    @Environment(\.horizontalSizeClass) private var sizeClass
    @Environment(\.verticalSizeClass) private var heightClass
    #endif
    /// the project this opened on (nil: it opened on the Roadmap)
    let home: String?
    /// opens a card (its item's id)
    var open: (String) -> Void
    @State private var page: ProjectColumn? = .todo
    @State private var failed: String?
    @AppStorage("projectView") private var view = ProjectView.board
    /// the Gantt view's zoom: the days across it
    @AppStorage("ganttDays") private var days = GanttStop.month.days
    /// what the Gantt view shows: this project, or (zoomed out) the Roadmap
    @State private var scope: GanttScope

    init(key: String, open: @escaping (String) -> Void) {
        home = key
        self.open = open
        _scope = State(initialValue: .project(key))
    }

    /// The Roadmap across projects (the Mac's sidebar, the iPad's Projects): B, zoomed out.
    init(roadmap open: @escaping (String) -> Void) {
        home = nil
        self.open = open
        _scope = State(initialValue: .roadmap)
    }

    private var projects: ProjectsModel { model.projects }

    /// the project on screen: the one zoomed into, else the one this opened on
    private var key: String { scope.project ?? home ?? projects.projects.first?.ref ?? "" }

    /// Triage shows only while something's in it; dropped items never do.
    private var columns: [ProjectColumn] {
        ProjectColumn.allCases.filter { $0 != .triage || !projects.cards(key, in: .triage).isEmpty }
    }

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
                    LoadingView()
                }
            } else if view == .timeline {
                gantt
            } else if wide {
                sideBySide
            } else {
                paged
            }
        }
        .background { SkyBackground() }
        #if os(iOS)
        .safeAreaInset(edge: .top, spacing: 0) { pickers.padding(.horizontal, Space.l).padding(.vertical, Space.xs) }
        .toolbar(phone && !upright && view == .timeline ? .hidden : .automatic, for: .tabBar)   // sideways, the rows need the height
        #else
        .toolbar { ToolbarItemGroup(placement: .primaryAction) { pickers } }
        #endif
        .navigationTitle(title)
        .task { await load() }
        .task(id: scope == .roadmap && view == .timeline) { if scope == .roadmap && view == .timeline { await loadRoadmap() } }
        .onAppear(perform: settle)
        .overlay(alignment: .bottom) { toast }
        .animation(.snappy(duration: 0.25), value: projects.lastMove)
        .animation(.snappy(duration: 0.25), value: projects.lastReplan)
    }

    private var title: String {
        if view == .timeline && scope == .roadmap { return "Roadmap" }
        return projects.projects.first { $0.ref == key }?.title ?? key
    }

    // MARK: the Gantt view

    /// A on the iPad, the Mac and a sideways iPhone (B past Quarter, but not on the iPhone); C upright.
    @ViewBuilder private var gantt: some View {
        if upright {
            GanttSchedule(key: key, open: open)
        } else {
            GanttChart(scope: $scope, days: $days, home: home, names: wide && !phone, allowsRoadmap: !phone,
                       open: openRow, failed: { failed = $0 })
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
            open(id)
        }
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
                        Text(s.title).tag(s)
                    }
                }
                .pickerStyle(.segmented)
                .fixedSize()
                .accessibilityIdentifier("gantt-zoom")
                #if os(macOS)
                Button { zoom(by: GanttZoom.step) } label: { Label("Zoom Out", systemImage: "minus.magnifyingglass") }
                    .keyboardShortcut("-", modifiers: .command)
                    .help("Zoom out (⌘−): past Quarter, the Roadmap")
                Button { zoom(by: 1 / GanttZoom.step) } label: { Label("Zoom In", systemImage: "plus.magnifyingglass") }
                    .keyboardShortcut("=", modifiers: .command)
                    .help("Zoom in (⌘+)")
                #endif
            }
        }
    }

    private var viewPick: Binding<ProjectView> {
        Binding(get: { view }, set: { now in
            if now == .board, scope == .roadmap { scope = .project(key) }
            view = now
        })
    }

    private var stop: Binding<GanttStop> {
        Binding(get: { GanttStop.nearest(days, roadmap: !phone && scope == .roadmap) },
                set: { s in withAnimation(.smooth(duration: 0.45)) { days = s.days } })
    }

    private func zoom(by factor: Double) {
        withAnimation(.smooth(duration: 0.3)) { days = GanttZoom.clamp(days * factor, roadmap: !phone) }
    }

    /// A zoom kept from the Roadmap opens a project at Quarter; the Roadmap opens zoomed out.
    private func settle() {
        if home == nil {
            view = .timeline
            if days < GanttZoom.roadmapFrom { days = GanttStop.roadmap.days }
        } else if days >= GanttZoom.roadmapFrom || (phone && days > GanttStop.quarter.days) {
            days = GanttStop.quarter.days
        }
    }

    private func loadRoadmap() async {
        guard let (api, ws) = await session() else { return }
        await projects.loadRoadmap(api, ws: ws)
    }

    // MARK: layouts

    /// The iPhone: the strip of column names on top, one column at a time below.
    private var paged: some View {
        VStack(spacing: 0) {
            ColumnStrip(columns: columns, counts: counts, page: $page) { ids, column in drop(ids, on: column) }
            ScrollView(.horizontal) {
                LazyHStack(alignment: .top, spacing: Space.m) {
                    ForEach(columns) { column in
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
            .refreshable { await load() }
        }
    }

    /// The iPad and the Mac: every column side by side, in one scroll view both ways (a scroll view
    /// per column took the navigation bar's inset twice). An empty column is narrower.
    private var sideBySide: some View {
        ScrollView([.horizontal, .vertical]) {
            HStack(alignment: .top, spacing: Space.m) {
                ForEach(columns) { column in
                    columnStack(column)
                        .frame(width: counts[column, default: 0] == 0 ? 176 : 248)
                }
            }
            .padding(.horizontal, Space.l)
            .padding(.bottom, Space.xl)
        }
        .refreshable { await load() }
    }

    private func columnStack(_ column: ProjectColumn) -> some View {
        let cards = projects.cards(key, in: column)
        return VStack(alignment: .leading, spacing: Space.s) {
            HStack(spacing: Space.s) {
                ColumnDot(column: column)
                Text(column.title).font(.subheadline.weight(.semibold))
                Text("\(cards.count)").font(.subheadline).foregroundStyle(.secondary).monospacedDigit()
                Spacer()
            }
            .padding(.horizontal, Space.xs)
            .padding(.top, Space.s)
            .accessibilityElement(children: .combine)
            .accessibilityAddTraits(.isHeader)
            ForEach(cards, id: \.id) { item in
                Button { open(item.id) } label: { ProjectCard(item: item) }
                    .buttonStyle(.plain)
                    // the drag preview is drawn outside this view's environment, so it's handed the model
                    .draggable(item.id) { ProjectCard(item: item).frame(width: 240).environment(model) }
                    .dropDestination(for: String.self) { ids, _ in drop(ids, on: column, before: item.id) }
                    .contextMenu { moveMenu(item) }
                    .accessibilityActions { moveActions(item) }
            }
            if cards.isEmpty {
                Text(column == .done ? "Nothing done yet" : "Drop a card here")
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
        Dictionary(uniqueKeysWithValues: ProjectColumn.allCases.map { ($0, projects.cards(key, in: $0).count) })
    }

    // MARK: moving

    @ViewBuilder private func moveMenu(_ item: BoardV1.Item) -> some View {
        Menu("Move to") {
            ForEach(ProjectColumn.allCases.filter { $0.rawValue != item.category }) { column in
                Button(column.title) { move(item.id, to: column) }
            }
        }
        if let ref = item.ref {
            Button("Copy \(ref)") { copy(ref) }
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
        ForEach(ProjectColumn.allCases.filter { $0.rawValue != item.category }) { column in
            Button("Move to \(column.title)") { move(item.id, to: column) }
        }
    }

    /// A drop: a card from another column moves there; on a card, it also goes just before it.
    private func drop(_ ids: [String], on column: ProjectColumn, before other: String? = nil) -> Bool {
        guard let id = ids.first, id != other, let item = projects.items[id] else { return false }
        Task {
            guard let (api, ws) = await session() else { return }
            do {
                if item.category != column.rawValue { try await projects.move(id, to: column.rawValue, api: api, ws: ws) }
                if let other { try await projects.place(id, before: other, api: api, ws: ws) }
            } catch {
                failed = error.localizedDescription
            }
        }
        return true
    }

    private func move(_ id: String, to column: ProjectColumn) { _ = drop([id], on: column) }

    // MARK: Undo

    @ViewBuilder private var toast: some View {
        if let failed {
            MoveToast(text: failed, tone: Tone.needsYou, action: nil) { self.failed = nil }
        } else if view == .timeline, let shown = projects.lastReplan {
            MoveToast(text: shown.text, tone: Tone.new, action: ("Undo", {
                Task {
                    guard let (api, ws) = await session() else { return }
                    do { try await projects.replan(shown.item, shown.end, to: shown.from, api: api, ws: ws, undoing: true) }
                    catch { failed = error.localizedDescription }
                }
            })) { if projects.lastReplan == shown { projects.lastReplan = nil } }
            .id(shown.id)
        } else if let shown = projects.lastMove {
            MoveToast(text: "\(shown.ref ?? "It") moved to \(shown.to)", tone: Tone.new, action: ("Undo", {
                Task {
                    guard let (api, ws) = await session() else { return }
                    do { try await projects.undo(shown, api: api, ws: ws) } catch { failed = error.localizedDescription }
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
        let start = [ProjectColumn.active, .review, .todo].first { counts[$0, default: 0] > 0 } ?? .todo
        page = nil
        try? await Task.sleep(for: .milliseconds(80))
        page = start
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
/// (ui-rules.md, rule 7: four pieces at most).
struct ProjectCard: View {
    @Environment(AppModel.self) private var model
    let item: BoardV1.Item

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
            }
        }
        .padding(.horizontal, Space.m).padding(.vertical, 10)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(LookSurface(), in: RoundedRectangle(cornerRadius: Radius.card, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: Radius.card, style: .continuous).strokeBorder(LookEdge()))
        .contentShape(RoundedRectangle(cornerRadius: Radius.card))
        .accessibilityElement(children: .combine)
        .accessibilityHint("Opens it")
    }

    private var people: some View {
        HStack(spacing: -5) {
            ForEach(Array(([item.owner].compactMap { $0 } + (item.reviewers ?? []).filter { $0 != item.owner }).prefix(2)), id: \.self) { handle in
                Avatar(member: model.members.first { $0.handle == handle }, size: 20)
                    .overlay { if item.working?.contains(handle) == true { Circle().stroke(Tone.working, lineWidth: 2).padding(-2) } }
            }
        }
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

    static func of(_ item: BoardV1.Item, me: String?) -> CardStatus? {
        let attention = item.attention ?? []
        if item.category == "review", let me, (item.reviewers ?? []).contains(me) {
            return CardStatus(text: "Waiting on you", icon: "person.fill", tone: .needsYou)
        }
        if let who = item.working?.first {
            let more = (item.working?.count ?? 1) - 1
            return CardStatus(text: more > 0 ? "\(who) and \(more) more at work" : "\(who) is working", icon: "circle.fill", tone: .working)
        }
        if let held = item.held {
            return CardStatus(text: "Held: \(held)", icon: "pause.fill", tone: .quiet)
        }
        if attention.contains("blocked"), let first = item.needs?.first {
            return CardStatus(text: "Needs \(first)", icon: "nosign", tone: .quiet)
        }
        if attention.contains("waiting"), let who = item.reviewers?.first {
            return CardStatus(text: "Waiting on \(who)", icon: "hourglass", tone: .quiet)
        }
        if attention.contains("stale") {
            return CardStatus(text: "Quiet for a while", icon: "moon.zzz", tone: .quiet)
        }
        return nil
    }
}

struct StatusChip: View {
    let status: CardStatus

    var body: some View {
        Label(status.text, systemImage: status.icon)
            .font(.caption.weight(.medium))
            .lineLimit(1)
            .imageScale(.small)
            .padding(.horizontal, 7).padding(.vertical, 4)
            .foregroundStyle(color)
            .background(color.opacity(Fill.chip), in: RoundedRectangle(cornerRadius: Radius.chip))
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
