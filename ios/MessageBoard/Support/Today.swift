import SwiftUI

// Today (James, thread 649 [1987], [2039]; Pulse and Dawn, [1971]-[1983]): the first thing the apps
// show, a glance at how the board is doing. Three rings like Oura's (what needs you, agents at work,
// machines online), each opening what it counts; then only what's waiting on you, answered here, and
// what got done today (✅ results, a line each). Replies and chatter stay in Inbox. A tab on the
// iPhone, the top of the sidebar on the iPad and the Mac. Shared with the Mac.

/// Where a ring takes you: the list it counts.
enum TodayPlace {
    case needsYou, machines
}

/// What Today shows, worked out from what core says (pure, so tests can check it).
/// Today's page as last loaded, and the day it was for (DiskCache).
struct KeptToday: Codable {
    let day: Double
    let state: TodayState

    /// What it can show on the day starting at `midnight`: all of it that day; another day's only what
    /// isn't the day's own (what needs you, the machines).
    func shown(on midnight: Double) -> TodayState {
        guard day != midnight else { return state }
        var s = state
        s.working = []; s.today = []; s.done = []; s.closed = []
        return s
    }
}

struct TodayState: Equatable, Codable {
    var needs: [NeedsYouItem] = []
    var working: [AgentRun] = []        // running now
    var today: [AgentRun] = []          // started since midnight, running or done
    var machinesOnline = 0
    var machines = 0
    var done: [InboxItem] = []          // today's results to you (✅), newest first
    var closed: [BoardV1.Item] = []     // tasks closed today, newest first

    /// Today's results and closed tasks together, newest first.
    var doneToday: [DoneEntry] {
        (done.map(DoneEntry.result) + closed.map(DoneEntry.task)).sorted { $0.at > $1.at }
    }

    /// "decision, question", "2 decisions, 1 request", or "nothing"
    var needsDetail: String {
        let decisions = needs.filter(\.isDecision).count, requests = needs.filter(\.isRequest).count
        let counts = [(decisions, "decision"), (requests, "request"), (needs.count - decisions - requests, "question")].filter { $0.0 > 0 }
        if counts.isEmpty { return "nothing" }
        if counts.count > 1 && counts.allSatisfy({ $0.0 == 1 }) { return counts.map(\.1).joined(separator: ", ") }
        return counts.map { Self.count($0.0, $0.1) }.joined(separator: ", ")
    }

    /// Agents at work now, of those that worked today.
    var busy: Int { Set(working.map(\.handle)).count }
    var agentsToday: Int { Set((today + working).map(\.handle)).count }

    /// One run per agent at work, newest first.
    var workingNow: [AgentRun] {
        var seen = Set<String>()
        return working.sorted { $0.startedAt > $1.startedAt }.filter { seen.insert($0.handle).inserted }
    }

    /// Today's posts to you that are results (✅), newest first, each once.
    /// What a reload read (the newest), over what was read before: each post once, the reload's copy.
    static func merged(_ newer: [InboxItem], into older: [InboxItem]) -> [InboxItem] {
        let ids = Set(newer.map(\.message.id))
        return newer + older.filter { !ids.contains($0.message.id) }
    }

    static func results(_ items: [InboxItem], since midnight: Double) -> [InboxItem] {
        var seen = Set<Int>()
        return items.filter { $0.message.createdAt >= midnight && isResult($0.message.body) && seen.insert($0.message.id).inserted }
            .sorted { $0.message.createdAt > $1.message.createdAt }
    }

    /// A result leads its first line with ✅, after any @mentions or bold: "✅ Fixed…", "@james ✅ the
    /// Mac's node…" and "**✅ Fixed:**" all count (only the first did before, MB-27).
    static func isResult(_ body: String) -> Bool {
        let first = body.split(separator: "\n", omittingEmptySubsequences: true).first.map(String.init) ?? ""
        let lead = first.replacingOccurrences(of: #"^(\s|\*|_|@[A-Za-z0-9_-]+[,:]?)*"#, with: "", options: .regularExpression)
        return lead.hasPrefix("✅")
    }

    /// Tasks closed today (done, not dropped), newest first.
    static func closedToday(_ items: [BoardV1.Item], since midnight: Double) -> [BoardV1.Item] {
        items.filter { $0.level == "task" && $0.category == "done" && closedAt($0) >= midnight }
            .sorted { closedAt($0) > closedAt($1) }
    }

    static func closedAt(_ item: BoardV1.Item) -> Double {
        item.closedAt.flatMap(ProjectItemView.date)?.timeIntervalSince1970 ?? 0
    }

    static func count(_ n: Int, _ noun: String) -> String { "\(n) \(noun)\(n == 1 ? "" : "s")" }

    /// A post's first line as a line of its own: no ✅, no @mentions or markdown.
    static func headline(_ body: String) -> String {
        let first = PostLinks.shorten(body.split(separator: "\n").first.map(String.init) ?? body)
        let plain = first.replacingOccurrences(of: #"\*\*|__|`|^#+\s*|✅\s*"#, with: "", options: .regularExpression)
            .replacingOccurrences(of: #"@[A-Za-z0-9_-]+[\s,:]*"#, with: "", options: .regularExpression)
        var words = plain.trimmingCharacters(in: .whitespacesAndNewlines)
        while let c = words.first, ",:;.-–".contains(c) { words = String(words.dropFirst()).trimmingCharacters(in: .whitespaces) }
        if words.isEmpty { words = first }
        return words.count > 80 ? String(words.prefix(79)) + "…" : words
    }
}

/// One of Today's rings: a big number, a ring filled by how much, a name and a line. Sized from the
/// width it gets, up to its own (MB-192: three at a fixed 92 pt touched in the Mac's middle pane), its
/// line drawn inside that width so the gap between rings never closes.
struct TodayRing: View {
    let value: Int
    var of: Int? = nil
    let fill: Double
    let tone: Color
    let title: String
    let detail: String
    @Environment(\.dynamicTypeSize) private var typeSize

    var body: some View {
        VStack(spacing: Space.xs) {
            RingSquare(most: ringSize) {
                ZStack {
                    Circle().strokeBorder(LookTrack(), lineWidth: Self.line)
                    Circle().inset(by: Self.line / 2).trim(from: 0, to: max(0.001, min(1, fill)))
                        .stroke(tone, style: StrokeStyle(lineWidth: Self.line, lineCap: .round))
                        .rotationEffect(.degrees(-90))
                    (Text("\(value)") + Text(of.map { "/\($0)" } ?? "").font(.system(.title3, design: .rounded)).foregroundStyle(.secondary))
                        .font(.system(size: 40, weight: .light, design: .rounded).monospacedDigit())
                        .minimumScaleFactor(0.5).lineLimit(1).padding(Space.m + Self.line / 2)
                }
            }
            VStack(spacing: 2) {
                Text(title).font(.subheadline.weight(.semibold)).multilineTextAlignment(.center)
                Text(detail).font(.caption).foregroundStyle(.secondary).multilineTextAlignment(.center)
            }
        }
        .frame(maxWidth: .infinity)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("\(title): \(value)\(of.map { " of \($0)" } ?? ""), \(detail)")
    }

    static let line: CGFloat = 7
    /// across the ring's outer edge at most: a 92 pt circle and its line, as on the iPhone
    private var ringSize: CGFloat { (typeSize.isAccessibilitySize ? 120 : 92) + Self.line }
}

/// A ring's square: as wide as its cell allows, up to `most`, and as tall as it is wide whatever height
/// it's offered. (With `.aspectRatio(1, contentMode: .fit)` the ring shrank when offered less height, so
/// the stack treated the row as one to squeeze, and the card under it lost its second line.)
private struct RingSquare: Layout {
    let most: CGFloat

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        let side = min(proposal.width ?? most, most)
        return CGSize(width: side, height: side)
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        for view in subviews {
            view.place(at: CGPoint(x: bounds.midX, y: bounds.midY), anchor: .center,
                       proposal: ProposedViewSize(width: bounds.width, height: bounds.height))
        }
    }
}

struct TodayView: View {
    @Environment(AppModel.self) private var model
    /// opens a thread or a post where this Today lives (a tab's stack, a column, the Mac's window)
    let open: (Route) -> Void
    /// shows the list a ring counts (Inbox, Machines) where this Today lives
    let go: (TodayPlace) -> Void
    @State private var state: TodayState
    @State private var loaded: Bool
    @State private var showWorking = false
    /// today's inbox as read so far, so a reload asks only for what's newer (one page, not every
    /// page back to midnight), and the done tasks; both read whole each new day and after a gap in events
    @State private var inboxToday: [InboxItem] = []
    @State private var closed: [BoardV1.Item] = []
    @State private var wholeAt: (day: Double, at: Date)?
    /// the day shown (its midnight): a new day loads it whole
    @State private var day = Calendar.current.startOfDay(for: .now).timeIntervalSince1970

    /// `showing`: a day to draw as it is (renders, previews), without asking core.
    init(showing: TodayState? = nil, open: @escaping (Route) -> Void, go: @escaping (TodayPlace) -> Void) {
        self.open = open
        self.go = go
        _state = State(initialValue: showing ?? TodayState())
        _loaded = State(initialValue: showing != nil)
    }

    var body: some View {
        ScrollView {
            // offline, its zeros would read as a quiet day (thread 1018); in the page, not over it,
            // which would hide the big title
            if let error = model.boardError {
                StaleBanner(failure: error) { await model.refreshBoard(); await load() }
                    .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
                    .padding(.horizontal, Space.l).padding(.top, Space.s)
            }
            TodayContent(state: state, loaded: loaded, open: open, ring: { ring in
                switch ring {
                case .needsYou: go(.needsYou)
                case .working: showWorking = true
                case .machines: go(.machines)
                }
            }, done: { item in Task { await done(item) } })
        }
        .background { TodayBackdrop() }             // a background image, if the theme has one (Backdrops.swift)
        .lookSky()
        .navigationTitle("Today")
        #if os(iOS)
        .toolbar {
            if !model.columns { ToolbarItem(placement: .topBarTrailing) { SettingsButton() } }   // the iPad's sidebar has it
        }
        #endif
        .refreshable { await load() }
        .onAppear { showKept() }
        // agents starting and finishing, as their run events say, between loads
        .onChange(of: model.liveRunsAll) { old, new in
            let changed = LiveRuns.changed(old, new)
            guard loaded, !changed.isEmpty else { return }
            var next = state
            next.working = LiveRuns.merged(state.working, with: changed)
            let midnight = Calendar.current.startOfDay(for: .now).timeIntervalSince1970
            for run in changed where run.startedAt >= midnight {
                next.today.removeAll { $0.id == run.id }
                next.today.append(run)
            }
            if next != state { withAnimation { state = next } }
        }
        .sheet(isPresented: $showWorking) {
            WorkingNowSheet(runs: state.workingNow) { route in
                showWorking = false
                open(route)
            }
        }
        // and the rest from core's events too, not every 30 s (four requests each time; ionet, thread 7376):
        // the inbox's newest when a result (✅) is posted, tasks as they close, the machines with their refresh; whole
        // again each new day and after a gap in the events
        .task { await load() }
        .task(id: day) {
            let next = Calendar.current.date(byAdding: .day, value: 1, to: Date(timeIntervalSince1970: day)) ?? .now
            try? await Task.sleep(for: .seconds(max(1, next.timeIntervalSinceNow + 1)))
            guard !Task.isCancelled else { return }
            day = Calendar.current.startOfDay(for: .now).timeIntervalSince1970
            await load()
        }
        .onChange(of: model.gaps) { _, _ in Task { await load() } }
        .onChange(of: model.resultsRev) { _, _ in if loaded { Task { await loadInbox() } } }
        .onChange(of: model.liveItems) { old, new in
            let changed = new.filter { !old.contains($0) }
            guard loaded, !changed.isEmpty else { return }
            for item in changed {
                closed.removeAll { $0.id == item.id }
                closed.append(item)                  // closedToday keeps only the tasks done today
            }
            var next = state
            next.closed = TodayState.closedToday(closed, since: day)
            if next != state { withAnimation { state = next } }
        }
        .onChange(of: model.lastStatusAt) { _, _ in
            var next = state
            next.machines = model.machines.count
            next.machinesOnline = model.machines.filter(\.online).count
            if loaded, next != state { withAnimation { state = next } }
        }
        // Needs you's list, as its events last moved it (keepNeedsYou)
        .onChange(of: model.needsYouRev) { _, _ in
            if let list = model.needsYouCache, list != state.needs { state.needs = list }
        }
        // the count moved: the list came with it (keepNeedsYou), or one was dealt with here; reloading
        // the whole page for it ran three times in the launch's first 6 s (thread 2800 [5067])
        .onChange(of: model.needsYou) { _, count in
            if let list = model.needsYouCache, list.count == count {
                if list != state.needs { state.needs = list }
            } else {
                Task { if let n = try? await model.api?.needsYou() { state.needs = n } }
            }
        }
    }

    /// Today as it was last loaded on this device, at once while it loads again (sprint, thread 6216: the Mac
    /// opens on Today, which filled in 1.6-3 s after launch, its rings and done list jumping in). Another
    /// day's lends only what isn't the day's own: what needs you and the machines.
    private func showKept() {
        guard !loaded, state == TodayState(), let kept = model.disk?.today() else { return }
        state = kept.shown(on: Calendar.current.startOfDay(for: .now).timeIntervalSince1970)
        Perf.shown("today", from: "cache")
    }

    private func load() async {
        guard let api = model.api else { return }
        if !loaded { Perf.start("today") }
        let midnight = Calendar.current.startOfDay(for: .now).timeIntervalSince1970
        // the first load is the launch's answer, asked once for the whole first screen (GET …/launch)
        if !loaded, let launch = await model.launchAnswer(), model.launchDay == midnight {
            return show(launch, midnight: midnight)
        }
        if !loaded, let cached = model.needsYouCache { state.needs = cached }
        async let needs = try? api.needsYou()
        let whole = wholeAt.map { $0.day != midnight || Date().timeIntervalSince($0.at) > 300 } ?? true
        let newest = whole ? midnight : inboxToday.map(\.message.createdAt).max() ?? midnight
        async let inbox = try? api.inbox(since: newest)
        async let tasks: [BoardV1.Item]? = whole ? await closedTasks(api) : nil
        async let working = try? api.activeRuns()
        async let recent = try? api.recentRuns(limit: 50)
        var next = state
        if let n = await needs { next.needs = n }
        if let w = await working { next.working = w }
        if let r = await recent { next.today = r.filter { $0.startedAt >= midnight } }
        let items = await inbox, done = await tasks
        if let items {
            inboxToday = whole ? items : TodayState.merged(items, into: inboxToday)
            next.done = TodayState.results(inboxToday, since: midnight)
        }
        if let done { closed = done }
        next.closed = TodayState.closedToday(closed, since: midnight)
        if whole, items != nil, done != nil { wholeAt = (midnight, Date()) }
        finish(next, midnight: midnight)
    }

    /// Today from a launch's answer: what needs you, the runs at work since midnight (the running ones
    /// too), today's results to you and the tasks closed, as `load` would have asked for them.
    private func show(_ launch: API.Launch, midnight: Double) {
        var next = state
        if let n = launch.needsYou { next.needs = n }
        if let runs = launch.runs {
            next.working = runs.filter(\.isActive)
            next.today = runs.filter { $0.startedAt >= midnight }
        }
        if let page = launch.inbox {
            inboxToday = page.items
            next.done = TodayState.results(inboxToday, since: midnight)
        }
        if let done = launch.closed { closed = done }
        next.closed = TodayState.closedToday(closed, since: midnight)
        if launch.inbox != nil, launch.closed != nil { wholeAt = (midnight, Date()) }
        finish(next, midnight: midnight)
    }

    /// The day as loaded: shown, with the machines as they are now, and kept on this device for the next launch.
    private func finish(_ next: TodayState, midnight: Double) {
        var next = next
        next.machines = model.machines.count
        next.machinesOnline = model.machines.filter(\.online).count
        if next != state {
            withAnimation(loaded ? .default : nil) { state = next }
            model.disk?.save(today: KeptToday(day: midnight, state: next))
        }
        if !loaded { Perf.end("today", "\(next.needs.count) need you") }
        loaded = true
    }

    /// Today's results since the newest one here, when one is posted: one page, not the whole day.
    private func loadInbox() async {
        guard let api = model.api else { return }
        let newest = inboxToday.map(\.message.createdAt).max() ?? day
        guard let items = try? await api.inbox(since: newest) else { return }
        inboxToday = TodayState.merged(items, into: inboxToday)
        var next = state
        next.done = TodayState.results(inboxToday, since: day)
        if next != state {
            withAnimation { state = next }
            model.disk?.save(today: KeptToday(day: day, state: next))
        }
    }

    /// Done, as on the Needs you page (James, 649 [6608]): off the page at once, then core is told; if it
    /// says no, the page loads again and it's back.
    private func done(_ item: NeedsYouItem) async {
        withAnimation { state.needs.removeAll { $0.id == item.id } }
        model.needsYouCache?.removeAll { $0.id == item.id }     // before the count, which Today follows
        model.needsYou = max(0, model.needsYou - 1)
        do {
            try await model.api?.needsYouDone(item.id)
        } catch {
            model.notice = "Couldn't mark it done: \(error.localizedDescription)"
            await load()
        }
    }

    /// Every done task, to pick today's from (core has no "closed since" filter yet).
    private func closedTasks(_ api: API) async -> [BoardV1.Item]? {
        let v1 = BoardV1(api)
        guard let ws = try? await model.workspaceID(v1) else { return nil }
        return try? await v1.allItems(.init(level: "task", category: "done"), in: ws)
    }
}

/// One thing done today: a result posted to you, or a task closed.
enum DoneEntry: Identifiable, Equatable {
    case result(InboxItem)
    case task(BoardV1.Item)

    var id: String {
        switch self {
        case .result(let i): "post_\(i.message.id)"
        case .task(let t): t.id
        }
    }

    var at: Double {
        switch self {
        case .result(let i): i.message.createdAt
        case .task(let t): TodayState.closedAt(t)
        }
    }
}

/// Today's three rings, each a button to what it counts.
enum TodayRingKind {
    case needsYou, working, machines
}

/// Today's page, without its scrolling (so renders can draw it).
struct TodayContent: View {
    let state: TodayState
    let loaded: Bool
    let open: (Route) -> Void
    var ring: (TodayRingKind) -> Void = { _ in }
    /// Done on something waiting on you (nil in renders)
    var done: ((NeedsYouItem) -> Void)? = nil
    @Environment(\.dynamicTypeSize) private var typeSize
    @State private var showAllDone = false

    var body: some View {
        VStack(alignment: .leading, spacing: Space.xl) {
            Text(Date.now.formatted(.dateTime.weekday(.wide).day().month(.wide)).uppercased())
                .font(.caption.weight(.semibold)).kerning(1).foregroundStyle(.secondary)
            rings
            if !state.needs.isEmpty { waiting }
            if !state.doneToday.isEmpty { doneToday }
            if loaded && state.needs.isEmpty && state.doneToday.isEmpty {
                Text("Nothing's waiting on you.").font(.subheadline).foregroundStyle(.secondary)
            }
        }
        .padding(.horizontal, Space.l).padding(.vertical, Space.m)
        .frame(maxWidth: 640, alignment: .leading)
        .frame(maxWidth: .infinity)
    }

    @ViewBuilder private var rings: some View {
        let layout = typeSize.isAccessibilitySize ? AnyLayout(VStackLayout(spacing: Space.l)) : AnyLayout(HStackLayout(alignment: .top, spacing: Space.l))
        layout {
            Button { ring(.needsYou) } label: {
                TodayRing(value: state.needs.count, fill: state.needs.isEmpty ? 0 : min(1, Double(state.needs.count) / 3),
                          tone: Tone.needsYou, title: "Needs you", detail: state.needsDetail)
            }
            .accessibilityHint("Opens Inbox")
            Button { ring(.working) } label: {
                TodayRing(value: state.busy, of: state.agentsToday > 0 ? state.agentsToday : nil,
                          fill: state.agentsToday > 0 ? Double(state.busy) / Double(state.agentsToday) : 0,
                          tone: Tone.working, title: "Agents at work",
                          detail: state.busy == 0 ? "none right now" : "\(state.busy) busy")
            }
            .accessibilityHint("Shows who's working")
            Button { ring(.machines) } label: {
                TodayRing(value: state.machinesOnline, of: state.machines > 0 ? state.machines : nil,
                          fill: state.machines > 0 ? Double(state.machinesOnline) / Double(state.machines) : 0,
                          tone: Tone.done, title: "Machines",
                          detail: state.machines == 0 ? "none yet" : "\(state.machinesOnline) of \(state.machines) online")
            }
            .accessibilityHint("Opens Machines")
        }
        .buttonStyle(.plain)
    }

    private var waiting: some View {
        VStack(alignment: .leading, spacing: Space.m) {
            Text("Waiting on you").font(.headline)
            ForEach(state.needs.prefix(3)) { item in
                Button { open(.thread(item.thread.id, focus: item.message.id)) } label: {
                    NeedsYouRow(item: item)
                        .padding(Space.m)
                        .background(LookSurface(), in: RoundedRectangle(cornerRadius: Radius.card))
                }
                .buttonStyle(.plain)
                // Done as on the Needs you page (James, 649 [6608]): right-click or a long press, and a swipe on iOS
                .contextMenu {
                    if let done { Button { done(item) } label: { Label("Done", systemImage: "checkmark") } }
                }
                .accessibilityAction(named: "Done") { done?(item) }
                #if os(iOS)
                .modifier(SwipeToDone(on: done != nil) { done?(item) })
                #endif
            }
        }
    }

    private var doneToday: some View {
        let all = state.doneToday
        return VStack(alignment: .leading, spacing: Space.s) {
            HStack {
                Text("Done today").font(.headline)
                Spacer()
                Text("\(all.count)").font(.subheadline.monospacedDigit()).foregroundStyle(.secondary)
            }
            ForEach(showAllDone ? all : Array(all.prefix(5))) { entry in
                switch entry {
                case .result(let item):
                    Button {
                        if let thread = item.threadId ?? item.message.threadId { open(.thread(thread, focus: item.message.id)) }
                    } label: { TodayDoneRow(item: item) }
                    .buttonStyle(.plain)
                case .task(let task):
                    Button { open(.item(task.id)) } label: { TodayClosedRow(task: task) }
                        .buttonStyle(.plain)
                }
            }
            if all.count > 5 {
                Button(showAllDone ? "Show fewer" : "Show all \(all.count)") { withAnimation(.snappy) { showAllDone.toggle() } }
                    .font(.subheadline.weight(.semibold)).foregroundStyle(Tone.new)
                    .frame(minHeight: 44)
                    .hoverTarget()
            }
        }
    }
}

/// A card swiped left for Done, as the Needs you list's rows are (James, 649 [6608]): Today's cards sit in a
/// scroll view, not a list, so it's drawn here. Sideways drags only, beside the page's scrolling; a green
/// tick shows behind as it goes. Past `goes`, it slides off and is done; short of it, it springs back.
struct SwipeToDone: ViewModifier {
    var on = true
    let done: () -> Void
    @State private var dx: CGFloat = 0
    @State private var sideways: Bool?
    @State private var width: CGFloat = 1

    /// Swiped far enough (`moved` and where it was headed, `flung`, both left as negative): two fifths of the
    /// card, or a flick headed past four fifths.
    static func goes(moved: CGFloat, flung: CGFloat, width: CGFloat) -> Bool {
        -moved > width * 0.4 || (-flung > width * 0.8 && -moved > 24)
    }

    func body(content: Content) -> some View {
        content
            .offset(x: dx)
            .background(alignment: .trailing) {
                if dx < 0 {
                    RoundedRectangle(cornerRadius: Radius.card).fill(Tone.done)
                        .overlay(alignment: .trailing) {
                            Image(systemName: "checkmark").font(.title3.weight(.semibold)).foregroundStyle(.white)
                                .padding(.trailing, Space.l)
                        }
                        .accessibilityHidden(true)
                }
            }
            .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { width = max(1, $0) }
            .simultaneousGesture(DragGesture(minimumDistance: 12)
                .onChanged { v in
                    guard on else { return }
                    if sideways == nil { sideways = abs(v.translation.width) > abs(v.translation.height) * 1.5 }
                    if sideways == true { dx = min(0, v.translation.width) }
                }
                .onEnded { v in
                    defer { sideways = nil }
                    guard on, sideways == true else { return }
                    if Self.goes(moved: v.translation.width, flung: v.predictedEndTranslation.width, width: width) {
                        withAnimation(.easeOut(duration: 0.18)) { dx = -width - 40 }
                        Task {
                            try? await Task.sleep(for: .milliseconds(180))
                            done()
                            dx = 0
                        }
                    } else {
                        withAnimation(.snappy(duration: 0.25)) { dx = 0 }
                    }
                })
    }
}

/// One result done today, on one line: the agent's face, what it did, and when.
struct TodayDoneRow: View {
    let item: InboxItem

    var body: some View {
        let m = item.message
        HStack(spacing: Space.m) {
            Avatar(member: m.author, size: 28)
            Text(TodayState.headline(m.body)).font(.subheadline).lineLimit(1)
            Spacer(minLength: Space.s)
            Text(Date(timeIntervalSince1970: m.createdAt).formatted(date: .omitted, time: .shortened))
                .font(.caption.monospacedDigit()).foregroundStyle(.secondary)
        }
        .padding(.vertical, Space.xs)
        .contentShape(Rectangle())
        .accessibilityElement(children: .combine)
    }
}

/// A task closed today, on one line: a green tick, its ref and title, who owned it, and when.
struct TodayClosedRow: View {
    @Environment(AppModel.self) private var model
    let task: BoardV1.Item

    var body: some View {
        HStack(spacing: Space.m) {
            Image(systemName: "checkmark.circle.fill").font(.system(size: 22)).foregroundStyle(Tone.done)
                .frame(width: 28, height: 28)
            Text([task.ref, task.title].compactMap { $0 }.joined(separator: " · ")).font(.subheadline).lineLimit(1)
            Spacer(minLength: Space.s)
            if let owner = task.owner { Avatar(member: model.members.first { $0.handle == owner }, size: 20) }
            Text(Date(timeIntervalSince1970: TodayState.closedAt(task)).formatted(date: .omitted, time: .shortened))
                .font(.caption.monospacedDigit()).foregroundStyle(.secondary)
        }
        .padding(.vertical, Space.xs)
        .contentShape(Rectangle())
        .accessibilityElement(children: .combine)
        .accessibilityLabel("Closed \(task.ref ?? ""): \(task.title)")
    }
}

/// Who's working now (the Agents at work ring): each agent with what it's doing and for how long,
/// opening the thread it's working in.
struct WorkingNowSheet: View {
    @Environment(AppModel.self) private var model
    @Environment(\.dismiss) private var dismiss
    let runs: [AgentRun]
    let open: (Route) -> Void

    var body: some View {
        NavigationStack {
            List {
                if runs.isEmpty {
                    Text("No one's working right now.").foregroundStyle(.secondary)
                }
                ForEach(runs) { run in
                    Button {
                        if let thread = run.threadId { open(.thread(thread, focus: run.triggerMessageId)) }
                    } label: {
                        HStack(spacing: Space.m) {
                            Avatar(member: model.members.first { $0.handle == run.handle }, size: 34)
                            VStack(alignment: .leading, spacing: 2) {
                                Text(run.name).font(.body.weight(.semibold)).lineLimit(1)
                                Text(run.headline).font(.subheadline).foregroundStyle(.secondary).lineLimit(2)
                            }
                            Spacer(minLength: Space.s)
                            Text(run.detail).font(.caption.monospacedDigit()).foregroundStyle(.secondary)
                        }
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .disabled(run.threadId == nil)
                }
            }
            .navigationTitle("Agents at work")
            #if os(iOS)
            .navigationBarTitleDisplayMode(.inline)
            #endif
            .toolbar { ToolbarItem(placement: .confirmationAction) { Button("Done") { dismiss() } } }
        }
        #if os(macOS)
        .frame(minWidth: 420, minHeight: 360)
        #endif
    }
}

#if os(iOS)
extension AppModel {
    /// A ring's list: the Inbox or Machines tab, or that sidebar row on the iPad.
    func go(to place: TodayPlace) {
        if columns {
            sidebarPick = place == .needsYou ? .inbox : .machines
        } else {
            tab = place == .needsYou ? .inbox : .mac
        }
    }
}
#endif
