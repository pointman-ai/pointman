import SwiftUI

// C, the Schedule (MB-81; design [2501], option C; James [2513]): an upright iPhone's Gantt view, the
// timeline turned into a list by when things are due. This week (with anything late), next week,
// later, then what has no date yet. Each row has a small bar on one date scale shared by every row (the
// Timeline's bar language, GanttInk; today a tick) and a word for how it's going ("2 days late",
// "due Wed", "done Mon"). The sprint's burn-up is on top. Turning the phone sideways shows A.

struct GanttSchedule: View {
    @Environment(AppModel.self) private var model
    @Environment(\.openURL) private var openURL
    let key: String
    let open: (String) -> Void
    @State private var undated = false

    private var projects: ProjectsModel { model.projects }

    var body: some View {
        let today = GanttDay.today
        let sprint = projects.sprint(for: key, on: today)
        let groups = ScheduleGroup.of(key, projects, today: today, filter: ProjectFilter.asked[key])
        let window = ScheduleGroup.window(groups, today: today)
        ScrollView {
            LazyVStack(alignment: .leading, spacing: Space.s) {
                if let sprint { BurnUpCard(key: key, sprint: sprint, today: today).padding(.bottom, Space.s) }
                ForEach(groups) { group in
                    if group.id == "undated" {
                        Button { withAnimation(.snappy) { undated.toggle() } } label: {
                            HStack {
                                header(group)
                                Image(systemName: "chevron.right").font(.caption.weight(.semibold)).foregroundStyle(.secondary)
                                    .rotationEffect(.degrees(undated ? 90 : 0))
                            }
                            .frame(minHeight: 44)
                            .contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)
                        .accessibilityHint(undated ? "Hides them" : "Shows them")
                        if undated { card(group, today: today, window: window) }
                    } else {
                        header(group).padding(.top, Space.s)
                        card(group, today: today, window: window)
                    }
                }
                if groups.isEmpty {
                    ContentUnavailableView("Nothing scheduled", systemImage: "calendar",
                                           description: Text("Tasks with a target or a deadline show here, by when they're due."))
                        .padding(.top, Space.xl)
                }
            }
            .padding(.horizontal, Space.l)
            .padding(.bottom, Space.xl)
        }
    }

    private func header(_ group: ScheduleGroup) -> some View {
        HStack(spacing: 6) {
            Text(group.title.uppercased()).font(.caption.weight(.semibold)).tracking(0.6)
            Text("\(group.rows.count)").font(.caption).monospacedDigit()
        }
        .foregroundStyle(.secondary)
        .padding(.horizontal, Space.xs)
        .accessibilityElement(children: .combine)
        .accessibilityAddTraits(.isHeader)
    }

    private func card(_ group: ScheduleGroup, today: Date, window: ClosedRange<Date>) -> some View {
        VStack(spacing: 0) {
            ForEach(Array(group.rows.enumerated()), id: \.element.item.id) { i, row in
                if i > 0 { Divider().padding(.leading, Space.m) }
                Button { open(row.item.id) } label: {
                    ScheduleRow(item: row.item, bar: row.bar, window: window, today: today)
                }
                .buttonStyle(.plain)
                .contextMenu { if row.item.level == "task" { TaskCloseItems(item: row.item) } }    // MB-576
                .accessibilityActions {                    // its owner, a link inside the row (MB-660)
                    if let owner = row.item.ownerHandle { Button("Open \(owner)'s profile") { openURL(Ref.member(owner)) } }
                }
            }
        }
        .background(LookSurface(), in: RoundedRectangle(cornerRadius: Radius.card, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: Radius.card, style: .continuous).strokeBorder(LookEdge()))
    }
}

/// One of C's sections: the tasks due in it, in the order they're due.
struct ScheduleGroup: Identifiable {
    struct Row {
        let item: BoardV1.Item
        let bar: GanttBar
    }

    let id: String
    let title: String
    let rows: [Row]

    /// This week (and anything late, and what closed this week), next week, later, and no date yet.
    /// Done before this week: gone from the schedule (the board's Done column has it).
    @MainActor static func of(_ key: String, _ projects: ProjectsModel, today: Date, filter: ProjectFilter? = nil) -> [ScheduleGroup] {
        let monday = GanttDay.week(of: today)
        let next = GanttDay.adding(7, to: monday)
        let after = GanttDay.adding(14, to: monday)
        var buckets: [String: [Row]] = [:]
        for item in (projects.boards[key] ?? []).compactMap({ projects.items[$0] })
        where item.level == "task" && item.category != "dropped" && (filter.map { projects.holds(item, $0) } ?? true) {
            let bar = GanttRows.bar(item, projects, today)
            let bucket: String?
            if bar.tone == .done {
                bucket = (bar.finished ?? .distantPast) >= monday ? "week" : nil
            } else if let due = bar.due {
                bucket = due < next ? "week" : due < after ? "next" : "later"
            } else {
                bucket = "undated"
            }
            if let bucket { buckets[bucket, default: []].append(Row(item: item, bar: bar)) }
        }
        func when(_ r: Row) -> Date { r.bar.tone == .done ? (r.bar.finished ?? today) : (r.bar.due ?? .distantFuture) }
        let titles = [("week", "This week"), ("next", "Next week"), ("later", "Later"), ("undated", "No date yet")]
        return titles.compactMap { id, title in
            guard let rows = buckets[id], !rows.isEmpty else { return nil }
            return ScheduleGroup(id: id, title: title, rows: rows.sorted { (when($0), $0.item.rank) < (when($1), $1.item.rank) })
        }
    }

    /// The one date scale every row's bar is drawn on: the days the rows' bars cover, with today, kept
    /// between two weeks and eight (from two weeks back), so a bar is never a sliver.
    static func window(_ groups: [ScheduleGroup], today: Date) -> ClosedRange<Date> {
        let marks = groups.flatMap(\.rows).filter { $0.item.scheduled }.map { $0.bar.mark(today: today).span }
        var a = marks.map(\.lowerBound).min() ?? today, b = marks.map(\.upperBound).max() ?? today
        a = max(min(a, today), GanttDay.adding(-14, to: today))
        b = min(max(b, today, GanttDay.adding(13, to: a)), GanttDay.adding(55, to: a))
        return a...b
    }
}

/// A task in C: its title, ref and owner, its bar on the schedule's scale, and how it's going.
struct ScheduleRow: View {
    let item: BoardV1.Item
    let bar: GanttBar
    let window: ClosedRange<Date>
    let today: Date

    var body: some View {
        let (words, tone) = GanttWords.status(bar, today: today)
        HStack(spacing: Space.m) {
            VStack(alignment: .leading, spacing: 2) {
                Text(item.title).font(.subheadline.weight(.semibold)).foregroundStyle(.primary)
                    .multilineTextAlignment(.leading).lineLimit(2)
                HStack(spacing: 0) {                       // the owner opens their profile (MB-660); the ref, the row's tap
                    if let ref = item.ref { Text(ref) }
                    if let owner = item.ownerHandle {
                        if item.ref != nil { Text(" · ") }
                        RefLink(owner, Ref.member(owner))
                    }
                }
                .font(.caption).monospacedDigit().foregroundStyle(.secondary).lineLimit(1)
            }
            Spacer(minLength: Space.s)
            ScheduleStrip(mark: item.scheduled ? bar.mark(today: today) : nil, window: window, today: today)
                .frame(width: 72, height: 12)
            Text(words)
                .font(.caption.weight(.medium)).monospacedDigit()
                .lineLimit(1)
                .padding(.horizontal, 7).padding(.vertical, 3)
                .foregroundStyle(colour(tone))
                .background(colour(tone).opacity(Fill.chip), in: RoundedRectangle(cornerRadius: Radius.chip))
                .fixedSize()
        }
        .padding(.horizontal, Space.m).padding(.vertical, 10)
        .frame(minHeight: 52)
        .contentShape(Rectangle())
        .accessibilityElement(children: .ignore)
        .accessibilityLabel([item.title, item.ref, item.ownerHandle, words].compactMap { $0 }.joined(separator: ", "))
        .accessibilityAddTraits(.isButton)
        .accessibilityIdentifier("schedule-row-\(item.ref ?? item.id)")
    }

    private func colour(_ tone: GanttWords.Tone) -> Color {
        switch tone {
        case .late: Tone.needsYou
        case .today: Tone.working
        case .done: Tone.done
        case .quiet: .secondary
        }
    }
}

/// Where a task sits on the Schedule's one date scale, the same for every row: its bar in the Timeline's
/// language (GanttInk) on a faint track, and today a tick in the accent. No dates yet: just the track.
struct ScheduleStrip: View {
    let mark: GanttMark?
    let window: ClosedRange<Date>
    let today: Date

    var body: some View {
        Canvas { context, size in
            let total = CGFloat(GanttDay.between(window.lowerBound, window.upperBound) + 1)
            func x(_ d: Date) -> CGFloat { CGFloat(GanttDay.between(window.lowerBound, d)) / total * size.width }
            let mid = size.height / 2
            context.fill(Path(roundedRect: CGRect(x: 0, y: mid - 1, width: size.width, height: 2), cornerRadius: 1),
                         with: .style(LookTrack()))
            if let mark {
                var inside = context
                inside.clip(to: Path(CGRect(origin: .zero, size: size)))
                GanttInk.draw(mark, y: mid, height: 8, x: x, in: inside)
            }
            if window.contains(today) {
                let t = x(today) + size.width / total / 2
                context.fill(Path(CGRect(x: t - 0.75, y: 0, width: 1.5, height: size.height)), with: .color(Tone.working))
            }
        }
        .accessibilityHidden(true)
    }
}

/// The sprint's burn-up: done against its scope, beside the straight line from nothing to all of it.
struct BurnUpCard: View {
    @Environment(AppModel.self) private var model
    let key: String
    let sprint: BoardV1.Sprint
    let today: Date

    var body: some View {
        let start = GanttDay.day(sprint.start) ?? today
        let finish = GanttDay.day(sprint.finish) ?? today
        let tasks = items(start: start, finish: finish)
        let total = GanttDay.between(start, finish) + 1
        let elapsed = min(max(GanttDay.between(start, today) + 1, 0), total)
        let done = (0..<elapsed).map { d in
            let day = GanttDay.adding(d, to: start)
            return tasks.filter { $0.1 != nil && $0.1! <= day }.count
        }
        let count = tasks.filter { $0.1 != nil && $0.1! <= today }.count
        let line = Double(tasks.count) * Double(elapsed) / Double(max(total, 1))
        let pace = Double(count) >= line + 0.5 ? "ahead of the line" : Double(count) <= line - 0.5 ? "behind the line" : "on the line"
        HStack(spacing: Space.m) {
            VStack(alignment: .leading, spacing: 2) {
                Text("\(sprint.name) · \(start.formatted(.dateTime.day()))–\(finish.formatted(.dateTime.day().month(.abbreviated)))")
                    .font(.subheadline.weight(.semibold))
                Text("\(count) of \(tasks.count) done · \(pace)").font(.caption).foregroundStyle(.secondary)
            }
            Spacer(minLength: Space.s)
            BurnUp(done: done, scope: tasks.count, days: total)
                .frame(width: 128, height: 40)
        }
        .padding(Space.m)
        .background(LookSurface(), in: RoundedRectangle(cornerRadius: Radius.card, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: Radius.card, style: .continuous).strokeBorder(LookEdge()))
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("\(sprint.name), \(count) of \(tasks.count) done, \(pace)")
        .accessibilityIdentifier("schedule-burnup")
    }

    /// The sprint's tasks in this project, each with the day it closed: those in the sprint, else
    /// those due in its days.
    private func items(start: Date, finish: Date) -> [(BoardV1.Item, Date?)] {
        let projects = model.projects
        let all = (projects.boards[key] ?? []).compactMap { projects.items[$0] }
            .filter { $0.level == "task" && $0.category != "dropped" }
        var picked = all.filter { $0.sprintName == sprint.name }
        if picked.isEmpty {
            picked = all.filter { item in
                guard let due = GanttDay.day(item.target ?? item.deadline) else { return false }
                return start <= due && due <= finish
            }
        }
        return picked.map { ($0, $0.category == "done" ? (GanttDay.of($0.closedAt) ?? start) : nil) }
    }
}

/// The burn-up's lines: the scope dashed along the top, the straight line to it in grey, and what's
/// done in green up to today.
struct BurnUp: View {
    let done: [Int]
    let scope: Int
    let days: Int

    var body: some View {
        Canvas { context, size in
            let top: CGFloat = 3
            let h = size.height - top
            func point(_ day: Int, _ n: Int) -> CGPoint {
                CGPoint(x: CGFloat(day) / CGFloat(max(days - 1, 1)) * size.width,
                        y: size.height - (scope == 0 ? 0 : CGFloat(n) / CGFloat(scope) * h))
            }
            var scopeLine = Path(); scopeLine.move(to: CGPoint(x: 0, y: top)); scopeLine.addLine(to: CGPoint(x: size.width, y: top))
            context.stroke(scopeLine, with: .color(.secondary), style: StrokeStyle(lineWidth: 1, dash: [3, 3]))
            var ideal = Path(); ideal.move(to: point(0, 0)); ideal.addLine(to: point(days - 1, scope))
            context.stroke(ideal, with: .color(.secondary.opacity(0.5)), lineWidth: 1)
            guard !done.isEmpty else { return }
            var line = Path()
            for (d, n) in done.enumerated() { d == 0 ? line.move(to: point(d, n)) : line.addLine(to: point(d, n)) }
            context.stroke(line, with: .color(Tone.done), style: StrokeStyle(lineWidth: 2, lineCap: .round, lineJoin: .round))
            let end = point(done.count - 1, done.last ?? 0)
            context.fill(Path(ellipseIn: CGRect(x: end.x - 3, y: end.y - 3, width: 6, height: 6)), with: .color(Tone.done))
        }
        .accessibilityHidden(true)
    }
}
