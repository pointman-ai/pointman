import SwiftUI

// Your todos' history (docs/dev/today.md, "Todos"; thread 7945): the days you had todos, newest first, older
// ones read a page at a time; and a day's todos as they were, done ones ticked and the ones left open not.
// Read-only. A sheet on the iPhone and the iPad (the days, then a day); on the Mac the days beside the day
// picked, by keyboard (James, 5179 [5994]): ↑/↓ or ←/→ through the days, Esc back. Shared with the Mac.

/// The days and the one picked, read from core as they're needed.
@MainActor @Observable
final class TodoHistory {
    /// days asked for at a time
    let page: Int
    private(set) var days: [TodoDayCount] = []
    private(set) var picked: String?
    /// each day's todos, as read
    private(set) var todos: [String: TodoDay] = [:]
    /// there may be days older than those read
    private(set) var more = true
    private(set) var started = false
    private(set) var problem: String?
    private var source: (any TodaySource)?
    private var reading = false

    init(page: Int = 30) { self.page = page }

    /// The newest days, and the newest of them picked (`pick`: wide layouts show one at once).
    func start(_ source: any TodaySource, pick: Bool) async {
        guard !started else { return }
        self.source = source
        await readMore()
        started = problem == nil
        if pick, let first = days.first { await self.pick(first.day) }
    }

    /// The page of days before the oldest read.
    func readMore() async {
        guard more, !reading, let source else { return }
        reading = true
        defer { reading = false }
        do {
            let older = try await source.todoDays(before: days.last?.day, limit: page)
            days = Self.merged(older, into: days)
            more = older.count >= page
            problem = nil
        } catch {
            problem = "Couldn't read your days: \(LoadFailure(error).message)"
        }
    }

    /// A day picked, and its todos read if they weren't.
    func pick(_ day: String) async {
        picked = day
        guard todos[day] == nil, let source else { return }
        do {
            todos[day] = try await source.todos(day: day)
            problem = nil
        } catch {
            problem = "Couldn't read \(Self.label(day)): \(LoadFailure(error).message)"
        }
    }

    /// The next day older (+1) or newer (-1) than the one picked, reading the next page past the oldest.
    func step(_ by: Int) async {
        guard !days.isEmpty else { return }
        let i = picked.flatMap { p in days.firstIndex { $0.day == p } } ?? -1
        if i + by >= days.count, more { await readMore() }
        guard let next = Self.stepped(days, from: i, by: by) else { return }
        await pick(days[next].day)
    }

    /// Where a step lands among `days` from `from` (-1: none picked yet, so the first); nil past either end.
    nonisolated static func stepped(_ days: [TodoDayCount], from: Int, by: Int) -> Int? {
        let to = from < 0 ? 0 : from + by
        return days.indices.contains(to) ? to : nil
    }

    /// A page of days with those read, each once, newest first.
    nonisolated static func merged(_ page: [TodoDayCount], into days: [TodoDayCount]) -> [TodoDayCount] {
        var seen = Set<String>()
        return (page + days).filter { seen.insert($0.day).inserted }.sorted { $0.day > $1.day }
    }

    /// "Today", "Yesterday", "Sunday 11 October" (with the year when it isn't this one's).
    nonisolated static func label(_ day: String, now: Date = .now, zone: TimeZone = .current) -> String {
        guard let date = TodayDay.date(day, zone: zone) else { return day }
        if day == TodayDay.name(now, zone: zone) { return "Today" }
        var cal = Calendar(identifier: .gregorian)
        cal.timeZone = zone
        if let yesterday = cal.date(byAdding: .day, value: -1, to: now), day == TodayDay.name(yesterday, zone: zone) { return "Yesterday" }
        var style = Date.FormatStyle(timeZone: zone).weekday(.wide).day().month(.wide)
        if cal.component(.year, from: date) != cal.component(.year, from: now) { style = style.year() }
        return date.formatted(style)
    }

    /// "3 done · 2 open", "3 done", "2 open"
    nonisolated static func counts(_ day: TodoDayCount) -> String {
        [day.done > 0 ? "\(day.done) done" : nil, day.open > 0 ? "\(day.open) open" : nil]
            .compactMap { $0 }.joined(separator: " · ")
    }
}

struct TodoHistoryView: View {
    @Environment(AppModel.self) private var model
    @Environment(\.dismiss) private var dismiss
    @State private var history: TodoHistory
    private let source: (any TodaySource)?
    private let close: (() -> Void)?
    #if os(macOS)
    @FocusState private var focused: Bool
    #endif

    /// `source`: where to read (else the board). `close`: what Done and Esc do (else the sheet goes).
    init(source: (any TodaySource)? = nil, close: (() -> Void)? = nil) {
        self.source = source
        self.close = close
        _history = State(initialValue: TodoHistory())
    }

    private func begin() async {
        guard let source = source ?? model.api else { return }
        #if os(macOS)
        await history.start(source, pick: true)
        #else
        await history.start(source, pick: false)
        #endif
    }

    private func finish() {
        if let close { close() } else { dismiss() }
    }

    // MARK: iPhone and iPad: the days, then a day

    #if os(iOS)
    var body: some View {
        NavigationStack {
            List {
                ForEach(history.days) { day in
                    NavigationLink(value: day.day) { TodoDayRow(day: day) }
                        .lookRow()
                        .onAppear { if day == history.days.last { Task { await history.readMore() } } }
                }
                if history.problem == nil, !history.started || history.more {
                    MarkLoader().frame(maxWidth: .infinity).listRowBackground(Color.clear)
                }
                if history.started, history.days.isEmpty {
                    Text("No todos yet. Those you add in Today show here, by day.").foregroundStyle(.secondary)
                        .listRowBackground(Color.clear)
                }
                if let problem = history.problem {
                    Text(problem).font(.footnote).foregroundStyle(.secondary).listRowBackground(Color.clear)
                }
            }
            .lookSky()
            .navigationTitle("Todo history")
            .navigationBarTitleDisplayMode(.inline)
            .navigationDestination(for: String.self) { day in
                ScrollView { TodoDayPage(day: day, todos: history.todos[day]) }
                    .lookSky()
                    .navigationTitle(TodoHistory.label(day))
                    .task { await history.pick(day) }
            }
            .toolbar { ToolbarItem(placement: .confirmationAction) { Button("Done") { finish() } } }
        }
        .task { await begin() }
    }
    #endif

    // MARK: the Mac: the days beside the day, by keyboard

    #if os(macOS)
    var body: some View {
        VStack(spacing: 0) {
            HStack(alignment: .top, spacing: 0) {
                days.frame(width: 220)
                Divider()
                ScrollView {
                    if let day = history.picked {
                        TodoDayPage(day: day, todos: history.todos[day])
                    } else if history.started, history.days.isEmpty {
                        Text("No todos yet. Those you add in Today show here, by day.").foregroundStyle(.secondary)
                            .padding(Space.xl)
                    }
                }
                .frame(maxWidth: .infinity)
            }
            if let problem = history.problem {
                Text(problem).font(.callout).foregroundStyle(.secondary).padding(.horizontal, Space.l).padding(.vertical, Space.xs)
            }
            Divider()
            HStack(spacing: Space.m) {
                HStack(spacing: 14) {
                    Text("↑↓ or ←→ days")
                    Text("esc back")
                }
                .font(.caption).foregroundStyle(.secondary)
                Spacer()
                Button("Done") { finish() }.keyboardShortcut(.cancelAction)
            }
            .padding(.horizontal, Space.l).padding(.vertical, Space.s)
        }
        .frame(width: 720, height: 540)
        .background { SkyBackground() }
        .focusable()
        .focused($focused)
        .focusEffectDisabled()
        .defaultFocus($focused, true)
        .onAppear { focused = true }
        // ↓ and ← go back a day (older), ↑ and → forward, as a calendar's arrows do
        .onKeyPress(keys: [.upArrow, .downArrow, .leftArrow, .rightArrow], phases: [.down, .repeat]) { press in
            let older = press.key == .downArrow || press.key == .leftArrow
            Task { await history.step(older ? 1 : -1) }
            return .handled
        }
        .task { await begin() }
    }

    private var days: some View {
        ScrollViewReader { proxy in
            ScrollView {
                VStack(alignment: .leading, spacing: 2) {
                    Text("Todo history").font(.headline).padding(.horizontal, Space.s).padding(.bottom, Space.s)
                    ForEach(history.days) { day in
                        let on = day.day == history.picked
                        TodoDayRow(day: day)
                            .padding(.horizontal, Space.s).padding(.vertical, Space.xs)
                            .background(RoundedRectangle(cornerRadius: Radius.chip, style: .continuous)
                                .fill(on ? AnyShapeStyle(Tone.working.opacity(0.22)) : AnyShapeStyle(Color.clear)))
                            // as KeyPicker's: the theme's accent, which stays when the window isn't key
                            .overlay(RoundedRectangle(cornerRadius: Radius.chip, style: .continuous)
                                .strokeBorder(on ? AnyShapeStyle(Tone.working.opacity(0.6)) : AnyShapeStyle(Color.clear), lineWidth: 1))
                            .contentShape(Rectangle())
                            .onTapGesture { focused = true; Task { await history.pick(day.day) } }
                            .onAppear { if day == history.days.last { Task { await history.readMore() } } }
                            .id(day.day)
                    }
                    if history.problem == nil, !history.started || history.more {
                        MarkLoader().controlSize(.small).frame(maxWidth: .infinity).padding(Space.s)
                    }
                }
                .padding(Space.m)
            }
            .onChange(of: history.picked) { _, day in
                if let day { withAnimation(.snappy(duration: 0.15)) { proxy.scrollTo(day, anchor: nil) } }
            }
        }
    }
    #endif
}

/// A day in the history's list: its name and how many were done and left open.
struct TodoDayRow: View {
    let day: TodoDayCount

    var body: some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(TodoHistory.label(day.day)).font(.body.weight(.semibold)).lineLimit(1)
            Text(TodoHistory.counts(day)).font(.caption.monospacedDigit()).foregroundStyle(.secondary)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .accessibilityElement(children: .combine)
    }
}

/// A day's todos as they were: those done that day, ticked, then those left open at its end. In Today's look:
/// the date over it, headlines with their counts, rows on a card.
struct TodoDayPage: View {
    let day: String
    /// nil while it's read
    let todos: TodoDay?

    var body: some View {
        VStack(alignment: .leading, spacing: Space.xl) {
            Text(TodayDay.date(day).map { $0.formatted(.dateTime.weekday(.wide).day().month(.wide).year()) }?.uppercased() ?? day)
                .font(.caption.weight(.semibold)).kerning(1).foregroundStyle(.secondary)
            if let todos {
                if !todos.done.isEmpty { group("Done", todos.done) }
                if !todos.open.isEmpty { group("Left open", todos.open) }
                if todos.done.isEmpty && todos.open.isEmpty {
                    Text("No todos that day.").font(.subheadline).foregroundStyle(.secondary)
                }
            } else {
                MarkLoader().frame(maxWidth: .infinity)
            }
        }
        .padding(.horizontal, Space.l).padding(.vertical, Space.m)
        .frame(maxWidth: 640, alignment: .leading)
        .frame(maxWidth: .infinity)
    }

    private func group(_ title: String, _ list: [Todo]) -> some View {
        VStack(alignment: .leading, spacing: Space.s) {
            HStack {
                Text(title).font(.headline)
                Spacer()
                Text("\(list.count)").font(.subheadline.monospacedDigit()).foregroundStyle(.secondary)
            }
            VStack(alignment: .leading, spacing: 0) {
                ForEach(Array(list.enumerated()), id: \.element.id) { i, todo in
                    if i > 0 { Divider().padding(.leading, 28 + Space.m) }
                    TodoHistoryRow(todo: todo)
                }
            }
            .padding(.horizontal, Space.m).padding(.vertical, Space.xs)
            .background(LookSurface(), in: RoundedRectangle(cornerRadius: Radius.card, style: .continuous))
        }
    }
}

/// One todo as it was: a tick if it was done (and when), an empty ring if not. Not a button: history is read-only.
struct TodoHistoryRow: View {
    let todo: Todo
    @Environment(AppModel.self) private var model: AppModel?

    var body: some View {
        HStack(spacing: Space.m) {
            Image(systemName: todo.done ? "checkmark.circle.fill" : "circle")
                .font(.system(size: 22)).foregroundStyle(todo.done ? AnyShapeStyle(Tone.done) : AnyShapeStyle(.tertiary))
                .frame(width: 28, height: 28)
            Text(TodoText.attributed(todo.text, model: model)).font(.subheadline).foregroundStyle(todo.done ? .secondary : .primary)
                .frame(maxWidth: .infinity, alignment: .leading)
            if let own = todo.link.flatMap(URL.init(string:)) {
                TodoLinkMark(url: own)            // its own link opens from history too (MB-660)
            }
            if let at = TodayText.date(todo.doneAt) {
                Text(at.formatted(date: .omitted, time: .shortened)).font(.caption.monospacedDigit()).foregroundStyle(.secondary)
            }
        }
        .padding(.vertical, Space.xs)
        .accessibilityElement(children: .combine)
        .accessibilityLabel("\(todo.done ? "Done" : "Open"): \(todo.text)")
    }
}
