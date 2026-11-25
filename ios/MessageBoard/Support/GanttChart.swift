import SwiftUI

// A, a project's Timeline, and B, the Roadmap, as one chart (MB-81; design [2501]; James [2513]), made
// clean, quiet and fast in MB-533 (James, channel 2141 [15129]):
// - one label per row, in the names column; only when that column is narrow (just the refs) does a bar carry
//   its title, inside it, and only when the whole title fits;
// - one bar language (GanttMark, drawn by GanttInk);
// - the header has dates on the zoom's own unit only, the milestones as diamonds in one lane whose names
//   never overlap (one that would is left out, and shows on hover, a tap, or with its row picked), and the
//   sprints as faint bands there;
// - only today's line runs down the chart, over a faint grid at the zoom's unit; what a row needs, and
//   what needs it, show only while it's hovered or picked;
// - it opens fitted to the work, with today in view; Week, Month, Quarter and Roadmap are the stops.
// Zooming out past Quarter turns the Timeline into the Roadmap: projects, each one bar until it's opened
// onto its epics (the one you came from, open). Zooming back in returns to the project you came from.
// Pinch on the iPad and the Mac's trackpad, ⌘− and ⌘+ on the Mac, or the zoom picker. Drag a bar's end to
// replan, with Undo.
//
// Fast: the chart is one scroll view both ways, but only what's on screen is in it. The grid, the bars and
// the lines are drawn in one Canvas pinned to the screen; the rows on screen get their names and a clear
// target per bar (taps, the pointer, drags, VoiceOver), nothing more. The chart's own body never reads
// where it's scrolled to, so a scroll redraws only what's pinned. Shared with the Mac.

struct GanttChart: View {
    @Environment(AppModel.self) private var model
    @Binding var scope: GanttScope
    /// the days across the chart: its zoom
    @Binding var days: Double
    /// where zooming back in from the Roadmap goes (the project you came from)
    let home: String?
    /// titles in the names column (iPad, Mac); else only the refs (a sideways iPhone), as on any narrow chart
    var names: Bool = true
    /// zooming out past Quarter opens the Roadmap (not on the iPhone)
    var allowsRoadmap: Bool = true
    /// why its bars can't be replanned now (an archived project, MB-537); nil: they can
    var readOnly: String? = nil
    let open: (String) -> Void
    let failed: (String) -> Void

    @State private var scroll = GanttScroll()
    @State private var focus = GanttFocus()
    @State private var position = ScrollPosition(point: .zero)
    @State private var pinchFrom: Double?
    /// the day (from the range's start) a pinch holds still, fixed when it begins
    @State private var pinchDay: Double?
    /// where in the chart's width a zoom holds still (0…1; the middle unless pinched)
    @State private var anchor: CGFloat = 0.5
    @State private var placed = false
    /// the first look's zoom, fitted to the work, being set: not a zoom to follow
    @State private var fitting = false
    /// the Roadmap's projects opened onto their epics
    @State private var unfolded: Set<String> = []
    /// the Timeline's Not scheduled list, open
    @State private var unscheduled = false
    /// a scope the zoom already scrolled for (so the scope's own change doesn't scroll again)
    @State private var scrolledFor: GanttScope?
    /// the rows and the range, kept from one zoom step to the next
    @State private var memo = GanttMemo()

    private var projects: ProjectsModel { model.projects }

    /// a milestone's, a sprint's or a label's rows only (MB-660: a link to it opened the board); none on the Roadmap
    private var filter: ProjectFilter? { scope.project.flatMap { ProjectFilter.asked[$0] } }

    /// The names column: 28% of a wide chart (up to 300 points), narrower as the chart narrows, and just
    /// the refs on a narrow one (a sideways iPhone, the iPad beside another app).
    private func nameWidth(_ width: CGFloat) -> CGFloat {
        guard names, width >= 560 else { return Self.refsWidth }
        if width >= 1000 { return min(300, (width * 0.28).rounded()) }
        return width >= 760 ? 220 : 170
    }
    static let refsWidth: CGFloat = 84
    static let header: CGFloat = 48
    /// Behind the names column and the axis: nothing scrolls under them, so on the Mac they're the pane's
    /// sky itself, where a bar drew flat grey (MB-178); the iPhone and iPad keep their translucent bar.
    #if os(macOS)
    static let sticky = AnyShapeStyle(Color.clear)
    #else
    static let sticky = AnyShapeStyle(.bar)
    #endif

    var body: some View {
        GeometryReader { geo in
            let today = GanttDay.today
            let kept = memo.take(made(today: today)) { (rows(today: today), range(today: today)) }
            let layout = GanttLayout(rows: kept.rows, range: kept.range, days: days,
                                     viewport: geo.size, nameWidth: nameWidth(geo.size.width), today: today)
            ScrollView([.horizontal, .vertical]) {
                GanttContent(layout: layout, scroll: scroll, focus: focus, milestones: milestones,
                             sprints: sprints, project: scope.project, open: openRow, toggle: toggle, show: show, replan: replan)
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

    /// What the rows and the range are made of, as one number: the scope, what's folded or open, today, and
    /// every loaded item's fields the chart reads (summed, so their order doesn't matter).
    private func made(today: Date) -> Int {
        var h = Hasher()
        h.combine(scope)
        h.combine(filter)
        h.combine(unscheduled)
        h.combine(unfolded.sorted())
        h.combine(today)
        h.combine(projects.items.values.reduce(0) { $0 &+ GanttMemo.made($1) })
        h.combine(projects.projects.map(GanttMemo.made))
        h.combine(projects.initiatives.map(GanttMemo.made))
        h.combine(projects.boards.reduce(0) { sum, board in
            var b = Hasher()
            b.combine(board.key)
            b.combine(board.value)
            return sum &+ b.finalize()
        })
        h.combine(projects.milestones)
        h.combine(projects.sprints)
        return h.finalize()
    }

    private func rows(today: Date) -> [GanttRow] {
        switch scope {
        case .project(let key): GanttRows.timeline(key, in: projects, today: today, unscheduled: unscheduled, filter: filter)
        case .roadmap: GanttRows.roadmap(projects, unfolded: unfolded, today: today)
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

    /// The milestones the header marks: this project's, or every project's on the Roadmap.
    private var milestones: [GanttMilestone] {
        projects.milestones.compactMap { m in
            guard let day = GanttDay.day(m.target ?? m.deadline) else { return nil }
            if let key = scope.project, m.project != key { return nil }
            return GanttMilestone(id: m.id, title: m.title, day: day, project: m.project)
        }
        .sorted { $0.day < $1.day }
    }

    /// The sprints the header bands: the project's team's, or those its tasks are in. None on the Roadmap,
    /// where a week is a sliver.
    private var sprints: [BoardV1.Sprint] {
        guard let key = scope.project else { return [] }
        let team = projects.projects.first { $0.ref == key }?.team
        let named = Set((projects.boards[key] ?? []).compactMap { projects.items[$0]?.sprintName })
        return projects.sprints.filter { s in (team != nil && s.team == team) || (team == nil && named.contains(s.name)) }
    }

    // MARK: rows tapped

    /// A row or its bar tapped: it's picked out (what it needs shows, and its milestone's name), and its card
    /// opens; a project's name on the Roadmap zooms into it.
    private func openRow(_ row: GanttRow) {
        focus.picked = row.id
        if row.kind == .project, let key = row.lane {
            open("project:\(key)")
        } else if let id = row.item?.id {
            open(id)
        }
    }

    /// A milestone or a sprint opened from the header (MB-660): its project shows only what's in it, as a link to it
    /// opens the board; from the Roadmap, zoomed into that project.
    private func show(_ key: String, _ filter: ProjectFilter?) {
        focus.milestone = nil
        withAnimation(.snappy(duration: 0.25)) { ProjectFilter.asked[key] = filter }
        if scope == .roadmap { open("project:\(key)") }
    }

    /// A project opened onto its epics or folded (the Roadmap), or the Not scheduled list opened or closed.
    private func toggle(_ row: GanttRow) {
        withAnimation(.snappy(duration: 0.25)) {
            if row.kind == .unscheduled {
                unscheduled.toggle()
            } else if let key = row.lane {
                if unfolded.contains(key) { unfolded.remove(key) } else { unfolded.insert(key) }
            }
        }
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
    /// middle, where it was; past Quarter open the Roadmap (with the project you were in opened), and back.
    private func rezoom(from old: Double, to new: Double, layout: GanttLayout) {
        if fitting { return }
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
            if next == .roadmap, let key = scope.project { unfolded.insert(key) }
            scrolledFor = next
            position.scrollTo(point: CGPoint(x: x, y: top(of: next, from: scope, layout: layout)))
            withAnimation(.smooth(duration: 0.45)) { scope = next }
        } else {
            position.scrollTo(point: CGPoint(x: x, y: seen.offset.y))
        }
    }

    /// The scope changed some other way (a project tapped in the Roadmap): its top.
    private func rescope(from old: GanttScope, to new: GanttScope, layout: GanttLayout) {
        focus.picked = nil
        focus.milestone = nil
        if scrolledFor == new { scrolledFor = nil; return }
        position.scrollTo(point: CGPoint(x: scroll.seen.offset.x, y: top(of: new, from: old, layout: layout)))
    }

    /// Where a scope opens: the Roadmap on the project you were in, a project at its top.
    private func top(of new: GanttScope, from old: GanttScope, layout: GanttLayout) -> CGFloat {
        guard case .project(let key) = old, new == .roadmap else { return 0 }
        let rows = GanttLayout.place(GanttRows.roadmap(projects, unfolded: unfolded.union([key]), today: layout.today))
        guard let lane = rows.firstIndex(where: { $0.row.kind == .project && $0.row.lane == key }) else { return 0 }
        let heading = rows[..<lane].last { $0.row.kind == .initiative } ?? rows[lane]   // with its initiative's name
        return max(0, heading.y - Self.header - 6)
    }

    /// The project whose rows are in the middle of the screen (zooming in from the Roadmap opened on its own).
    private func lane(at layout: GanttLayout, seen: GanttScroll.Seen) -> String? {
        let middle = seen.screen(layout.viewport).midY
        return layout.placed.last { $0.y <= middle && $0.row.lane != nil }?.row.lane
    }

    /// First look: fitted to the work (the rows' marks, and today), its first day at the left. Asked again a
    /// moment later if the scroll view didn't have its content yet the first time.
    private func place(_ layout: GanttLayout) {
        guard !placed else { return }
        placed = true
        let fit = layout.fit
        let want = GanttZoom.fitted(fit, roadmap: scope == .roadmap)
        fitting = true
        days = want
        Task { @MainActor in
            for wait in [0, 150, 500] {
                try? await Task.sleep(for: .milliseconds(wait))
                let seen = scroll.seen
                let chart = max(seen.screen(layout.viewport).width - layout.nameWidth, 1)
                let dayWidth = max(layout.viewport.width - layout.nameWidth, 160) / want
                let x = max(0, CGFloat(GanttDay.between(layout.range.lowerBound, fit.lowerBound)) * dayWidth
                               - chart * 0.02 - seen.insets.leading)
                if wait > 0, abs(seen.offset.x - x) < 2 { break }
                position.scrollTo(point: CGPoint(x: x, y: seen.offset.y))
            }
            fitting = false
        }
    }

    // MARK: replanning

    private func replan(_ id: String, _ end: ShownReplan.End, _ day: Date) {
        if let readOnly { return failed(readOnly) }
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

/// The rows and the days they can scroll across, kept from one zoom step to the next and made again only when
/// what they're made of changes: a pinch changes the zoom many times a second, and the rows stay the same.
final class GanttMemo {
    private var key: Int?
    private var kept: (rows: [GanttRow], range: ClosedRange<Date>)?

    func take(_ key: Int, make: () -> ([GanttRow], ClosedRange<Date>)) -> (rows: [GanttRow], range: ClosedRange<Date>) {
        if key == self.key, let kept { return kept }
        let made = make()
        self.key = key
        kept = (made.0, made.1)
        return (made.0, made.1)
    }

    /// An item's fields the chart reads, as one number.
    static func made(_ it: BoardV1.Item) -> Int {
        var h = Hasher()
        h.combine(it.id)
        h.combine(it.revision)
        h.combine(it.level)
        h.combine(it.category)
        h.combine(it.state)
        h.combine(it.title)
        h.combine(it.rank)
        h.combine(it.parentRef)
        h.combine(it.start)
        h.combine(it.target)
        h.combine(it.deadline)
        h.combine(it.startedAt)
        h.combine(it.closedAt)
        h.combine(it.createdAt)
        h.combine(it.needRefs)
        h.combine(it.milestoneRef)
        h.combine(it.ownerRef)
        h.combine(it.sprintRef)
        h.combine(it.team)
        h.combine(it.progress)
        return h.finalize()
    }
}

/// Where the scroll view is, read by the pinned layers only (so a scroll doesn't rebuild the rows).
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
        /// axis's backing.
        func cover(_ viewport: CGSize) -> CGRect {
            let screen = screen(viewport)
            guard visible.width > 0 else { return screen }
            let left = min(screen.minX, max(0, visible.minX))
            return CGRect(x: left, y: screen.minY, width: screen.maxX - left, height: screen.height)
        }
    }

    var seen = Seen()
}

/// What's picked out, read only by what's drawn over the rows: the row under the pointer (the Mac), the one
/// tapped last, a bar's end being dragged, and the milestone whose name is showing.
@Observable
final class GanttFocus {
    struct Drag: Equatable {
        let row: String
        let side: GanttSide
        let days: Int
    }

    var hovered: String?
    var picked: String?
    var drag: Drag?
    var milestone: String?

    /// the row whose needs show: the one under the pointer, else the one tapped last
    var row: String? { hovered ?? picked }
}

/// A milestone as the header marks it.
struct GanttMilestone: Identifiable, Equatable {
    let id: String
    let title: String
    let day: Date
    /// its project's key: where its link opens (MB-660)
    var project: String = ""

    /// Its name in full, then shorter (before its brackets, then before its first " · "), for the room there is.
    var names: [String] {
        var all = [title]
        if let cut = title.range(of: " (") { all.append(String(title[..<cut.lowerBound])) }
        if let cut = title.range(of: " · ") { all.append(String(title[..<cut.lowerBound])) }
        return all
    }
}

/// Rows placed down the chart, and days across it.
struct GanttLayout {
    struct Placed: Identifiable {
        let row: GanttRow
        let y: CGFloat
        var id: String { row.id }
        var midY: CGFloat { y + row.height / 2 }
    }

    let placed: [Placed]
    let range: ClosedRange<Date>
    let days: Double
    let viewport: CGSize
    let nameWidth: CGFloat
    let today: Date
    let dayWidth: CGFloat
    let contentSize: CGSize
    /// what the chart opens fitted to: the rows' marks, and today
    let fit: ClosedRange<Date>
    /// each row's place in `placed`, by id
    private let index: [String: Int]
    /// the rows that need each row, by id (the other way round from `needs`)
    let needing: [String: [String]]

    init(rows: [GanttRow], range: ClosedRange<Date>, days: Double, viewport: CGSize, nameWidth: CGFloat, today: Date) {
        placed = Self.place(rows)
        index = Dictionary(placed.enumerated().map { ($1.id, $0) }, uniquingKeysWith: { a, _ in a })
        var needing: [String: [String]] = [:]
        for r in rows { for n in r.needs { needing[n, default: []].append(r.id) } }
        self.needing = needing
        fit = Self.fit(rows, today: today)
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

    /// just the refs in the names column: it's narrow
    var refsOnly: Bool { nameWidth <= GanttChart.refsWidth }

    /// Where the chart first opens: the work's first day at the left, at the top.
    var opening: UnitPoint {
        let room = max(contentSize.width - viewport.width, 1)
        return UnitPoint(x: min(max((x(fit.lowerBound) - nameWidth) / room, 0), 1), y: 0)
    }

    /// A day's left edge, across the content.
    func x(_ day: Date) -> CGFloat {
        nameWidth + CGFloat(GanttDay.between(range.lowerBound, day)) * dayWidth
    }

    func row(_ id: String) -> Placed? { index[id].map { placed[$0] } }

    /// The days the rows' marks cover, and today: what the chart opens fitted to.
    static func fit(_ rows: [GanttRow], today: Date) -> ClosedRange<Date> {
        var a = today, b = today
        for r in rows {
            guard let span = r.mark?.span else { continue }
            a = min(a, span.lowerBound)
            b = max(b, span.upperBound)
        }
        return a...b
    }

    /// The rows that reach between two heights down the content (they're in order, so it's a search).
    func rows(from top: CGFloat, to bottom: CGFloat) -> ArraySlice<Placed> {
        var lo = 0, hi = placed.count
        while lo < hi {
            let mid = (lo + hi) / 2
            if placed[mid].y + placed[mid].row.height < top { lo = mid + 1 } else { hi = mid }
        }
        var end = lo
        while end < placed.count, placed[end].y <= bottom { end += 1 }
        return placed[lo..<end]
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

/// The zoom's unit: the days, the weeks or the months the header names and the grid marks.
enum GanttUnit {
    case day, week, month

    static func of(days: Double, dayWidth: CGFloat) -> GanttUnit {
        if days <= 21, dayWidth >= 24 { return .day }
        return days <= GanttZoom.roadmapFrom && dayWidth >= 5 ? .week : .month
    }

    /// Where each unit begins, from one day to another.
    func starts(from first: Date, to last: Date) -> [Date] {
        let cal = GanttDay.calendar
        var day: Date
        switch self {
        case .day: day = first
        case .week: day = GanttDay.week(of: first)
        case .month: day = cal.dateInterval(of: .month, for: first)?.start ?? first
        }
        var all: [Date] = []
        while day <= last, all.count < 400 {
            if day >= first { all.append(day) }
            switch self {
            case .day: day = GanttDay.adding(1, to: day)
            case .week: day = GanttDay.adding(7, to: day)
            case .month: day = cal.date(byAdding: .month, value: 1, to: day) ?? GanttDay.adding(31, to: day)
            }
        }
        return all
    }
}

// MARK: - what the scroll view holds

/// The content: as big as the range, but only what's on screen is in it, pinned there.
struct GanttContent: View {
    let layout: GanttLayout
    let scroll: GanttScroll
    let focus: GanttFocus
    let milestones: [GanttMilestone]
    let sprints: [BoardV1.Sprint]
    /// the project the sprints are this one's (nil: the Roadmap)
    let project: String?
    let open: (GanttRow) -> Void
    let toggle: (GanttRow) -> Void
    /// a milestone or a sprint opened: its project's board shows only what's in it
    let show: (String, ProjectFilter?) -> Void
    let replan: (String, ShownReplan.End, Date) -> Void

    var body: some View {
        let seen = scroll.seen
        let area = GanttPin.rows(layout, seen)
        let rows = layout.rows(from: area.minY - 40, to: area.maxY + 40)
        ZStack(alignment: .topLeading) {
            GanttCanvas(layout: layout, rows: rows, area: area, focus: focus, dayWidth: layout.dayWidth)
                .frame(width: area.width, height: area.height)
                .offset(x: area.minX, y: area.minY)
                .allowsHitTesting(false)
            ForEach(rows) { p in
                if let mark = p.row.mark {
                    GanttTarget(placed: p, mark: mark, layout: layout, area: area, focus: focus, open: open, replan: replan)
                }
            }
            GanttNames(layout: layout, rows: rows, screen: seen.screen(layout.viewport), focus: focus, open: open, toggle: toggle)
            GanttAxis(layout: layout, seen: seen, dayWidth: layout.dayWidth, milestones: milestones, sprints: sprints, focus: focus,
                      project: project, show: show)
        }
        .frame(width: layout.contentSize.width, height: layout.contentSize.height, alignment: .topLeading)
    }
}

// MARK: - drawing

/// The rows on screen drawn in one go: the grid, the row picked out, today's line, the bars, the lines for
/// what the picked or hovered row needs, and the day a dragged end is going to. Animatable, so a zoom eases.
struct GanttCanvas: View, Animatable {
    let layout: GanttLayout
    let rows: ArraySlice<GanttLayout.Placed>
    /// where it's pinned, in the content's coordinates
    let area: CGRect
    let focus: GanttFocus
    var dayWidth: CGFloat

    var animatableData: CGFloat {
        get { dayWidth }
        set { dayWidth = newValue }
    }

    var body: some View {
        let layout = self.layout, rows = self.rows, area = self.area, dw = dayWidth
        let start = layout.range.lowerBound, today = layout.today
        let unit = GanttUnit.of(days: layout.days, dayWidth: dw)
        let picked = focus.row
        let drag = focus.drag
        Canvas { context, size in
            func x(_ d: Date) -> CGFloat { layout.nameWidth + CGFloat(GanttDay.between(start, d)) * dw - area.minX }
            // the grid: a faint line where each of the zoom's units begins
            let first = GanttDay.adding(Int(((area.minX - layout.nameWidth) / dw).rounded(.down)) - 1, to: start)
            let last = GanttDay.adding(Int(((area.maxX - layout.nameWidth) / dw).rounded(.up)) + 1, to: start)
            for day in unit.starts(from: first, to: last) {
                context.fill(Path(CGRect(x: x(day).rounded() - 0.25, y: 0, width: 0.5, height: size.height)),
                             with: .color(.primary.opacity(Fill.grid)))
            }
            // the row picked out, or under the pointer
            if let picked, let p = layout.row(picked) {
                context.fill(Path(CGRect(x: 0, y: p.y - area.minY, width: size.width, height: p.row.height)),
                             with: .color(.primary.opacity(Fill.hover)))
            }
            // today: the one line down the chart
            let now = x(today) + dw / 2
            context.fill(Path(CGRect(x: now.rounded() - 0.5, y: 0, width: 1, height: size.height)), with: .color(Tone.working))
            // the bars
            for p in rows {
                guard var mark = p.row.mark else { continue }
                if let drag, drag.row == p.row.id, let bar = p.row.bar {
                    mark = bar.moved(drag.side, by: drag.days).mark(today: today, share: mark.share)
                }
                GanttInk.draw(mark, kind: p.row.kind, y: p.midY - area.minY, x: x, title: layout.refsOnly ? p.row.title : nil,
                              visible: 0...size.width, in: context)
            }
            // what the picked or hovered row needs (from their ends to its start), and what needs it
            if let picked, let p = layout.row(picked), p.row.mark != nil {
                var links = p.row.needs.compactMap { layout.row($0) }.map { ($0, p) }
                links += (layout.needing[picked] ?? []).compactMap { layout.row($0) }.map { (p, $0) }
                for (from, to) in links {
                    guard let a = from.row.mark, let b = to.row.mark else { continue }
                    let start = CGPoint(x: x(GanttDay.adding(1, to: a.span.upperBound)), y: from.midY - area.minY)
                    let end = CGPoint(x: x(b.span.lowerBound), y: to.midY - area.minY)
                    // between the rows, just before the row it goes into: where a line that has to come back runs
                    let lane = to.y - area.minY + (to.y > from.y ? 0 : to.row.height)
                    context.stroke(GanttInk.link(from: start, to: end, lane: lane), with: .color(Tone.working),
                                   style: StrokeStyle(lineWidth: 1.25, lineCap: .round, lineJoin: .round))
                    context.fill(Path(ellipseIn: CGRect(x: end.x - 2.5, y: end.y - 2.5, width: 5, height: 5)), with: .color(Tone.working))
                }
            }
            // the day a dragged end is going to, above it
            if let drag, let p = layout.row(drag.row), let bar = p.row.bar {
                let from = drag.side == .left ? bar.planStart : (bar.planEnd ?? bar.planStart)
                let day = GanttDay.adding(drag.days, to: from)
                let label = context.resolve(Text(GanttDay.short(day)).font(.caption2.weight(.semibold)))
                let w = label.measure(in: size).width + 12
                let at = x(day) + (drag.side == .right ? dw : 0)
                let chip = CGRect(x: min(max(at - w / 2, 2), size.width - w - 2), y: max(p.y - area.minY - 22, 2), width: w, height: 18)
                let shape = Path(roundedRect: chip, cornerRadius: Radius.chip, style: .continuous)
                context.fill(shape, with: .style(LookSurface()))
                context.stroke(shape, with: .style(LookEdge()), lineWidth: 1)
                context.draw(label, at: CGPoint(x: chip.midX, y: chip.midY))
            }
        }
    }
}

/// How each mark is drawn (GanttMark's one bar language), for the chart and the iPhone's Schedule alike.
enum GanttInk {
    /// a bar's height on a task's row (an epic's or a project's a little taller)
    static let bar: CGFloat = 16
    static let dot: CGFloat = 9
    /// a summary line's thickness
    static let line: CGFloat = 3

    /// The colour of a look: grey for planned and done (done muted), the accent at work, red late.
    static func colour(_ look: GanttMark.Look) -> Color {
        switch look {
        case .done: .primary
        case .atWork: Tone.working
        case .planned: .secondary
        case .late: Tone.needsYou
        }
    }

    static func height(_ kind: GanttRow.Kind) -> CGFloat {
        kind == .task ? bar : bar + 2
    }

    /// A line from the end of what's needed to the start of what needs it, at right angles with rounded
    /// corners: out, down (or up) and across into it when it starts later; when it starts before the other
    /// ends, out, along `lane` (between the rows) back to just before it, and in.
    static func link(from a: CGPoint, to b: CGPoint, lane: CGFloat) -> Path {
        let out = a.x + 8
        let points = b.x >= out + 8
            ? [a, CGPoint(x: out, y: a.y), CGPoint(x: out, y: b.y), b]
            : [a, CGPoint(x: out, y: a.y), CGPoint(x: out, y: lane), CGPoint(x: b.x - 8, y: lane), CGPoint(x: b.x - 8, y: b.y), b]
        var path = Path()
        path.move(to: points[0])
        for i in 1..<(points.count - 1) {
            let before = points[i - 1], at = points[i], after = points[i + 1]
            let room = min(hypot(at.x - before.x, at.y - before.y), hypot(after.x - at.x, after.y - at.y)) / 2
            path.addArc(tangent1End: at, tangent2End: after, radius: min(4, room))
        }
        path.addLine(to: points[points.count - 1])
        return path
    }

    /// Draws a mark on a row centred at `y`, its days placed by `x` (a day's left edge). A title goes inside
    /// a bar only when it fits whole, kept at the left of what's `visible` while the bar runs off it.
    static func draw(_ mark: GanttMark, kind: GanttRow.Kind = .task, y: CGFloat, height: CGFloat? = nil,
                     x: (Date) -> CGFloat, title: String? = nil, visible: ClosedRange<CGFloat>? = nil,
                     in context: GraphicsContext) {
        let colour = Self.colour(mark.look)
        let x0 = x(mark.span.lowerBound), x1 = x(GanttDay.adding(1, to: mark.span.upperBound))
        let h = height ?? Self.height(kind)
        if mark.summary {
            // a thin line across what's under it, its ends turned down: the done share in its colour, the rest faint
            let r = CGRect(x: x0, y: y - line / 2, width: max(x1 - x0, line), height: line)
            let faint = colour.opacity(mark.look == .done ? Fill.muted : Fill.edge)
            context.fill(Path(roundedRect: r, cornerRadius: line / 2), with: .color(faint))
            if let share = mark.share, share > 0, mark.look != .done {
                context.fill(Path(roundedRect: CGRect(x: r.minX, y: r.minY, width: r.width * min(share, 1), height: line),
                                  cornerRadius: line / 2), with: .color(colour))
            }
            for end in [r.minX, r.maxX - 1.5] {
                context.fill(Path(roundedRect: CGRect(x: end, y: y - 4, width: 1.5, height: 8), cornerRadius: 0.75), with: .color(faint))
            }
            return
        }
        if mark.dot {
            let d = min(dot, h)
            let c = CGRect(x: (x0 + x1) / 2 - d / 2, y: y - d / 2, width: d, height: d)
            switch mark.look {
            case .planned: context.stroke(Path(ellipseIn: c.insetBy(dx: 0.6, dy: 0.6)), with: .color(colour), lineWidth: 1.2)
            case .done: context.fill(Path(ellipseIn: c), with: .color(colour.opacity(Fill.edge)))
            case .atWork, .late: context.fill(Path(ellipseIn: c), with: .color(colour))
            }
            return
        }
        let r = CGRect(x: x0 + 1, y: y - h / 2, width: max(x1 - x0 - 2, h), height: h)
        let radius = min(Radius.chip, h / 2)
        let shape = Path(roundedRect: r, cornerRadius: radius, style: .continuous)
        switch mark.look {
        case .done:
            context.fill(shape, with: .color(colour.opacity(Fill.muted)))
        case .planned:
            context.stroke(Path(roundedRect: r.insetBy(dx: 0.5, dy: 0.5), cornerRadius: radius, style: .continuous),
                           with: .color(colour), lineWidth: 1)
        case .atWork, .late:
            var filled: CGRect?
            if let share = mark.share {
                filled = CGRect(x: r.minX, y: r.minY, width: r.width * min(max(share, 0), 1), height: h)
            } else if let worked = mark.worked {
                let a = x(worked.lowerBound), b = x(GanttDay.adding(1, to: worked.upperBound))
                filled = CGRect(x: a, y: r.minY, width: max(b - a, 0), height: h)
            }
            if let filled, filled.width > 0 {
                var inside = context
                inside.clip(to: shape)
                inside.fill(Path(filled), with: .color(colour.opacity(Fill.progress)))
            }
            context.stroke(Path(roundedRect: r.insetBy(dx: 0.6, dy: 0.6), cornerRadius: radius, style: .continuous),
                           with: .color(colour), lineWidth: 1.25)
        }
        if let title, r.width >= 48, h >= 14 {
            let text = context.resolve(Text(title).font(.caption2.weight(.medium))
                .foregroundStyle(mark.look == .done || mark.look == .planned ? HierarchicalShapeStyle.secondary : .primary))
            let w = text.measure(in: CGSize(width: 2000, height: h)).width
            let left = max(r.minX, visible?.lowerBound ?? r.minX) + 6
            if left + w + 6 <= r.maxX {
                context.draw(text, at: CGPoint(x: left, y: r.midY), anchor: .leading)
            }
        }
    }
}

// MARK: - the bars' targets

/// A bar's target for taps, the pointer, drags and VoiceOver: clear, over the part of its bar on screen,
/// with a handle on each end of its plan to drag to a new `start` or `target`.
struct GanttTarget: View {
    let placed: GanttLayout.Placed
    let mark: GanttMark
    let layout: GanttLayout
    /// the rows' part of the screen, in the content's coordinates
    let area: CGRect
    let focus: GanttFocus
    let open: (GanttRow) -> Void
    let replan: (String, ShownReplan.End, Date) -> Void

    private var row: GanttRow { placed.row }

    var body: some View {
        let x0 = layout.x(mark.span.lowerBound), x1 = layout.x(GanttDay.adding(1, to: mark.span.upperBound))
        let mid = (x0 + x1) / 2, half = max((x1 - x0) / 2, 8)
        let full = CGRect(x: mid - half, y: placed.y + 2, width: half * 2, height: row.height - 4)
        let hit = full.intersection(CGRect(x: area.minX, y: area.minY, width: area.width, height: area.height))
        if !hit.isNull, hit.width > 0, hit.height > 0 {
            ZStack(alignment: .topLeading) {
                Color.clear
                    .contentShape(Rectangle())
                    .frame(width: hit.width, height: hit.height)
                    .offset(x: hit.minX, y: hit.minY)
                    .onTapGesture { open(row) }
                    .onHover { inside in hover(inside) }
                    .contextMenu { if row.kind == .project, let key = row.lane { ProjectLinkItems(key: key) } }   // MB-660
                    .accessibilityElement(children: .ignore)
                    .accessibilityLabel([row.ref, row.title, row.words].compactMap { $0 }.joined(separator: ", "))
                    .accessibilityIdentifier("gantt-bar-\(row.ref ?? row.id)")
                    .accessibilityAddTraits(.isButton)
                    .accessibilityAction { open(row) }
                    .accessibilityActions {
                        if canReplan {
                            Button("End a day later") { shift(.right, 1) }
                            Button("End a day earlier") { shift(.right, -1) }
                            Button("Start a day later") { shift(.left, 1) }
                            Button("Start a day earlier") { shift(.left, -1) }
                        }
                    }
                if canReplan, let bar = row.bar {
                    handle(.left, at: layout.x(bar.planStart))
                    handle(.right, at: layout.x(GanttDay.adding(1, to: bar.planEnd ?? bar.planStart)))
                }
            }
        }
    }

    /// a task's plan, or an epic's own (its `start` and `target`, not its tasks'), until it's done
    private var canReplan: Bool {
        guard let item = row.item, let bar = row.bar, bar.tone != .done else { return false }
        return row.kind == .task || (row.kind == .epic && item.scheduled)
    }

    /// the pointer over it (the Mac's, or an iPad's): what it needs shows, and its owner
    private func hover(_ inside: Bool) {
        if inside { focus.hovered = row.id } else if focus.hovered == row.id { focus.hovered = nil }
    }

    /// A handle on one end of the plan, if that end is on screen: drag it to move `start` or `target`.
    @ViewBuilder private func handle(_ side: GanttSide, at x: CGFloat) -> some View {
        let hit: CGFloat = 16
        if x >= area.minX, x <= area.maxX, placed.y + 2 >= area.minY - 1, placed.y + row.height - 2 <= area.maxY + 1 {
            Color.clear
                .contentShape(Rectangle())
                .frame(width: hit, height: row.height - 4)
                .offset(x: x - hit / 2, y: placed.y + 2)
                .gesture(DragGesture(minimumDistance: 3)
                    .onChanged { value in
                        focus.drag = GanttFocus.Drag(row: row.id, side: side, days: Int((value.translation.width / layout.dayWidth).rounded()))
                    }
                    .onEnded { value in
                        let moved = Int((value.translation.width / layout.dayWidth).rounded())
                        focus.drag = nil
                        if moved != 0 { shift(side, moved) }
                    })
                #if os(macOS)
                .pointerStyle(.frameResize(position: side == .left ? .leading : .trailing))
                #endif
                .onHover { inside in hover(inside) }
                .accessibilityHidden(true)
        }
    }

    /// Moves the plan's left or right end by some days: whichever of `start` and `target` it is.
    private func shift(_ side: GanttSide, _ days: Int) {
        guard let id = row.item?.id, let bar = row.bar else { return }
        let from = side == .left ? bar.planStart : (bar.planEnd ?? bar.planStart)
        replan(id, side == .left ? bar.leftEnd : bar.rightEnd, GanttDay.adding(days, to: from))
    }
}

// MARK: - what's pinned to the screen

/// The axis along the top, pinned as the rows scroll under it: dates on the zoom's unit; under them the
/// sprints as faint bands and the milestones as diamonds, each named where its name fits whole without
/// touching another. A milestone hovered, tapped, or aimed at by the picked row has its name on top.
struct GanttAxis: View, Animatable {
    let layout: GanttLayout
    let seen: GanttScroll.Seen
    var dayWidth: CGFloat
    let milestones: [GanttMilestone]
    let sprints: [BoardV1.Sprint]
    let focus: GanttFocus
    /// the sprints' project (nil: the Roadmap, which has none)
    var project: String? = nil
    /// a milestone or a sprint opened (MB-660)
    var show: (String, ProjectFilter?) -> Void = { _, _ in }

    var animatableData: CGFloat {
        get { dayWidth }
        set { dayWidth = newValue }
    }

    static let dates: CGFloat = 13
    static let plans: CGFloat = 35

    var body: some View {
        let screen = seen.screen(layout.viewport)
        let cover = seen.cover(layout.viewport)
        let left = screen.minX + layout.nameWidth
        let width = max(screen.width - layout.nameWidth, 1)
        let start = layout.range.lowerBound, today = layout.today
        let dw = dayWidth, nameWidth = layout.nameWidth
        let unit = GanttUnit.of(days: layout.days, dayWidth: dw)
        let shown = focus.milestone ?? focus.row.flatMap { layout.row($0)?.row.milestone }
        let milestones = self.milestones, sprints = self.sprints
        let x: (Date) -> CGFloat = { d in nameWidth + CGFloat(GanttDay.between(start, d)) * dw - left }
        let seenMilestones = milestones.filter { let at = x($0.day) + dw / 2; return at > -8 && at < width + 8 }
        ZStack(alignment: .topLeading) {
            Rectangle().fill(GanttChart.sticky)
                .overlay(alignment: .bottom) { Divider() }
                .frame(width: cover.width, height: GanttChart.header)
                .offset(x: cover.minX)
            Canvas { context, canvas in
                // the dates: the zoom's unit only, each label where it fits after the one before
                let first = GanttDay.adding(Int(((left - nameWidth) / dw).rounded(.down)) - 1, to: start)
                let last = GanttDay.adding(Int(((left + canvas.width - nameWidth) / dw).rounded(.up)) + 1, to: start)
                var labelEnd = -CGFloat.infinity
                var named = false                         // the first label on screen names its month
                for day in unit.starts(from: first, to: last) {
                    let c = GanttDay.calendar.dateComponents([.day, .month], from: day)
                    let isToday = unit == .day && day == today
                    let words: String
                    switch unit {
                    case .day:
                        let number = dw >= 56 ? day.formatted(.dateTime.weekday(.abbreviated).day()) : "\(c.day ?? 0)"
                        words = (c.day == 1 || !named) && dw >= 40 ? "\(number) \(day.formatted(.dateTime.month(.abbreviated)))" : number
                    case .week:
                        words = (c.day ?? 0) <= 7 || !named ? day.formatted(.dateTime.day().month(.abbreviated)) : "\(c.day ?? 0)"
                    case .month:
                        words = c.month == 1 || !named ? day.formatted(.dateTime.month(.abbreviated).year()) : day.formatted(.dateTime.month(.abbreviated))
                    }
                    let label = context.resolve(Text(words).font(.caption.weight(isToday ? .semibold : .regular)).monospacedDigit()
                        .foregroundStyle(isToday ? Tone.working : Color.secondary))
                    let w = label.measure(in: canvas).width
                    let at = unit == .day ? x(day) + dw / 2 - w / 2 : x(day) + 4
                    guard at + w > 0, at < canvas.width else { continue }
                    if at >= labelEnd + 8 {
                        context.draw(label, at: CGPoint(x: at, y: Self.dates), anchor: .leading)
                        labelEnd = at + w
                        named = true
                    }
                }
                // today, down the plans' lane to the chart's line
                let now = (x(today) + dw / 2).rounded()
                context.fill(Path(CGRect(x: now - 0.5, y: Self.dates + 9, width: 1, height: GanttChart.header - Self.dates - 9)),
                             with: .color(Tone.working))
                // the milestones' names: the one shown first, on top; the others where they fit before the next diamond
                var taken: [CGRect] = []
                var names: [(GraphicsContext.ResolvedText, CGPoint)] = []
                let diamonds = seenMilestones.map { m in (m, x(m.day) + dw / 2) }
                var top: (CGRect, GraphicsContext.ResolvedText)?
                if let shown, let hit = diamonds.first(where: { $0.0.id == shown }) {
                    let (m, at) = hit
                    let text = context.resolve(Text("\(m.title) · \(m.day.formatted(.dateTime.day().month(.abbreviated)))")
                        .font(.caption2.weight(.semibold)).foregroundStyle(.primary))
                    let w = text.measure(in: canvas).width
                    let chip = CGRect(x: min(max(at + 8, 2), canvas.width - w - 14), y: Self.plans - 9, width: w + 12, height: 18)
                    top = (chip, text)
                    taken.append(chip.insetBy(dx: -4, dy: 0))
                }
                for (i, (m, at)) in diamonds.enumerated() where m.id != shown {
                    let room = (i + 1 < diamonds.count ? diamonds[i + 1].1 - 10 : canvas.width) - (at + 8)
                    for words in m.names {
                        let text = context.resolve(Text(words).font(.caption2.weight(.medium)).foregroundStyle(.secondary))
                        let w = text.measure(in: canvas).width
                        let spot = CGRect(x: at + 8, y: Self.plans - 8, width: w, height: 16)
                        if w <= room, spot.maxX <= canvas.width, !taken.contains(where: { $0.intersects(spot) }) {
                            names.append((text, CGPoint(x: spot.minX, y: Self.plans)))
                            taken.append(spot.insetBy(dx: -4, dy: 0))
                            break
                        }
                    }
                }
                for (_, at) in diamonds { taken.append(CGRect(x: at - 6, y: Self.plans - 8, width: 12, height: 16)) }
                // the sprints: a faint band across their days, named inside where nothing else is
                for s in sprints {
                    guard let a = GanttDay.day(s.start), let b = GanttDay.day(s.finish) else { continue }
                    let band = CGRect(x: x(a) + 1, y: Self.plans - 8, width: x(GanttDay.adding(1, to: b)) - x(a) - 2, height: 16)
                    guard band.maxX > 0, band.minX < canvas.width else { continue }
                    context.fill(Path(roundedRect: band, cornerRadius: Radius.chip, style: .continuous),
                                 with: .color(Tone.working.opacity(Fill.card)))
                    let name = context.resolve(Text(s.name).font(.caption2).foregroundStyle(.secondary))
                    let w = name.measure(in: canvas).width
                    let spot = CGRect(x: max(band.minX, 0) + 6, y: band.minY, width: w, height: band.height)
                    if spot.maxX + 6 <= band.maxX, !taken.contains(where: { $0.intersects(spot) }) {
                        context.draw(name, at: CGPoint(x: spot.minX, y: band.midY), anchor: .leading)
                    }
                }
                for (text, at) in names { context.draw(text, at: at, anchor: .leading) }
                for (m, at) in diamonds {
                    let r: CGFloat = m.id == shown ? 5.5 : 4.5
                    var diamond = Path()
                    diamond.move(to: CGPoint(x: at, y: Self.plans - r)); diamond.addLine(to: CGPoint(x: at + r, y: Self.plans))
                    diamond.addLine(to: CGPoint(x: at, y: Self.plans + r)); diamond.addLine(to: CGPoint(x: at - r, y: Self.plans))
                    diamond.closeSubpath()
                    context.fill(diamond, with: .color(Tone.warm))
                }
                if let top {
                    let (chip, text) = top
                    let shape = Path(roundedRect: chip, cornerRadius: Radius.chip, style: .continuous)
                    context.fill(shape, with: .style(LookSurface()))
                    context.stroke(shape, with: .color(Tone.warm.opacity(Fill.edge)), lineWidth: 1)
                    context.draw(text, at: CGPoint(x: chip.minX + 6, y: chip.midY), anchor: .leading)
                }
            }
            .frame(width: width, height: GanttChart.header)
            .clipped()
            .offset(x: left)
            .allowsHitTesting(false)
            // each sprint band's target, under the diamonds': it opens the sprint, its tasks only (MB-660)
            if let project {
                ForEach(sprints) { sp in
                    if let a = GanttDay.day(sp.start), let b = GanttDay.day(sp.finish) {
                        let from = max(x(a) + 1, 0), to = min(x(GanttDay.adding(1, to: b)) - 1, width)
                        if to - from > 4 {
                            Color.clear
                                .contentShape(Rectangle())
                                .frame(width: to - from, height: 18)
                                .offset(x: left + from, y: Self.plans - 9)
                                .onTapGesture { show(project, ProjectFilter(sprint: sp.id)) }
                                #if os(macOS)
                                .clickable()
                                .help("\(sp.name): show only its tasks")
                                #endif
                                .contextMenu { Self.menu(sp.name, project, ProjectFilter(sprint: sp.id), show) }
                                .accessibilityElement()
                                .accessibilityLabel("Sprint \(sp.name), \(a.formatted(.dateTime.day().month(.wide))) to \(b.formatted(.dateTime.day().month(.wide)))")
                                .accessibilityHint("Shows only its tasks")
                                .accessibilityAddTraits(.isButton)
                                .accessibilityAction { show(project, ProjectFilter(sprint: sp.id)) }
                                .accessibilityIdentifier("gantt-sprint-\(sp.id)")
                        }
                    }
                }
            }
            // each diamond's target: its name on hover or a tap; a tap while its name shows (a click, under the pointer)
            // opens the milestone, its tasks only (MB-660), as its menu and VoiceOver do
            ForEach(seenMilestones) { m in
                Color.clear
                    .contentShape(Rectangle())
                    .frame(width: 22, height: 24)
                    .offset(x: left + x(m.day) + dw / 2 - 11, y: Self.plans - 12)
                    .onTapGesture {
                        if focus.milestone == m.id { show(m.project, ProjectFilter(milestone: m.id)) } else { focus.milestone = m.id }
                    }
                    .onHover { inside in
                        if inside { focus.milestone = m.id } else if focus.milestone == m.id { focus.milestone = nil }
                    }
                    #if os(macOS)
                    .clickable()
                    .help("\(m.title): show only its tasks")
                    #endif
                    .contextMenu { Self.menu(m.title, m.project, ProjectFilter(milestone: m.id), show) }
                    .accessibilityElement()
                    .accessibilityLabel("\(m.title), \(m.day.formatted(.dateTime.weekday(.wide).day().month(.wide)))")
                    .accessibilityHint("Shows only its tasks")
                    .accessibilityAddTraits(.isButton)
                    .accessibilityAction { show(m.project, ProjectFilter(milestone: m.id)) }
                    .accessibilityIdentifier("gantt-milestone-\(m.id)")
            }
        }
        .frame(width: layout.contentSize.width, height: GanttChart.header, alignment: .topLeading)
        .offset(y: screen.minY)
        .zIndex(5)
    }

    /// A milestone's or a sprint's menu: open it (its project's tasks in it only), or copy its link.
    @ViewBuilder static func menu(_ name: String, _ key: String, _ filter: ProjectFilter?,
                                  _ show: @escaping (String, ProjectFilter?) -> Void) -> some View {
        Button { show(key, filter) } label: { Label("Open \(name)", systemImage: "line.3.horizontal.decrease") }
        Button {
            ChannelMenuItems.copy(Ref.project(key, milestone: filter?.milestone, sprint: filter?.sprint).absoluteString)
        } label: { Label("Copy Link", systemImage: "link") }
    }
}

/// The names column, pinned to the left as the chart scrolls sideways: the rows on screen, each with its
/// state, ref and name, and its owner while it's hovered or picked (just the state and ref when it's narrow).
/// A tap opens it.
struct GanttNames: View {
    let layout: GanttLayout
    let rows: ArraySlice<GanttLayout.Placed>
    let screen: CGRect
    let focus: GanttFocus
    let open: (GanttRow) -> Void
    let toggle: (GanttRow) -> Void

    var body: some View {
        let picked = focus.row.flatMap { layout.row($0) }
        ZStack(alignment: .topLeading) {
            Rectangle().fill(GanttChart.sticky)
                .overlay(alignment: .trailing) { Rectangle().fill(.separator).frame(width: 1) }
                .frame(width: layout.nameWidth, height: screen.height)
                .offset(y: screen.minY)
            if let picked {
                Rectangle().fill(Color.primary.opacity(Fill.hover))
                    .frame(width: layout.nameWidth, height: picked.row.height)
                    .offset(y: picked.y)
            }
            ForEach(rows) { p in
                GanttNameRow(row: p.row, refsOnly: layout.refsOnly, focus: focus, open: open, toggle: toggle)
                    .equatable()
                    .frame(width: layout.nameWidth, height: p.row.height)
                    .offset(y: p.y)
            }
        }
        .frame(width: layout.nameWidth, height: layout.contentSize.height, alignment: .topLeading)
        .offset(x: screen.minX)
    }
}

struct GanttNameRow: View, Equatable {
    @Environment(AppModel.self) private var model
    @Environment(\.openURL) private var openURL
    let row: GanttRow
    let refsOnly: Bool
    let focus: GanttFocus
    let open: (GanttRow) -> Void
    let toggle: (GanttRow) -> Void

    /// An initiative heading's initiative, by core's id (`init_3`: what a post's link to it carries), from the app's key
    /// in its row's id (`initiative:item_3`); nil for Other projects, which isn't one.
    static func initiative(_ row: GanttRow) -> String? {
        guard row.kind == .initiative, let n = BoardV1.idNumber(String(row.id.dropFirst("initiative:".count))),
              let prefix = BoardV1.idPrefix("initiative") else { return nil }
        return "\(prefix)_\(n)"
    }

    /// What ⌥⌘L lists for a picked row on the Mac (MB-660; loupe, 22629 [22787]): the task or epic itself, then the
    /// references its card's ⌥⌘L lists (a selected board card's), each that opens.
    static func targets(_ row: GanttRow, _ model: AppModel) -> [RefTarget] {
        guard let item = row.item else { return [] }
        let own = row.ref.map { [RefTarget(model.look(task: $0), Ref.item($0))] } ?? []
        return own + model.references(of: item.id).compactMap { r in r.url.map { RefTarget(r.name, $0, symbol: r.symbol) } }
    }

    /// The same row needs no new body when only the zoom or the scroll changed (its actions are made anew each
    /// time, so SwiftUI can't tell they're the same); what's picked out reaches it through `focus`.
    static func == (a: GanttNameRow, b: GanttNameRow) -> Bool {
        a.row == b.row && a.refsOnly == b.refsOnly && a.focus === b.focus
    }

    var body: some View {
        switch row.kind {
        case .initiative:
            Text(row.title.uppercased())
                .font(.caption.weight(.semibold)).foregroundStyle(.secondary).tracking(0.6)
                .lineLimit(1)
                .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .bottomLeading)
                .padding(.horizontal, refsOnly ? Space.s : Space.m).padding(.bottom, 4)
                .contentShape(Rectangle())
                .contextMenu {                                  // its card, its link; a tap does nothing, as before (MB-660)
                    if let id = Self.initiative(row) { ProjectLinkItems(initiative: id, name: row.title) }
                }
                .accessibilityAddTraits(.isHeader)
                .accessibilityActions {
                    if let id = Self.initiative(row) { Button("Open \(row.title)") { openURL(Ref.item(id)) } }
                }
        case .unscheduled:
            Button { toggle(row) } label: {
                HStack(spacing: 6) {
                    Image(systemName: "chevron.right").font(.caption2.weight(.semibold))
                        .rotationEffect(.degrees(row.open ? 90 : 0))
                    Text(refsOnly ? "Undated" : row.title).font(.subheadline.weight(.semibold)).lineLimit(1)
                    Text("\(row.count)").font(.subheadline).monospacedDigit()
                    Spacer(minLength: 0)
                }
                .foregroundStyle(.secondary)
                .padding(.horizontal, refsOnly ? Space.s : Space.m)
                .frame(maxHeight: .infinity)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            #if os(macOS)
            .clickable()
            #endif
            .accessibilityLabel("\(row.title), \(row.count)")
            .accessibilityHint(row.open ? "Hides them" : "Shows them")
            .accessibilityIdentifier("gantt-unscheduled")
        case .project:
            HStack(spacing: Space.xs) {
                if row.count > 0 {
                    Button { toggle(row) } label: {
                        Image(systemName: "chevron.right").font(.caption2.weight(.semibold)).foregroundStyle(.secondary)
                            .rotationEffect(.degrees(row.open ? 90 : 0))
                            .frame(width: 18, height: 28)
                            .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    #if os(macOS)
                    .clickable()
                    #endif
                    .accessibilityLabel(row.open ? "Fold \(row.title)" : "Show \(row.title)'s epics")
                } else {
                    Color.clear.frame(width: 18)
                }
                Button { open(row) } label: {
                    HStack(spacing: Space.s) {
                        ProjectKey(key: row.ref ?? "?", size: 22)
                        if !refsOnly { Text(row.title).font(.subheadline.weight(.semibold)).lineLimit(1) }
                        Spacer(minLength: 0)
                    }
                    .frame(maxHeight: .infinity)
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                #if os(macOS)
                .clickable()
                #endif
                .contextMenu { if let key = row.lane { ProjectLinkItems(key: key) } }     // its board, its link (MB-660)
                .accessibilityIdentifier("gantt-lane-\(row.ref ?? row.id)")
            }
            .padding(.leading, Space.xs).padding(.trailing, Space.s)
        case .epic, .task:
            Button { open(row) } label: {
                HStack(spacing: 6) {
                    if let item = row.item, let column = ProjectColumn(rawValue: item.category) { ColumnDot(column: column, size: 10) }
                    if let ref = row.ref {
                        Text(ref).font(.caption.weight(.medium)).monospacedDigit().foregroundStyle(.secondary).lineLimit(1)
                    }
                    if !refsOnly {
                        Text(row.title).font(row.kind == .epic ? .subheadline.weight(.semibold) : .subheadline)
                            .lineLimit(1)
                        Spacer(minLength: 4)
                        if let owner = row.item?.ownerHandle {             // only on the row hovered or picked, its room kept
                            RefLink(Ref.member(owner)) { Avatar(member: model.members.first { $0.handle == owner }, size: 18) }
                                #if os(macOS)
                                .help("Open \(owner)'s profile")
                                #endif
                                .opacity(focus.row == row.id ? 1 : 0)
                                .allowsHitTesting(focus.row == row.id)  // opens their profile once it shows (MB-610)
                        }
                    } else {
                        Spacer(minLength: 0)
                    }
                }
                .padding(.leading, row.kind == .task && !refsOnly ? Space.m + 14 : refsOnly ? Space.s : Space.m)
                .padding(.trailing, Space.s)
                .frame(maxHeight: .infinity)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            #if os(macOS)
            .clickable()
            #endif
            .onHover { inside in                                      // the Mac's pointer, or an iPad's
                if inside { focus.hovered = row.id } else if focus.hovered == row.id { focus.hovered = nil }
            }
            .accessibilityLabel([row.ref, row.title].compactMap { $0 }.joined(separator: ", "))
            .accessibilityIdentifier("gantt-row-\(row.ref ?? row.id)")
            .contextMenu { if row.kind == .task, let item = row.item { TaskCloseItems(item: item) } }   // a task's menu (MB-627)
            .refTargets(row.ref ?? row.title, focus.picked == row.id ? Self.targets(row, model) : [],
                        live: focus.picked == row.id)   // ⌥⌘L on the picked row, its references looked up for it alone (MB-660)
        }
    }
}

/// A project's lane or bar on the Roadmap, where a tap zooms into its Timeline, and an initiative's heading over its
/// projects: the menu opens it (the project's board, the initiative's card), or copies its link (MB-660).
struct ProjectLinkItems: View {
    @Environment(\.openURL) private var openURL
    let title: String
    let symbol: String
    let url: URL

    init(key: String) {
        title = "Open \(key)'s Board"
        symbol = "square.grid.3x1.below.line.grid.1x2"
        url = Ref.project(key)
    }

    /// an initiative, by core's id (`init_3`), as a post's link to it opens it (RefLink.swift); loupe, 22629 [23054]
    init(initiative id: String, name: String) {
        title = "Open \(name)"
        symbol = "arrow.up.forward.square"
        url = Ref.item(id)
    }

    var body: some View {
        Button { openURL(url) } label: { Label(title, systemImage: symbol) }
        Button { ChannelMenuItems.copy(url.absoluteString) } label: { Label("Copy Link", systemImage: "link") }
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
}
