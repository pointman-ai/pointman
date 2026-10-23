import Foundation
import SwiftUI

// The Gantt view of projects (MB-81; design: thread 2141, the options page [2501]; James's pick [2513]).
// A, a project's Timeline, on the iPad, the Mac and an iPhone turned sideways; zoomed out past Quarter
// it becomes B, the Roadmap across projects, its bars easing from tasks to epics to projects; C, the
// Schedule, on an upright iPhone. Here: the days, the bars and the rows the three views draw, and
// replanning (a bar's end dragged to a new `start` or `target`) with Undo. Shared with the Mac.
//
// Every view draws the same facts. The plan runs from `start` (else when the item was made) to
// `target` (else its deadline); what happened runs from `started_at` (its first move into work) to
// `closed_at`, or to today while it's open. Each row is drawn in one bar language (GanttMark, MB-533):
// done a muted solid bar, at work the accent with how far along it is filled, planned an outline, late
// in red (ui-rules.md); a day or less a dot; an epic (and an open project) a thin line across what's under it. A task
// with no dates and no work yet has no bar: it waits in the Timeline's Not scheduled list.

/// Days as the chart counts them: midnights in the calendar here, the week starting on Monday.
enum GanttDay {
    static let calendar: Calendar = {
        var c = Calendar(identifier: .gregorian)
        c.firstWeekday = 2
        return c
    }()

    /// Today, or the day UI tests pin with `-GanttToday 2026-10-05` so their screenshots line up.
    static var today: Date {
        if let pinned = day(UserDefaults.standard.string(forKey: "GanttToday")) { return pinned }
        return calendar.startOfDay(for: .now)
    }

    /// "2026-10-05" (a `start`, `target` or deadline) as that day's midnight here.
    static func day(_ ymd: String?) -> Date? {
        guard let ymd, ymd.count >= 10 else { return nil }
        let parts = ymd.prefix(10).split(separator: "-").compactMap { Int($0) }
        guard parts.count == 3 else { return nil }
        return calendar.date(from: DateComponents(year: parts[0], month: parts[1], day: parts[2]))
    }

    /// Core's times ("2026-10-02T12:37:00.000Z") as the day they fell on here.
    static func of(_ iso: String?) -> Date? {
        guard let iso else { return nil }
        let at = (try? Date.ISO8601FormatStyle(includingFractionalSeconds: true).parse(iso))
            ?? (try? Date.ISO8601FormatStyle().parse(iso))
        return at.map { calendar.startOfDay(for: $0) }
    }

    static func ymd(_ d: Date) -> String {
        let c = calendar.dateComponents([.year, .month, .day], from: d)
        return String(format: "%04d-%02d-%02d", c.year ?? 0, c.month ?? 0, c.day ?? 0)
    }

    static func adding(_ days: Int, to d: Date) -> Date {
        calendar.date(byAdding: .day, value: days, to: d) ?? d
    }

    /// Whole days from one midnight to another (every day here is one): the seconds between, in days, rounded,
    /// so a daylight-saving hour either way doesn't count. Arithmetic, not the calendar's: the chart asks it
    /// thousands of times a frame.
    static func between(_ a: Date, _ b: Date) -> Int {
        Int((b.timeIntervalSince(a) / 86_400).rounded())
    }

    /// The Monday of a day's week.
    static func week(of d: Date) -> Date {
        calendar.dateInterval(of: .weekOfYear, for: d)?.start ?? d
    }

    /// "Fri 9 Oct"
    static func short(_ d: Date) -> String { d.formatted(.dateTime.weekday(.abbreviated).day().month(.abbreviated)) }
}

/// Where a bar stands, as its look: one meaning per colour.
enum GanttTone: Equatable {
    /// planned, not begun: an outline
    case notStarted
    /// at work: the accent
    case atWork
    /// done: green
    case done
    /// past its target or deadline and not done: red
    case late
}

/// One item's bar: the plan, what happened, and where it stands.
struct GanttBar: Equatable {
    /// the plan's first day: `start`, else its sprint's start, else its first day of work, else when
    /// it was made (loupe, 2141 [2545])
    var planStart: Date
    /// the plan's last day: `target`, else the deadline (nil: no date to aim at yet)
    var planEnd: Date?
    /// no `start` yet, so the plan's first day is a stand-in
    var guessedStart: Bool
    /// `start` is after `target` (mirrors move targets): drawn from the earlier to the later, so the
    /// left end is the target and the right end the start
    var swapped = false
    /// the first day of work (`started_at`)
    var started: Date?
    /// the day it closed (`closed_at`), else nil while it's open
    var finished: Date?
    var tone: GanttTone
    /// epics and projects: how much of their tasks is done, 0…1
    var progress: Double?

    /// The day the bar reaches: the plan's end, the work's end, or today while it's at work.
    func lastDay(today: Date) -> Date {
        var end = planEnd ?? planStart
        if let finished { end = max(end, finished) } else if started != nil { end = max(end, today) }
        return end
    }

    /// The bar's first day: the plan's or the work's, whichever came first.
    var firstDay: Date { min(planStart, started ?? planStart) }

    /// What happened, as days: from the first day of work to the close, or to today.
    func actual(today: Date) -> (Date, Date)? {
        guard let started else { return nil }
        return (started, max(started, finished ?? today))
    }

    /// The due day (`target`, else the deadline), for C's words; a swapped plan's due day is still its target.
    var due: Date? { swapped ? planStart : planEnd }

    /// Which field each end of the plan is.
    var leftEnd: ShownReplan.End { swapped ? .target : .start }
    var rightEnd: ShownReplan.End { swapped ? .start : .target }

    /// How it's drawn: what happened once it's done, else the plan, run on to today while it's at work.
    /// `share`: an epic's or a project's done share fills it, rather than the days worked so far.
    func mark(today: Date, share: Double? = nil) -> GanttMark {
        let look: GanttMark.Look
        var a = planStart, b = planEnd ?? planStart
        switch tone {
        case .done:
            look = .done
            a = started ?? finished ?? planStart
            b = finished ?? planEnd ?? a
        case .notStarted:
            look = .planned
        case .atWork, .late:
            look = tone == .late ? .late : .atWork
            a = firstDay
            b = lastDay(today: today)
        }
        let span = min(a, b)...max(a, b)
        var worked: ClosedRange<Date>?
        if share == nil, look != .done, let started, started <= today {
            worked = max(started, span.lowerBound)...min(max(today, started), span.upperBound)
        }
        return GanttMark(span: span, look: look, worked: worked, share: share)
    }

    /// The plan with one end dragged some days, as it's drawn while the drag lasts.
    func moved(_ side: GanttSide, by days: Int) -> GanttBar {
        var b = self
        if side == .left { b.planStart = GanttDay.adding(days, to: planStart) } else { b.planEnd = GanttDay.adding(days, to: planEnd ?? planStart) }
        if let end = b.planEnd, end < b.planStart { (b.planStart, b.planEnd) = (end, b.planStart) }
        return b
    }
}

/// A bar's left or right end, as dragged (which field each is: GanttBar.leftEnd, rightEnd).
enum GanttSide { case left, right }

/// How a row is drawn, in the chart's one bar language (MB-533; James, thread 2141 [15129]): done a muted
/// solid bar, at work the accent with how far along it is filled, planned an outline, late in red; a day or
/// less a dot; what has rows under it (an epic over its tasks, an open project over its epics) a thin line
/// across them. The Timeline, the Roadmap and the iPhone's Schedule all draw it (GanttInk).
struct GanttMark: Equatable {
    enum Look: Equatable { case done, atWork, planned, late }

    /// the days it covers, first to last
    var span: ClosedRange<Date>
    var look: Look
    /// at work: the days worked so far, filled in
    var worked: ClosedRange<Date>? = nil
    /// an epic's or a project's done share, filled from its start: 0…1
    var share: Double? = nil
    /// a thin line across what's under it, not a bar
    var summary = false

    /// a day or less: a dot
    var dot: Bool { span.lowerBound == span.upperBound && !summary }

    /// A thin line across what's under it (an epic's tasks, a project's epics) and its own plan, if it has one.
    static func summary(of bar: GanttBar, own: Bool, over marks: [GanttMark], share: Double?) -> GanttMark {
        var a = marks.map(\.span.lowerBound).min() ?? bar.planStart
        var b = marks.map(\.span.upperBound).max() ?? (bar.planEnd ?? bar.planStart)
        if own {
            a = min(a, bar.planStart)
            b = max(b, bar.planEnd ?? bar.planStart)
        }
        let look: Look = switch bar.tone {
        case .done: .done
        case .atWork: .atWork
        case .late: .late
        case .notStarted: .planned
        }
        return GanttMark(span: a...b, look: look, share: share, summary: true)
    }
}

extension BoardV1.Item {
    /// Its bar as drawn today. `sprintStart`: the first day of its sprint, the plan's stand-in start.
    /// Epics and projects without dates of their own take their span from what's under them (`children`).
    func bar(today: Date, sprintStart: Date? = nil, children: [GanttBar] = []) -> GanttBar {
        let own = GanttDay.day(start)
        let due = GanttDay.day(target) ?? GanttDay.day(deadline)
        var started = GanttDay.of(startedAt)
        var planStart = own ?? sprintStart ?? started ?? GanttDay.of(createdAt) ?? today
        var planEnd = due
        var finished = category == "done" || category == "dropped" ? GanttDay.of(closedAt) : nil
        var guessed = own == nil
        if !children.isEmpty, level != "task" {
            if own == nil {
                planStart = children.map(\.planStart).min() ?? planStart
                guessed = children.allSatisfy(\.guessedStart)
            }
            if due == nil { planEnd = children.compactMap { $0.planEnd.map { max($0, planStart) } }.max() }
            if started == nil { started = children.compactMap(\.started).min() }
            if finished == nil, category == "done" { finished = children.compactMap(\.finished).max() }
        }
        // a `start` after its `target` is allowed (mirrors move targets): drawn from the earlier day
        var swapped = false
        if let end = planEnd, end < planStart {
            if own != nil { swapped = true; (planStart, planEnd) = (end, planStart) } else { planStart = end }
        }
        let done = category == "done"
        let tone: GanttTone
        if done { tone = .done }
        else if let due, due < today { tone = .late }
        else if ["active", "review"].contains(category) || (level != "task" && started != nil) { tone = .atWork }
        else { tone = .notStarted }
        return GanttBar(planStart: planStart, planEnd: planEnd, guessedStart: guessed, swapped: swapped, started: started,
                        finished: finished, tone: tone, progress: level == "task" ? nil : doneShare)
    }

    /// Whether it has a place on the chart: days of its own (`start`, `target`, a deadline), or, for a task,
    /// work begun or done. Else it waits in the Timeline's Not scheduled list.
    var scheduled: Bool {
        if GanttDay.day(start) != nil || GanttDay.day(target) != nil || GanttDay.day(deadline) != nil { return true }
        return level == "task" && (GanttDay.of(startedAt) != nil || (category == "done" && GanttDay.of(closedAt) != nil))
    }

    /// How much of an epic's or a project's tasks is done (core's `progress`), 0…1.
    var doneShare: Double? {
        guard let p = progress?.additionalProperties else { return nil }
        let total = p.filter { $0.key != "dropped" }.values.reduce(0, +)
        return total == 0 ? nil : Double(p["done"] ?? 0) / Double(total)
    }
}

/// What a Gantt chart shows: one project's Timeline (A) or the Roadmap across projects (B).
enum GanttScope: Hashable {
    case project(String)
    case roadmap

    var project: String? {
        if case .project(let key) = self { return key }
        return nil
    }
}

/// How far out the chart is: the days that fit across it. Week, Month and Quarter are stops on one
/// scale; past Quarter it's the Roadmap. It opens fitted to the work (`fitted`), between the stops.
enum GanttZoom {
    static let nearest = 7.0
    static let farthest = 420.0
    /// past this the project's Timeline turns into the Roadmap
    static let roadmapFrom = 112.0
    /// one step of ⌘− or ⌘+
    static let step = 1.5

    static func clamp(_ days: Double, roadmap: Bool) -> Double {
        min(max(days, nearest), roadmap ? farthest : GanttStop.quarter.days * 1.15)
    }

    /// The zoom that shows some days whole, with a little room either side: the chart's first look. The
    /// Roadmap's stays past Quarter (closer in, it's a project's Timeline).
    static func fitted(_ days: ClosedRange<Date>, roadmap: Bool) -> Double {
        let count = Double(GanttDay.between(days.lowerBound, days.upperBound) + 1)
        let want = (count * 1.08).rounded(.up) + 2
        return roadmap ? min(max(want, roadmapFrom), farthest) : clamp(want, roadmap: false)
    }
}

/// The zoom picker's stops.
enum GanttStop: String, CaseIterable, Identifiable {
    case week, month, quarter, roadmap

    var id: String { rawValue }
    var title: String { rawValue.capitalized }

    var days: Double {
        switch self {
        case .week: 14
        case .month: 35
        case .quarter: 91
        case .roadmap: 160
        }
    }

    /// The stop a zoom is at (within a few percent, as a pinch lands), else none: the chart opened fitted to
    /// the work, or pinched between stops. On the Roadmap, Roadmap.
    static func at(_ days: Double, roadmap: Bool) -> GanttStop? {
        if roadmap && days >= GanttZoom.roadmapFrom { return .roadmap }
        return [GanttStop.week, .month, .quarter].first { abs(log($0.days / days)) < 0.06 }
    }
}

/// One row of the chart: an initiative's heading (B), a project (B), an epic, a task, or the heading of
/// A's Not scheduled list.
struct GanttRow: Identifiable, Equatable {
    enum Kind: Equatable { case initiative, project, epic, task, unscheduled }

    let id: String
    let kind: Kind
    let title: String
    var ref: String? = nil
    var item: BoardV1.Item? = nil
    var bar: GanttBar? = nil
    /// how it's drawn (nil: nothing to draw: a heading, or a row not scheduled)
    var mark: GanttMark? = nil
    /// the project it's in (its key)
    var lane: String? = nil
    /// the rows it needs, drawn as lines from their ends to its start while it's hovered or picked (A)
    var needs: [String] = []
    /// the milestone it's aiming at (its own, else its epic's): its name shows while the row's picked
    var milestone: String? = nil
    /// where it stands, in words ("due Wed", "2 days late"), for VoiceOver
    var words: String? = nil
    /// Not scheduled's tasks, or a project's epics (B): how many are under it
    var count = 0
    /// those showing: a project's epics, or the Not scheduled list
    var open = false

    var height: CGFloat {
        switch kind {
        case .initiative: 30
        case .project: 34
        case .epic: 30
        case .task: 28
        case .unscheduled: 36
        }
    }
}

/// The rows of A and B, from what ProjectsModel has loaded.
@MainActor
enum GanttRows {
    /// A: a project's epics, each with its tasks under it, then the tasks with no epic; then, under the chart,
    /// Not scheduled: what has no days and no work yet (shown when `unscheduled`).
    static func timeline(_ key: String, in projects: ProjectsModel, today: Date, unscheduled open: Bool = false) -> [GanttRow] {
        let all = (projects.boards[key] ?? []).compactMap { projects.items[$0] }.sorted { $0.rank < $1.rank }
        let refs = Dictionary(all.compactMap { i in i.ref.map { ($0, i.id) } }, uniquingKeysWith: { a, _ in a })
        let byID = Dictionary(all.map { ($0.id, $0) }, uniquingKeysWith: { a, _ in a })
        let milestones = Dictionary(projects.milestones.filter { $0.project == key }.map { ($0.slug, $0.id) }, uniquingKeysWith: { a, _ in a })
        let tasks = all.filter { $0.level == "task" }
        var rows: [GanttRow] = [], later: [GanttRow] = []
        func aim(_ it: BoardV1.Item) -> String? {
            (it.milestoneName ?? it.parentKey.flatMap { byID[$0]?.milestoneName }).flatMap { milestones[$0] }
        }
        func taskRow(_ t: BoardV1.Item) -> GanttRow {
            let bar = bar(t, projects, today)
            return GanttRow(id: t.id, kind: .task, title: t.title, ref: t.ref, item: t, bar: bar,
                            mark: t.scheduled ? bar.mark(today: today) : nil, lane: key,
                            needs: t.needKeys.compactMap { refs[$0] ?? (projects.items[$0] != nil ? $0 : nil) },
                            milestone: aim(t), words: GanttWords.status(bar, today: today).0)
        }
        for epic in all where epic.level == "epic" {
            let under = tasks.filter { $0.parentKey == epic.id }.map(taskRow)
            let dated = under.filter { $0.mark != nil }
            let bar = bar(epic, projects, today, children: dated.compactMap(\.bar))
            var row = GanttRow(id: epic.id, kind: .epic, title: epic.title, ref: epic.ref, item: epic, bar: bar, lane: key,
                               milestone: aim(epic), words: GanttWords.status(bar, today: today).0)
            if !dated.isEmpty || epic.scheduled {
                row.mark = .summary(of: bar, own: epic.scheduled, over: dated.compactMap(\.mark), share: epic.doneShare)
                rows.append(row)
                rows += dated
            } else {
                later.append(row)
            }
            later += under.filter { $0.mark == nil }
        }
        let epics = Set(all.filter { $0.level == "epic" }.map(\.id))
        for row in tasks.filter({ !epics.contains($0.parentKey ?? "") }).map(taskRow) {
            if row.mark != nil { rows.append(row) } else { later.append(row) }
        }
        if !later.isEmpty {
            rows.append(GanttRow(id: "unscheduled:\(key)", kind: .unscheduled, title: "Not scheduled", lane: key,
                                 count: later.filter { $0.kind == .task }.count, open: open))
            if open { rows += later }
        }
        return rows
    }

    /// B: the open projects under their initiatives, each one bar until it's opened (`unfolded`), then a line
    /// across its epics, each a line across its tasks. Closed projects, and epics with no days and no scheduled
    /// tasks, are left out.
    static func roadmap(_ projects: ProjectsModel, unfolded: Set<String>, today: Date) -> [GanttRow] {
        var rows: [GanttRow] = []
        let groups = Dictionary(grouping: projects.projects.filter { $0.category != "done" }) { $0.parentKey ?? "" }
        var order = projects.initiatives.map(\.id).filter { groups[$0] != nil }
        if groups[""] != nil { order.append("") }
        let rest = groups.keys.filter { !order.contains($0) }.sorted()
        order += rest
        for initiative in order {
            let title = projects.initiatives.first { $0.id == initiative }?.title ?? "Other projects"
            rows.append(GanttRow(id: "initiative:\(initiative)", kind: .initiative, title: title))
            for p in groups[initiative] ?? [] {
                let key = p.ref ?? p.id
                let items = (projects.boards[key] ?? []).compactMap { projects.items[$0] }.sorted { $0.rank < $1.rank }
                let milestones = Dictionary(projects.milestones.filter { $0.project == key }.map { ($0.slug, $0.id) },
                                            uniquingKeysWith: { a, _ in a })
                let epicRows: [GanttRow] = items.filter { $0.level == "epic" }.compactMap { epic in
                    let bars = items.filter { $0.level == "task" && $0.parentKey == epic.id && $0.scheduled }.map { bar($0, projects, today) }
                    guard epic.scheduled || !bars.isEmpty else { return nil }
                    let b = bar(epic, projects, today, children: bars)
                    return GanttRow(id: epic.id, kind: .epic, title: epic.title, ref: epic.ref, item: epic, bar: b,
                                    mark: .summary(of: b, own: epic.scheduled, over: bars.map { $0.mark(today: today) }, share: epic.doneShare),
                                    lane: key, milestone: epic.milestoneName.flatMap { milestones[$0] }, words: GanttWords.status(b, today: today).0)
                }
                let projectBar = bar(p, projects, today, children: epicRows.compactMap(\.bar))
                let open = unfolded.contains(key)
                var row = GanttRow(id: p.id, kind: .project, title: p.title, ref: key, item: p, bar: projectBar, lane: key,
                                   words: GanttWords.status(projectBar, today: today).0, count: epicRows.count, open: open)
                if !epicRows.isEmpty {
                    row.mark = open ? .summary(of: projectBar, own: p.scheduled, over: epicRows.compactMap(\.mark), share: p.doneShare)
                        : projectBar.mark(today: today, share: p.doneShare ?? 0)
                } else if p.scheduled {
                    row.mark = projectBar.mark(today: today, share: p.doneShare ?? 0)
                }
                rows.append(row)
                if open { rows += epicRows }
            }
        }
        return rows
    }


    /// An item's bar, with its sprint's first day as the plan's stand-in start.
    static func bar(_ item: BoardV1.Item, _ projects: ProjectsModel, _ today: Date, children: [GanttBar] = []) -> GanttBar {
        let sprint = item.sprintName.flatMap { name in
            projects.sprints.first { $0.name == name && ($0.team == item.team || item.team == nil) }
                ?? projects.sprints.first { $0.name == name }
        }
        return item.bar(today: today, sprintStart: GanttDay.day(sprint?.start), children: children)
    }
}

/// A replan on screen: which end of which bar moved, so Undo can put it back.
struct ShownReplan: Identifiable, Equatable {
    enum End: String { case start, target }

    let id = UUID()
    let item: String
    let ref: String?
    let end: End
    let from: String?
    let to: String?

    var text: String {
        let what = end == .start ? "start" : "target"
        let day = to.flatMap(GanttDay.day).map(GanttDay.short) ?? "none"
        return "\(ref ?? "Its") \(what) moved to \(day)"
    }
}

extension ProjectsModel {
    /// The sprint a project's team is in on a day, if any.
    func sprint(for key: String, on day: Date) -> BoardV1.Sprint? {
        let team = projects.first { $0.ref == key }?.team
        return sprints.first { s in
            guard let a = GanttDay.day(s.start), let b = GanttDay.day(s.finish) else { return false }
            return (team == nil || s.team == team) && a <= day && day <= b
        }
    }
}

extension BoardV1 {
    /// Changes an item's planned days (`start`, `target`: YYYY-MM-DD, or nil to clear one), with its
    /// revision as If-Match so a change someone made meanwhile isn't overwritten (409). Written by
    /// hand because the generated client leaves a nil out, and Undo has to clear a day that wasn't set.
    static func replan(_ item: String, _ days: [String: String?], revision: Int, api: API, in ws: String) async throws -> Item {
        var request = URLRequest(url: api.baseURL.appending(path: "v1/workspaces/\(ws)/items/\(item)"))
        request.httpMethod = "PATCH"
        request.setValue("Bearer \(api.token)", forHTTPHeaderField: "Authorization")
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        request.setValue("\(revision)", forHTTPHeaderField: "If-Match")
        request.httpBody = try JSONSerialization.data(withJSONObject: days.mapValues { day -> Any in day.map { $0 as Any } ?? NSNull() })
        let (data, response) = try await Wire.shared.data(for: request)
        let status = (response as? HTTPURLResponse)?.statusCode ?? 0
        guard status == 200 else {
            struct Envelope: Decodable { struct E: Decodable { let code: String; let message: String }; let error: E }
            if let e = try? JSONDecoder().decode(Envelope.self, from: data) {
                throw Failure(status: status, code: e.error.code, message: status == 409
                              ? "Someone changed it just now. Try again." : e.error.message)
            }
            throw Failure(status: status, code: "http_\(status)", message: "Core answered \(status).")
        }
        return try JSONDecoder().decode(Item.self, from: data)
    }
}
