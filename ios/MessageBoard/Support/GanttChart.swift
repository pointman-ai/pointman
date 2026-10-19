import SwiftUI

// A, a project's Timeline, and B, the Roadmap, as one chart (MB-81; design [2501]; James [2513]).
// Zooming out past Quarter turns the Timeline into the Roadmap: the project's tasks fold into their
// epics and the other projects' lanes ease in around them. Further out, the epics fold into one bar per
// project. Zooming back in returns to the project you came from. Pinch on the iPad and the Mac's
// trackpad, ⌘− and ⌘+ on the Mac, or the zoom picker. Drag a bar's end to replan, with Undo. Names get a
// column of their own on the iPad and the Mac; on a sideways iPhone they ride beside the bars.
//
// The chart is one scroll view both ways. What spans the whole width (day stripes, sprint bands, B's
// lanes, lines for needs, the axis) is drawn only for the part on screen and pinned to it, so a long
// range never makes a huge layer. Shared with the Mac.

struct GanttChart: View {
    @Environment(AppModel.self) private var model
    @Binding var scope: GanttScope
    /// the days across the chart: its zoom
    @Binding var days: Double
    /// where zooming back in from the Roadmap goes (the project you came from)
    let home: String?
    /// a names column (iPad, Mac); else names ride beside the bars
    var names: Bool = true
    /// zooming out past Quarter opens the Roadmap (not on the iPhone)
    var allowsRoadmap: Bool = true
    let open: (String) -> Void
    let failed: (String) -> Void

    @State private var scroll = GanttScroll()
    @State private var position = ScrollPosition(point: .zero)
    @State private var pinchFrom: Double?
    /// the day (from the range's start) a pinch holds still, fixed when it begins
    @State private var pinchDay: Double?
    /// where in the chart's width a zoom holds still (0…1; the middle unless pinched)
    @State private var anchor: CGFloat = 0.5
    @State private var placed = false
    /// B with its epics folded into a bar per project (zoomed out past GanttZoom.projectsFrom)
    @State private var folded = false
    /// a scope the zoom already scrolled for (so the scope's own change doesn't scroll again)
    @State private var scrolledFor: GanttScope?

    private var projects: ProjectsModel { model.projects }
    /// The names column: 30% of the width, between 180 and 300 points (the iPad with all its
    /// columns showing leaves the chart little room).
    private func nameWidth(_ width: CGFloat) -> CGFloat {
        names ? min(300, max(180, (width * 0.3).rounded())) : 0
    }
    static let header: CGFloat = 56
    /// Behind the names column and the axis: nothing scrolls under them (chartArea), so on the Mac
    /// they're the pane's sky itself, where a bar drew flat grey (MB-178); the iPhone and iPad keep
    /// their translucent bar.
    #if os(macOS)
    static let sticky = AnyShapeStyle(Color.clear)
    #else
    static let sticky = AnyShapeStyle(.bar)
    #endif

    var body: some View {
        GeometryReader { geo in
            let today = GanttDay.today
            let layout = GanttLayout(rows: rows(today: today), range: range(today: today), days: days,
                                     viewport: geo.size, nameWidth: nameWidth(geo.size.width), today: today)
            ScrollView([.horizontal, .vertical]) {
                content(layout)
            }
            .scrollPosition($position)
            .defaultScrollAnchor(layout.opening, for: .initialOffset)
            .scrollIndicators(.automatic)
            .onScrollGeometryChange(for: GanttScroll.Seen.self) { g in
                GanttScroll.Seen(offset: g.contentOffset, insets: g.contentInsets, visible: g.visibleRect)
            } action: { _, now in scroll.seen = now }
            .simultaneousGesture(pinch(layout))
            .onChange(of: days) { old, new in rezoom(from: old, to: new, layout: layout) }
            .onChange(of: scope) { old, new in rescope(from: old, to: new, layout: layout) }
            .onChange(of: layout.ready) { _, ready in if ready { place(layout) } }
            .onChange(of: layout.range.lowerBound) { old, new in
                let moved = CGFloat(GanttDay.between(new, old)) * layout.dayWidth
                position.scrollTo(point: CGPoint(x: max(0, scroll.seen.offset.x + moved), y: scroll.seen.offset.y))
            }
            .onAppear { if layout.ready { place(layout) } }
        }
    }

    // MARK: rows and range

    private func rows(today: Date) -> [GanttRow] {
        switch scope {
        case .project(let key): GanttRows.timeline(key, in: projects, today: today)
        case .roadmap: GanttRows.roadmap(projects, epics: !folded, today: today)
        }
    }

    /// The days the chart can scroll across: everything loaded, with room either side. The same for
    /// A and B, so zooming between them only moves what changed.
    private func range(today: Date) -> ClosedRange<Date> {
        var first = GanttDay.adding(-42, to: today)
        var last = GanttDay.adding(120, to: today)
        for it in projects.items.values where it.level != "project" {
            let bar = it.bar(today: today)
            first = min(first, bar.firstDay)
            last = max(last, bar.lastDay(today: today))
        }
        return GanttDay.week(of: GanttDay.adding(-14, to: first))...GanttDay.adding(45, to: last)
    }

    // MARK: the chart

    @ViewBuilder private func content(_ layout: GanttLayout) -> some View {
        ZStack(alignment: .topLeading) {
            ZStack(alignment: .topLeading) {
                GanttGrid(layout: layout, scroll: scroll, dayWidth: layout.dayWidth, scope: scope)
                    .allowsHitTesting(false)
                ForEach(layout.placed) { row in
                    if let bar = row.row.bar {
                        GanttBarView(row: row.row, bar: bar, layout: layout, labels: true,
                                     open: open, replan: replan)
                            .offset(x: layout.x(bar.firstDay), y: row.y + (row.row.height - GanttBarView.height(row.row)) / 2)
                            .transition(.opacity.combined(with: .scale(scale: 0.9, anchor: .leading)))
                    }
                }
                GanttTitles(layout: layout, scroll: scroll)
                    .allowsHitTesting(false)
                GanttMarks(layout: layout, scroll: scroll)
                    .allowsHitTesting(false)
            }
            .mask(alignment: .topLeading) { chartArea(layout) }
            if names {
                GanttNames(layout: layout, scroll: scroll, open: open)
            }
            GanttAxis(layout: layout, scroll: scroll, dayWidth: layout.dayWidth)
                .allowsHitTesting(false)
        }
        .frame(width: layout.contentSize.width, height: layout.contentSize.height, alignment: .topLeading)
    }

    /// Where the scrolling chart shows: the screen less the names column and the axis, so nothing
    /// passes under them and they can sit on the sky as it is (MB-178), not on a bar of their own.
    private func chartArea(_ layout: GanttLayout) -> some View {
        let screen = scroll.seen.screen(layout.viewport)
        return Rectangle()
            .frame(width: max(screen.width - layout.nameWidth, 0), height: max(screen.height - GanttChart.header, 0))
            .offset(x: screen.minX + layout.nameWidth, y: screen.minY + GanttChart.header)
    }

    // MARK: zoom

    private func pinch(_ layout: GanttLayout) -> some Gesture {
        MagnifyGesture()
            .onChanged { value in
                if pinchFrom == nil {
                    pinchFrom = days
                    let screen = scroll.seen.screen(layout.viewport)
                    let chart = max(screen.width - layout.nameWidth, 1)
                    let at = value.startLocation.x - layout.nameWidth
                    anchor = at > 0 ? min(at / chart, 1) : 0.5          // on the names: the middle
                    pinchDay = (screen.minX + chart * anchor) / layout.dayWidth
                }
                days = GanttZoom.clamp((pinchFrom ?? days) / value.magnification, roadmap: allowsRoadmap)
            }
            .onEnded { _ in
                pinchFrom = nil
                pinchDay = nil
                anchor = 0.5
            }
    }

    /// The zoom changed (a pinch, ⌘− or ⌘+, the picker): keep the day under the pinch, or in the
    /// middle, where it was; past Quarter open the Roadmap, and back.
    private func rezoom(from old: Double, to new: Double, layout: GanttLayout) {
        let seen = scroll.seen
        let screen = seen.screen(layout.viewport)
        let chart = max(screen.width - layout.nameWidth, 1)
        let oldWidth = max(layout.viewport.width - layout.nameWidth, 160) / old
        let held = pinchDay ?? (screen.minX + chart * anchor) / oldWidth   // days from the range's start, at the anchor
        let left = held * layout.dayWidth - chart * anchor           // where the screen's left edge goes
        let x = max(0, left + seen.offset.x - screen.minX)
        var next: GanttScope?
        if allowsRoadmap, new >= GanttZoom.roadmapFrom, scope != .roadmap {
            next = .roadmap
        } else if allowsRoadmap, new < GanttZoom.roadmapFrom, scope == .roadmap {
            next = (home ?? lane(at: layout, seen: seen) ?? projects.projects.first?.ref).map { .project($0) }
        }
        if let next {
            scrolledFor = next
            position.scrollTo(point: CGPoint(x: x, y: top(of: next, from: scope, layout: layout)))
            withAnimation(.smooth(duration: 0.45)) { scope = next }
        } else {
            position.scrollTo(point: CGPoint(x: x, y: seen.offset.y))
        }
        let fold = new >= GanttZoom.projectsFrom
        if fold != folded { withAnimation(.smooth(duration: 0.4)) { folded = fold } }
    }

    /// The scope changed some other way (a project's lane tapped in the Roadmap): its top.
    private func rescope(from old: GanttScope, to new: GanttScope, layout: GanttLayout) {
        if scrolledFor == new { scrolledFor = nil; return }
        position.scrollTo(point: CGPoint(x: scroll.seen.offset.x, y: top(of: new, from: old, layout: layout)))
    }

    /// Where a scope opens: the Roadmap on the lane of the project you were in, a project at its top.
    private func top(of new: GanttScope, from old: GanttScope, layout: GanttLayout) -> CGFloat {
        guard case .project(let key) = old, new == .roadmap else { return 0 }
        let rows = GanttLayout.place(GanttRows.roadmap(projects, epics: !folded, today: layout.today))
        guard let lane = rows.firstIndex(where: { $0.row.kind == .project && $0.row.lane == key }) else { return 0 }
        let heading = rows[..<lane].last { $0.row.kind == .initiative } ?? rows[lane]   // with its initiative's name
        return max(0, heading.y - Self.header - 6)
    }

    /// The project whose lane is in the middle of the screen (zooming in from the Roadmap opened on its own).
    private func lane(at layout: GanttLayout, seen: GanttScroll.Seen) -> String? {
        let middle = seen.screen(layout.viewport).midY
        return layout.placed.last { $0.y <= middle && $0.row.lane != nil }?.row.lane
    }

    /// First look: today a quarter of the way across. Asked again a moment later if the scroll view
    /// didn't have its content yet the first time.
    private func place(_ layout: GanttLayout) {
        guard !placed else { return }
        placed = true
        Task { @MainActor in
            for wait in [0, 150, 500] {
                try? await Task.sleep(for: .milliseconds(wait))
                let seen = scroll.seen
                let chart = max(seen.screen(layout.viewport).width - layout.nameWidth, 1)
                let x = max(0, layout.x(layout.today) - layout.nameWidth - chart * 0.25 - seen.insets.leading)
                if wait > 0, abs(seen.offset.x - x) < 2 { break }
                position.scrollTo(point: CGPoint(x: x, y: seen.offset.y))
            }
        }
    }

    // MARK: replanning

    private func replan(_ id: String, _ end: ShownReplan.End, _ day: Date) {
        Task {
            guard let api = model.api, let ws = try? await model.workspaceID(BoardV1(api)) else { return }
            do {
                try await projects.replan(id, end, to: GanttDay.ymd(day), api: api, ws: ws)
            } catch {
                failed(LoadFailure(error).message)
            }
        }
    }
}

/// Where the scroll view is, read by the pinned layers only (so a scroll doesn't redraw every bar).
@Observable
final class GanttScroll {
    struct Seen: Equatable {
        var offset: CGPoint = .zero
        var insets: EdgeInsets = EdgeInsets()
        /// what's on screen, in the content's coordinates (under the side and bottom bars too)
        var visible: CGRect = .zero

        /// The part of the content the chart is read in: from what's beside it on the left (the Mac's
        /// floating sidebar) across what's on screen, and from below the bars on top (the pickers, the
        /// navigation bar) to the bottom.
        func screen(_ viewport: CGSize) -> CGRect {
            guard visible.width > 0 else { return CGRect(origin: .zero, size: viewport) }
            let left = max(0, offset.x + insets.leading), top = max(0, offset.y + insets.top)
            return CGRect(x: left, y: top, width: max(visible.maxX - left, 1), height: max(visible.maxY - top, 1))
        }

        /// All of what's on screen across (under a sidebar or a sideways iPhone's notch too), for the
        /// grid and the axis behind the bars.
        func cover(_ viewport: CGSize) -> CGRect {
            let screen = screen(viewport)
            guard visible.width > 0 else { return screen }
            let left = min(screen.minX, max(0, visible.minX))
            return CGRect(x: left, y: screen.minY, width: screen.maxX - left, height: screen.height)
        }
    }

    var seen = Seen()
}

/// Rows placed down the chart, and days across it.
struct GanttLayout {
    struct Placed: Identifiable {
        let row: GanttRow
        let y: CGFloat
        var id: String { row.id }
    }

    let placed: [Placed]
    let range: ClosedRange<Date>
    let days: Double
    let viewport: CGSize
    let nameWidth: CGFloat
    let today: Date
    let dayWidth: CGFloat
    let contentSize: CGSize

    init(rows: [GanttRow], range: ClosedRange<Date>, days: Double, viewport: CGSize, nameWidth: CGFloat, today: Date) {
        placed = Self.place(rows)
        self.range = range
        self.days = days
        self.viewport = viewport
        self.nameWidth = nameWidth
        self.today = today
        dayWidth = max(viewport.width - nameWidth, 160) / days
        let span = CGFloat(GanttDay.between(range.lowerBound, range.upperBound) + 1)
        let height = GanttChart.header + (placed.last.map { $0.y + $0.row.height - GanttChart.header } ?? 0) + 48
        contentSize = CGSize(width: nameWidth + span * dayWidth, height: max(height, viewport.height))
    }

    static func place(_ rows: [GanttRow]) -> [Placed] {
        var y = GanttChart.header + 6
        return rows.map { row in
            defer { y += row.height }
            return Placed(row: row, y: y)
        }
    }

    var ready: Bool { !placed.isEmpty && viewport.width > 0 }

    /// Where the chart first opens: today a quarter of the way across, at the top.
    var opening: UnitPoint {
        let chart = max(viewport.width - nameWidth, 1)
        let room = max(contentSize.width - viewport.width, 1)
        return UnitPoint(x: min(max((x(today) - nameWidth - chart * 0.25) / room, 0), 1), y: 0)
    }

    /// A day's left edge, across the content.
    func x(_ day: Date) -> CGFloat {
        nameWidth + CGFloat(GanttDay.between(range.lowerBound, day)) * dayWidth
    }

    /// The day under a point across the content.
    func day(at x: CGFloat) -> Date {
        GanttDay.adding(Int(((x - nameWidth) / dayWidth).rounded(.down)), to: range.lowerBound)
    }
}

// MARK: - the bars

/// One bar: the plan as an outline, what happened as a fill, its ends draggable to replan.
struct GanttBarView: View {
    let row: GanttRow
    let bar: GanttBar
    let layout: GanttLayout
    let labels: Bool
    let open: (String) -> Void
    let replan: (String, ShownReplan.End, Date) -> Void
    /// an end being dragged, by how many days
    @State private var drag: (side: Side, days: Int)?

    /// the plan's left or right end (which field each is: GanttBar.leftEnd, rightEnd)
    enum Side { case left, right }

    static func height(_ row: GanttRow) -> CGFloat {
        switch row.kind {
        case .task: 18
        case .epic: 22
        case .project: 24
        case .initiative: 0
        }
    }

    private var dayWidth: CGFloat { layout.dayWidth }
    private var height: CGFloat { Self.height(row) }

    /// the bar's plan with a drag applied
    private var plan: (Date, Date) {
        var a = bar.planStart
        var b = bar.planEnd ?? bar.planStart
        if let drag {
            if drag.side == .left { a = GanttDay.adding(drag.days, to: a) } else { b = GanttDay.adding(drag.days, to: b) }
        }
        return (min(a, b), max(a, b))
    }

    private var first: Date { min(plan.0, bar.firstDay) }
    private var last: Date { max(plan.1, bar.lastDay(today: layout.today)) }
    private func x(_ d: Date) -> CGFloat { CGFloat(GanttDay.between(bar.firstDay, d)) * dayWidth }
    private func width(_ a: Date, _ b: Date) -> CGFloat { max(CGFloat(GanttDay.between(a, b) + 1) * dayWidth, 4) }

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: row.kind == .task ? 5 : 6, style: .continuous)
        ZStack(alignment: .leading) {
            // the plan: an outline (dashed until work begins), filled with the done share on epics
            shape.fill(LookSurface())
                .overlay(alignment: .leading) {
                    if let p = bar.progress, p > 0 {
                        shape.fill(Tone.done.opacity(0.45)).frame(width: width(plan.0, plan.1) * p)
                    }
                }
                .overlay { shape.strokeBorder(edge, style: stroke) }
                .frame(width: width(plan.0, plan.1), height: height)
                .offset(x: x(plan.0))
                .opacity(bar.tone == .done && row.kind == .task ? 0 : 1)
            // what happened: from the first move into work to the close, or today
            if let span = bar.actual(today: layout.today), row.kind == .task {
                shape.fill(fill).frame(width: width(span.0, span.1), height: height).offset(x: x(span.0))
            }
            // late: the days past the target, in red
            if bar.tone == .late, let due = bar.planEnd, row.kind != .project {
                let from = GanttDay.adding(1, to: due)
                shape.fill(Tone.needsYou.opacity(Fill.chip))
                    .overlay { shape.strokeBorder(Tone.needsYou.opacity(0.6), style: StrokeStyle(lineWidth: 1, dash: [3, 2])) }
                    .frame(width: width(from, layout.today), height: height)
                    .offset(x: x(from))
            }
            if canReplan { handles }
        }
        .frame(width: width(first, last), height: height, alignment: .leading)
        .contentShape(Rectangle())
        .onTapGesture { if let id = row.item?.id { open(id) } }
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(GanttWords.label(row, bar: bar, today: layout.today))
        .accessibilityIdentifier("gantt-bar-\(row.ref ?? row.id)")
        .accessibilityAddTraits(.isButton)
        .accessibilityAction { if let id = row.item?.id { open(id) } }
        .accessibilityActions {
            if canReplan {
                Button("End a day later") { shift(.right, 1) }
                Button("End a day earlier") { shift(.right, -1) }
                Button("Start a day later") { shift(.left, 1) }
                Button("Start a day earlier") { shift(.left, -1) }
            }
        }
        .overlay(alignment: .leading) {
            if labels && (row.kind == .task || width(plan.0, plan.1) < 90) {
                beside.offset(x: width(first, last) + 6).accessibilityHidden(true)
                    .onTapGesture { if let id = row.item?.id { open(id) } }
            }
        }
        .overlay(alignment: .topLeading) { if let drag { dayChip(drag).accessibilityHidden(true) } }
        .animation(.snappy(duration: 0.15), value: drag?.days)
    }

    /// Tasks (and narrow bars) carry their name beside them; wider epics and projects carry it inside
    /// (GanttTitles).
    private var beside: some View {
        HStack(spacing: 5) {
            if let ref = row.ref { Text(ref).foregroundStyle(.secondary).monospacedDigit() }
            Text(row.title).foregroundStyle(.primary)
        }
        .font(row.kind == .task ? .caption : .caption.weight(.semibold))
        .lineLimit(1)
        .fixedSize()
    }

    private var edge: Color {
        switch bar.tone {
        case .notStarted: .secondary
        case .atWork: Tone.working
        case .done: Tone.done
        case .late: Tone.needsYou
        }
    }

    private var stroke: StrokeStyle {
        let dashed = bar.tone == .notStarted || (bar.tone == .late && bar.started == nil)
        return StrokeStyle(lineWidth: row.kind == .task ? 1.2 : 1.6, dash: dashed ? [4, 3] : [])
    }

    private var fill: Color {
        switch bar.tone {
        case .done: Tone.done.opacity(0.55)
        case .late: Tone.needsYou.opacity(0.22)
        default: Tone.working.opacity(0.22)
        }
    }

    // MARK: replanning

    private var canReplan: Bool { row.kind != .project && bar.tone != .done && row.item != nil }

    /// a handle on each end of the plan: drag it to move `start` or `target`
    private var handles: some View {
        let hit: CGFloat = 16
        return ZStack(alignment: .leading) {
            handle(.left).frame(width: hit, height: height + 8).offset(x: x(plan.0) - hit / 2)
            handle(.right).frame(width: hit, height: height + 8).offset(x: x(plan.1) + dayWidth - hit / 2)
        }
    }

    private func handle(_ side: Side) -> some View {
        Color.clear
            .contentShape(Rectangle())
            .gesture(DragGesture(minimumDistance: 3)
                .onChanged { value in drag = (side, Int((value.translation.width / dayWidth).rounded())) }
                .onEnded { value in
                    let moved = Int((value.translation.width / dayWidth).rounded())
                    drag = nil
                    if moved != 0 { shift(side, moved) }
                })
            #if os(macOS)
            .pointerStyle(.frameResize(position: side == .left ? .leading : .trailing))
            #endif
            .accessibilityHidden(true)
    }

    /// Moves the plan's left or right end by some days: whichever of `start` and `target` it is.
    private func shift(_ side: Side, _ days: Int) {
        guard let id = row.item?.id else { return }
        let from = side == .left ? bar.planStart : (bar.planEnd ?? bar.planStart)
        let end = side == .left ? bar.leftEnd : bar.rightEnd
        replan(id, end, GanttDay.adding(days, to: from))
    }

    /// The day an end is being dragged to, above it.
    private func dayChip(_ drag: (side: Side, days: Int)) -> some View {
        let day = drag.side == .left
            ? GanttDay.adding(drag.days, to: bar.planStart) : GanttDay.adding(drag.days, to: bar.planEnd ?? bar.planStart)
        return Text(GanttDay.short(day))
            .font(.caption2.weight(.semibold))
            .padding(.horizontal, 6).padding(.vertical, 3)
            .background(.regularMaterial, in: RoundedRectangle(cornerRadius: Radius.chip))
            .fixedSize()
            .offset(x: x(day) + (drag.side == .right ? dayWidth : 0) - 30, y: -24)
    }
}

// MARK: - what's pinned to the screen

/// The day stripes, weekends, sprint bands, B's lanes and the lines for needs, drawn for the part of
/// the chart on screen. Animatable, so a zoom eases rather than jumps.
struct GanttGrid: View, Animatable {
    let layout: GanttLayout
    let scroll: GanttScroll
    var dayWidth: CGFloat
    let scope: GanttScope
    @Environment(AppModel.self) private var model

    var animatableData: CGFloat {
        get { dayWidth }
        set { dayWidth = newValue }
    }

    var body: some View {
        let rows = GanttPin.rows(layout, scroll.seen)
        let cover = scroll.seen.cover(layout.viewport)
        let frame = CGRect(x: cover.minX, y: rows.minY, width: max(cover.maxX - cover.minX, 1), height: rows.height)
        let lanesFrom = rows.minX - frame.minX
        let sprints = model.projects.sprints
        let start = layout.range.lowerBound
        let nameWidth = layout.nameWidth
        let placed = layout.placed
        let dw = dayWidth
        Canvas { context, size in
            func x(_ d: Date) -> CGFloat { nameWidth + CGFloat(GanttDay.between(start, d)) * dw - frame.minX }
            // the days: weekends shaded, a line between days once they're wide enough, each Monday stronger
            let first = max(0, Int(((frame.minX - nameWidth) / dw).rounded(.down)))
            let count = Int((size.width / dw).rounded(.up)) + 2
            for i in first..<(first + count) {
                let day = GanttDay.adding(i, to: start)
                let left = nameWidth + CGFloat(i) * dw - frame.minX
                let weekday = GanttDay.calendar.component(.weekday, from: day)
                if dw >= 4, weekday == 1 || weekday == 7 {
                    context.fill(Path(CGRect(x: left, y: 0, width: dw, height: size.height)), with: .color(.primary.opacity(0.035)))
                }
                if weekday == 2 || dw >= 14 {
                    context.fill(Path(CGRect(x: left, y: 0, width: 0.5, height: size.height)),
                                 with: .color(.primary.opacity(weekday == 2 ? 0.09 : 0.04)))
                }
            }
            // sprints: a light band across their days
            for s in sprints {
                guard let a = GanttDay.day(s.start), let b = GanttDay.day(s.finish) else { continue }
                let rect = CGRect(x: x(a), y: 0, width: x(GanttDay.adding(1, to: b)) - x(a), height: size.height)
                context.fill(Path(rect), with: .color(Tone.working.opacity(0.035)))
            }
            // B: each project's lane, a soft box behind its rows
            if scope == .roadmap {
                var lanes: [String: (CGFloat, CGFloat)] = [:]
                for p in placed where p.row.kind != .initiative {
                    guard let lane = p.row.lane else { continue }
                    let top = p.y - frame.minY, bottom = p.y + p.row.height - frame.minY
                    lanes[lane] = lanes[lane].map { (min($0.0, top), max($0.1, bottom)) } ?? (top, bottom)
                }
                for (_, span) in lanes {
                    let rect = CGRect(x: lanesFrom + 6, y: span.0 - 3, width: size.width - lanesFrom - 12, height: span.1 - span.0 + 6)
                    context.fill(Path(roundedRect: rect, cornerRadius: Radius.card), with: .color(.primary.opacity(0.03)))
                    context.stroke(Path(roundedRect: rect, cornerRadius: Radius.card), with: .color(.primary.opacity(0.07)), lineWidth: 1)
                }
            }
            // needs: a line from what's needed's end to the start of what needs it
            if scope != .roadmap {
                var at: [String: (row: GanttLayout.Placed, bar: GanttBar)] = [:]
                for p in placed { if let bar = p.row.bar { at[p.row.id] = (p, bar) } }
                for p in placed {
                    guard let bar = p.row.bar else { continue }
                    for need in p.row.needs {
                        guard let from = at[need] else { continue }
                        // from where what's needed ends as drawn (done: when it closed) to where this one begins
                        let needed = from.bar.tone == .done ? (from.bar.finished ?? from.bar.planEnd) : from.bar.planEnd
                        let end = GanttDay.adding(1, to: needed ?? from.bar.lastDay(today: layout.today))
                        let begins = bar.tone == .done && p.row.kind == .task ? (bar.started ?? bar.firstDay) : bar.firstDay
                        let a = CGPoint(x: x(end), y: from.row.y + from.row.row.height / 2 - frame.minY)
                        let b = CGPoint(x: x(begins), y: p.y + p.row.height / 2 - frame.minY)
                        var path = Path()
                        path.move(to: a)
                        let bend = max(12, abs(b.x - a.x) / 2)
                        path.addCurve(to: b, control1: CGPoint(x: a.x + bend, y: a.y), control2: CGPoint(x: b.x - bend, y: b.y))
                        context.stroke(path, with: .color(.secondary.opacity(0.7)), style: StrokeStyle(lineWidth: 1, dash: [3, 3]))
                    }
                }
            }
        }
        .frame(width: frame.width, height: frame.height)
        .offset(x: frame.minX, y: frame.minY)
    }
}

/// Epics' and projects' names inside their bars, kept at the screen's left edge while the bar runs
/// off it, so a long epic still says what it is.
struct GanttTitles: View {
    let layout: GanttLayout
    let scroll: GanttScroll

    var body: some View {
        let frame = GanttPin.rows(layout, scroll.seen)
        ZStack(alignment: .topLeading) {
            ForEach(layout.placed) { p in
                if p.row.kind == .epic || p.row.kind == .project, let bar = p.row.bar,
                   p.y + p.row.height >= frame.minY, p.y <= frame.maxY {
                    let start = layout.x(bar.planStart)
                    let end = layout.x(GanttDay.adding(1, to: bar.planEnd ?? bar.planStart))
                    let left = max(start, frame.minX) + 7
                    if end - start >= 90, end - left >= 40 {
                        HStack(spacing: 5) {
                            if let ref = p.row.ref { Text(ref).foregroundStyle(.secondary).monospacedDigit() }
                            Text(p.row.title).foregroundStyle(.primary)
                        }
                        .font(.caption.weight(.semibold))
                        .lineLimit(1)
                        .frame(width: end - left - 4, height: GanttBarView.height(p.row), alignment: .leading)
                        .clipped()
                        .offset(x: left, y: p.y + (p.row.height - GanttBarView.height(p.row)) / 2)
                    }
                }
            }
        }
        .frame(width: layout.contentSize.width, height: layout.contentSize.height, alignment: .topLeading)
    }
}

/// Today's line and the milestones' lines, over the bars.
struct GanttMarks: View {
    let layout: GanttLayout
    let scroll: GanttScroll
    @Environment(AppModel.self) private var model

    var body: some View {
        let frame = GanttPin.rows(layout, scroll.seen)
        ZStack(alignment: .topLeading) {
            ForEach(milestones, id: \.0) { _, day in
                Path { p in p.move(to: .zero); p.addLine(to: CGPoint(x: 0, y: frame.height)) }
                    .stroke(Tone.warm.opacity(0.8), style: StrokeStyle(lineWidth: 1.2, dash: [4, 3]))
                    .frame(width: 1, height: frame.height)
                    .offset(x: layout.x(GanttDay.adding(1, to: day)))
            }
            Rectangle().fill(Tone.working)
                .frame(width: 1.5, height: frame.height)
                .offset(x: layout.x(layout.today) + layout.dayWidth / 2 - 0.75)
        }
        .frame(width: layout.contentSize.width, height: frame.height, alignment: .topLeading)
        .offset(y: frame.minY)
    }

    private var milestones: [(String, Date)] {
        model.projects.milestones.compactMap { m in
            guard let day = GanttDay.day(m.target ?? m.deadline) else { return nil }
            return (m.id, day)
        }
    }
}

/// Where the pinned layers sit: the rows' part of the screen, in the content's coordinates.
enum GanttPin {
    static func rows(_ layout: GanttLayout, _ seen: GanttScroll.Seen) -> CGRect {
        let screen = seen.screen(layout.viewport)
        return CGRect(x: screen.minX + layout.nameWidth, y: screen.minY + GanttChart.header,
                      width: max(screen.width - layout.nameWidth, 1), height: max(screen.height - GanttChart.header, 1))
    }
}

/// The axis along the top: days, or Mondays, or months as the zoom allows, then the sprints and the
/// milestones. Pinned to the top as the rows scroll under it.
struct GanttAxis: View, Animatable {
    let layout: GanttLayout
    let scroll: GanttScroll
    var dayWidth: CGFloat
    @Environment(AppModel.self) private var model

    var animatableData: CGFloat {
        get { dayWidth }
        set { dayWidth = newValue }
    }

    var body: some View {
        let screen = scroll.seen.screen(layout.viewport)
        let cover = scroll.seen.cover(layout.viewport)
        let origin = screen.origin
        let size = screen.size
        let width = max(size.width - layout.nameWidth, 1)
        let left = origin.x + layout.nameWidth
        let start = layout.range.lowerBound
        let today = layout.today
        let dw = dayWidth
        let nameWidth = layout.nameWidth
        let sprints = model.projects.sprints
        let milestones = model.projects.milestones
        ZStack(alignment: .topLeading) {
            Rectangle().fill(GanttChart.sticky)
                .overlay(alignment: .bottom) { Divider() }
                .frame(width: cover.width, height: GanttChart.header)
                .offset(x: cover.minX)
            Canvas { context, canvas in
                func x(_ d: Date) -> CGFloat { nameWidth + CGFloat(GanttDay.between(start, d)) * dw - left }
                let first = max(0, Int(((left - nameWidth) / dw).rounded(.down)) - 1)
                let count = Int((canvas.width / dw).rounded(.up)) + 3
                var labelEnd = -CGFloat.infinity             // where the last Monday's label ended
                for i in first..<(first + count) {
                    let day = GanttDay.adding(i, to: start)
                    let c = GanttDay.calendar.dateComponents([.weekday, .day], from: day)
                    let mid = x(day) + dw / 2
                    let isToday = day == today
                    let colour: Color = isToday ? Tone.working : .secondary
                    if dw >= 18 {
                        context.draw(Text(day.formatted(.dateTime.weekday(.narrow))).font(.system(size: 9, weight: .medium)).foregroundStyle(colour),
                                     at: CGPoint(x: mid, y: 9))
                        context.draw(Text("\(c.day ?? 0)").font(.caption.weight(isToday ? .bold : .regular)).monospacedDigit().foregroundStyle(isToday ? Tone.working : .primary),
                                     at: CGPoint(x: mid, y: 22))
                    } else if dw >= 3.2, c.weekday == 2 {
                        // a month's first Monday says its month; a day's number gives way to it, and to the label before
                        // it, where they'd touch (zoomed out, "5 Oct" ran into "12": "5 Oct12")
                        let opens = (c.day ?? 0) <= 7
                        let label = context.resolve(Text(opens ? day.formatted(.dateTime.day().month(.abbreviated)) : "\(c.day ?? 0)")
                            .font(.caption).monospacedDigit().foregroundStyle(.secondary))
                        let at = x(day) + 3, width = label.measure(in: canvas).width
                        let next = GanttDay.adding(7, to: day)
                        let nextOpens = GanttDay.calendar.component(.day, from: next) <= 7
                        if opens || (at >= labelEnd + 4 && (!nextOpens || at + width + 4 <= x(next) + 3)) {
                            context.draw(label, at: CGPoint(x: at, y: 16), anchor: .leading)
                            labelEnd = at + width
                        }
                    } else if dw < 3.2, c.day == 1 {
                        let month = GanttDay.calendar.component(.month, from: day) == 1
                            ? day.formatted(.dateTime.month(.abbreviated).year()) : day.formatted(.dateTime.month(.abbreviated))
                        context.draw(Text(month).font(.caption).foregroundStyle(.secondary),
                                     at: CGPoint(x: x(day) + 3, y: 16), anchor: .leading)
                    }
                }
                // milestones: a diamond on their day, with their title, placed first so a sprint's
                // name gives way to them rather than being written over
                var marks: [(at: CGPoint, title: GraphicsContext.ResolvedText)] = []
                var taken: [CGRect] = []
                for m in milestones {
                    guard let day = GanttDay.day(m.target ?? m.deadline) else { continue }
                    let at = CGPoint(x: x(GanttDay.adding(1, to: day)), y: 41)
                    let title = context.resolve(Text("\(m.title) · \(day.formatted(.dateTime.day().month(.abbreviated)))")
                        .font(.caption2.weight(.semibold)).foregroundStyle(Tone.warm))
                    marks.append((at, title))
                    taken.append(CGRect(x: at.x - 7, y: at.y - 8, width: title.measure(in: canvas).width + 17, height: 16))
                }
                // sprints: a band under the days, with their names where there's room
                for s in sprints {
                    guard let a = GanttDay.day(s.start), let b = GanttDay.day(s.finish) else { continue }
                    let rect = CGRect(x: x(a) + 1, y: 33, width: x(GanttDay.adding(1, to: b)) - x(a) - 2, height: 16)
                    guard rect.maxX > 0, rect.minX < canvas.width else { continue }
                    let shape = Path(roundedRect: rect, cornerRadius: Radius.chip / 2)
                    context.fill(shape, with: .color(Tone.working.opacity(0.08)))
                    context.stroke(shape, with: .color(Tone.working.opacity(0.25)), lineWidth: 0.8)
                    let range = "\(a.formatted(.dateTime.day()))–\(b.formatted(.dateTime.day().month(.abbreviated)))"
                    let start = CGPoint(x: max(rect.minX, 0) + 6, y: rect.midY)
                    for words in rect.width >= 130 ? ["\(s.name) · \(range)", s.name] : [s.name] {
                        let name = context.resolve(Text(words).font(.caption2.weight(.medium)).italic().foregroundStyle(Tone.working))
                        let w = name.measure(in: canvas).width
                        let spot = CGRect(x: start.x, y: rect.minY, width: w, height: rect.height)
                        if w + 12 <= rect.width, !taken.contains(where: { $0.intersects(spot) }) {
                            context.draw(name, at: start, anchor: .leading)
                            break
                        }
                    }
                }
                for mark in marks {
                    let at = mark.at
                    var diamond = Path()
                    diamond.move(to: CGPoint(x: at.x, y: at.y - 5)); diamond.addLine(to: CGPoint(x: at.x + 5, y: at.y))
                    diamond.addLine(to: CGPoint(x: at.x, y: at.y + 5)); diamond.addLine(to: CGPoint(x: at.x - 5, y: at.y)); diamond.closeSubpath()
                    context.fill(diamond, with: .color(Tone.warm))
                    context.draw(mark.title, at: CGPoint(x: at.x + 8, y: at.y), anchor: .leading)
                }
            }
            .frame(width: width, height: GanttChart.header)
            .clipped()
            .offset(x: left)
        }
        .frame(width: layout.contentSize.width, height: GanttChart.header, alignment: .topLeading)
        .offset(y: origin.y)
        .zIndex(5)
    }
}

/// The names column (iPad, Mac): each row's state, ref, name and owner, pinned to the left as the
/// chart scrolls sideways. A tap opens it.
struct GanttNames: View {
    let layout: GanttLayout
    let scroll: GanttScroll
    let open: (String) -> Void

    var body: some View {
        let screen = scroll.seen.screen(layout.viewport)
        let origin = screen.origin
        let size = screen.size
        ZStack(alignment: .topLeading) {
            Rectangle().fill(GanttChart.sticky)
                .overlay(alignment: .trailing) { Rectangle().fill(.separator).frame(width: 1) }
                .frame(width: layout.nameWidth, height: size.height)
                .offset(y: origin.y)
            ForEach(layout.placed) { p in
                GanttNameRow(row: p.row, open: open)
                    .frame(width: layout.nameWidth, height: p.row.height)
                    .offset(y: p.y)
                    .transition(.opacity)
            }
        }
        .frame(width: layout.nameWidth, height: layout.contentSize.height, alignment: .topLeading)
        .offset(x: origin.x)
    }
}

struct GanttNameRow: View {
    @Environment(AppModel.self) private var model
    let row: GanttRow
    let open: (String) -> Void

    var body: some View {
        switch row.kind {
        case .initiative:
            Text(row.title.uppercased())
                .font(.caption.weight(.semibold)).foregroundStyle(.secondary).tracking(0.6)
                .lineLimit(1)
                .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .bottomLeading)
                .padding(.horizontal, Space.m).padding(.bottom, 4)
                .accessibilityAddTraits(.isHeader)
        case .project:
            Button { if let key = row.lane { open("project:\(key)") } } label: {
                HStack(spacing: Space.s) {
                    ProjectKey(key: row.ref ?? "?", size: 22)
                    Text(row.title).font(.subheadline.weight(.semibold)).lineLimit(1)
                    Spacer(minLength: 0)
                }
                .padding(.horizontal, Space.m)
                .frame(maxHeight: .infinity)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityIdentifier("gantt-lane-\(row.ref ?? row.id)")
        case .epic, .task:
            Button { if let id = row.item?.id { open(id) } } label: {
                HStack(spacing: 6) {
                    if let item = row.item, let column = ProjectColumn(rawValue: item.category) { ColumnDot(column: column, size: 10) }
                    if let ref = row.ref {
                        Text(ref).font(.caption.weight(.medium)).monospacedDigit().foregroundStyle(.secondary)
                    }
                    Text(row.title).font(row.kind == .epic ? .subheadline.weight(.semibold) : .subheadline)
                        .lineLimit(1)
                    Spacer(minLength: 4)
                    if let owner = row.item?.owner {
                        Avatar(member: model.members.first { $0.handle == owner }, size: 18)
                    }
                }
                .padding(.leading, row.kind == .task ? Space.m + 14 : Space.m)
                .padding(.trailing, Space.s)
                .frame(maxHeight: .infinity)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            #if os(macOS)
            .clickable()
            #endif
            .accessibilityIdentifier("gantt-row-\(row.ref ?? row.id)")
        }
    }
}

/// The words a bar or a row says about where it stands ("2 days late", "due Wed", "done Mon").
enum GanttWords {
    enum Tone { case late, today, done, quiet }

    static func status(_ bar: GanttBar, today: Date) -> (String, Tone) {
        if bar.tone == .done, let done = bar.finished {
            return ("done \(when(done, today: today))", .done)
        }
        guard let due = bar.due else { return ("no date", .quiet) }
        let left = GanttDay.between(today, due)
        if left < 0 { return ("\(-left) day\(left == -1 ? "" : "s") late", .late) }
        if left == 0 { return ("due today", .today) }
        return ("due \(when(due, today: today))", .quiet)
    }

    /// "Mon" within a week either side, else "Fri 16 Oct"
    static func when(_ day: Date, today: Date) -> String {
        abs(GanttDay.between(today, day)) < 7
            ? day.formatted(.dateTime.weekday(.abbreviated))
            : day.formatted(.dateTime.weekday(.abbreviated).day().month(.abbreviated))
    }

    static func label(_ row: GanttRow, bar: GanttBar, today: Date) -> String {
        let (words, _) = status(bar, today: today)
        return [row.ref, row.title, words].compactMap { $0 }.joined(separator: ", ")
    }
}
