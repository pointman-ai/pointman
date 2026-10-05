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
struct TodayState: Equatable {
    var needs: [NeedsYouItem] = []
    var working: [AgentRun] = []        // running now
    var today: [AgentRun] = []          // started since midnight, running or done
    var machinesOnline = 0
    var machines = 0
    var done: [InboxItem] = []          // today's ✅ results, newest first

    /// "decision, question", "2 decisions", or "nothing"
    var needsDetail: String {
        let decisions = needs.filter(\.isDecision).count, questions = needs.count - decisions
        switch (decisions, questions) {
        case (0, 0): return "nothing"
        case (1, 1): return "decision, question"
        default:
            return [decisions > 0 ? Self.count(decisions, "decision") : nil,
                    questions > 0 ? Self.count(questions, "question") : nil].compactMap { $0 }.joined(separator: ", ")
        }
    }

    /// Agents at work now, of those that worked today.
    var busy: Int { Set(working.map(\.handle)).count }
    var agentsToday: Int { Set((today + working).map(\.handle)).count }

    /// One run per agent at work, newest first.
    var workingNow: [AgentRun] {
        var seen = Set<String>()
        return working.sorted { $0.startedAt > $1.startedAt }.filter { seen.insert($0.handle).inserted }
    }

    /// Today's posts to you that are results (✅), newest first.
    static func results(_ items: [InboxItem], since midnight: Double) -> [InboxItem] {
        items.filter { $0.message.createdAt >= midnight && $0.message.body.hasPrefix("✅") }
            .sorted { $0.message.createdAt > $1.message.createdAt }
    }

    static func count(_ n: Int, _ noun: String) -> String { "\(n) \(noun)\(n == 1 ? "" : "s")" }

    /// A post's first line as a line of its own: no ✅, no @mentions or markdown.
    static func headline(_ body: String) -> String {
        let first = GitHubLinks.shorten(body.split(separator: "\n").first.map(String.init) ?? body)
        let plain = first.replacingOccurrences(of: #"\*\*|__|`|^#+\s*|✅\s*"#, with: "", options: .regularExpression)
            .replacingOccurrences(of: #"@[A-Za-z0-9_-]+[\s,:]*"#, with: "", options: .regularExpression)
        var words = plain.trimmingCharacters(in: .whitespacesAndNewlines)
        while let c = words.first, ",:;.-–".contains(c) { words = String(words.dropFirst()).trimmingCharacters(in: .whitespaces) }
        if words.isEmpty { words = first }
        return words.count > 80 ? String(words.prefix(79)) + "…" : words
    }
}

/// One of Today's rings: a big number, a ring filled by how much, a name and a line.
struct TodayRing: View {
    let value: Int
    var of: Int? = nil
    let fill: Double
    let tone: Color
    let title: String
    let detail: String
    @Environment(\.dynamicTypeSize) private var typeSize

    var body: some View {
        VStack(spacing: Space.s) {
            ZStack {
                Circle().stroke(LookTrack(), lineWidth: 7)
                Circle().trim(from: 0, to: max(0.001, min(1, fill)))
                    .stroke(tone, style: StrokeStyle(lineWidth: 7, lineCap: .round))
                    .rotationEffect(.degrees(-90))
                (Text("\(value)") + Text(of.map { "/\($0)" } ?? "").font(.system(.title3, design: .rounded)).foregroundStyle(.secondary))
                    .font(.system(size: 40, weight: .light, design: .rounded).monospacedDigit())
                    .minimumScaleFactor(0.5).lineLimit(1).padding(Space.m)
            }
            .frame(width: ringSize, height: ringSize)
            VStack(spacing: 2) {
                Text(title).font(.subheadline.weight(.semibold)).multilineTextAlignment(.center)
                Text(detail).font(.caption).foregroundStyle(.secondary).multilineTextAlignment(.center)
            }
        }
        .frame(maxWidth: .infinity)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("\(title): \(value)\(of.map { " of \($0)" } ?? ""), \(detail)")
    }

    private var ringSize: CGFloat { typeSize.isAccessibilitySize ? 120 : 92 }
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
            })
        }
        .background { TodayBackdrop() }             // a background image, if the theme has one (Backdrops.swift)
        .lookSky()
        .navigationTitle("Today")
        #if os(iOS)
        .toolbar { ToolbarItem(placement: .topBarTrailing) { SettingsButton() } }
        #endif
        .refreshable { await load() }
        .sheet(isPresented: $showWorking) {
            WorkingNowSheet(runs: state.workingNow) { route in
                showWorking = false
                open(route)
            }
        }
        .task(id: model.needsYou) {
            while !Task.isCancelled {
                await load()
                try? await Task.sleep(for: .seconds(30))
            }
        }
    }

    private func load() async {
        guard let api = model.api else { return }
        if !loaded, let cached = model.needsYouCache { state.needs = cached }
        async let needs = try? api.needsYou()
        async let inbox = try? api.inbox(limit: 100)
        async let working = try? api.activeRuns()
        async let recent = try? api.recentRuns(limit: 50)
        var next = state
        let midnight = Calendar.current.startOfDay(for: .now).timeIntervalSince1970
        if let n = await needs { next.needs = n }
        if let w = await working { next.working = w }
        if let r = await recent { next.today = r.filter { $0.startedAt >= midnight } }
        if let page = await inbox { next.done = TodayState.results(page.items, since: midnight) }
        next.machines = model.machines.count
        next.machinesOnline = model.machines.filter(\.online).count
        if next != state { withAnimation(loaded ? .default : nil) { state = next } }
        loaded = true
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
    @Environment(\.dynamicTypeSize) private var typeSize

    var body: some View {
        VStack(alignment: .leading, spacing: Space.xl) {
            Text(Date.now.formatted(.dateTime.weekday(.wide).day().month(.wide)).uppercased())
                .font(.caption.weight(.semibold)).kerning(1).foregroundStyle(.secondary)
            rings
            if !state.needs.isEmpty { waiting }
            if !state.done.isEmpty { doneToday }
            if loaded && state.needs.isEmpty && state.done.isEmpty {
                Text("Nothing's waiting on you.").font(.subheadline).foregroundStyle(.secondary)
            }
        }
        .padding(.horizontal, Space.l).padding(.vertical, Space.m)
        .frame(maxWidth: 640, alignment: .leading)
        .frame(maxWidth: .infinity)
    }

    @ViewBuilder private var rings: some View {
        let layout = typeSize.isAccessibilitySize ? AnyLayout(VStackLayout(spacing: Space.l)) : AnyLayout(HStackLayout(alignment: .top))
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
            }
        }
    }

    private var doneToday: some View {
        VStack(alignment: .leading, spacing: Space.s) {
            Text("Done today").font(.headline)
            ForEach(state.done.prefix(5)) { item in
                Button {
                    if let thread = item.threadId ?? item.message.threadId { open(.thread(thread, focus: item.message.id)) }
                } label: { TodayDoneRow(item: item) }
                .buttonStyle(.plain)
            }
        }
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
