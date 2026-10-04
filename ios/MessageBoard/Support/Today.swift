import SwiftUI

// Today (James, thread 649 [1987]; Pulse and Dawn, [1971]-[1983]): the first thing the apps show,
// a glance at how the board is doing. Three rings like Oura's (what needs you, agents at work,
// machines online), one plain sentence, the day so far, and what's waiting on you, answered here.
// A tab on the iPhone, the top of the sidebar on the iPad and the Mac. Shared with the Mac.

/// What Today shows, worked out from what core says (pure, so tests can check the words).
struct TodayState: Equatable {
    var needs: [NeedsYouItem] = []
    var working: [AgentRun] = []        // running now
    var today: [AgentRun] = []          // started since midnight, running or done
    var machinesOnline = 0
    var machines = 0
    var events: [InboxItem] = []        // today's posts to you, newest first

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

    /// "Shipwright and Boardsmith are working; one decision is waiting on you."
    var sentence: String {
        var seen = Set<String>()
        let names = Self.names(working.map(\.name).filter { seen.insert($0).inserted })
        let who = names.map { "\($0) \(busy == 1 ? "is" : "are") working" } ?? "No one's working right now"
        let what: String
        switch needs.count {
        case 0: what = "nothing is waiting on you"
        case 1: what = needs[0].isDecision ? "one decision is waiting on you" : "one question is waiting on you"
        default: what = "\(needs.count) things are waiting on you"
        }
        let down = machines - machinesOnline
        let machinesNote = down > 0 ? " \(down == 1 ? "One machine is" : "\(down) machines are") offline." : ""
        return "\(who); \(what).\(machinesNote)"
    }

    static func count(_ n: Int, _ noun: String) -> String { "\(n) \(noun)\(n == 1 ? "" : "s")" }

    /// "Shipwright", "Shipwright and Boardsmith", "Shipwright, Boardsmith and 2 others"
    static func names(_ list: [String]) -> String? {
        switch list.count {
        case 0: return nil
        case 1: return list[0]
        case 2: return "\(list[0]) and \(list[1])"
        default: return "\(list[0]), \(list[1]) and \(count(list.count - 2, "other"))"
        }
    }

    /// A post's first line as a timeline entry: no ✅, no @mentions or markdown.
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
    @Environment(\.colorScheme) private var scheme
    @Environment(\.dynamicTypeSize) private var typeSize

    var body: some View {
        VStack(spacing: Space.s) {
            ZStack {
                Circle().stroke(Sky.of(scheme).track, lineWidth: 7)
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
    @State private var state: TodayState
    @State private var loaded: Bool

    /// `showing`: a day to draw as it is (renders, previews), without asking core.
    init(showing: TodayState? = nil, open: @escaping (Route) -> Void) {
        self.open = open
        _state = State(initialValue: showing ?? TodayState())
        _loaded = State(initialValue: showing != nil)
    }

    var body: some View {
        ScrollView {
            TodayContent(state: state, loaded: loaded, open: open)
        }
        .lookSky()
        .navigationTitle("Today")
        #if os(iOS)
        .toolbar { ToolbarItem(placement: .topBarTrailing) { SettingsButton() } }
        #endif
        .refreshable { await load() }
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
        async let inbox = try? api.inbox(limit: 60)
        async let working = try? api.activeRuns()
        async let recent = try? api.recentRuns(limit: 50)
        var next = state
        let midnight = Calendar.current.startOfDay(for: .now).timeIntervalSince1970
        if let n = await needs { next.needs = n }
        if let w = await working { next.working = w }
        if let r = await recent { next.today = r.filter { $0.startedAt >= midnight } }
        if let page = await inbox { next.events = page.items.filter { $0.message.createdAt >= midnight } }
        next.machines = model.machines.count
        next.machinesOnline = model.machines.filter(\.online).count
        if next != state { withAnimation(loaded ? .default : nil) { state = next } }
        loaded = true
    }
}

/// Today's page, without its scrolling (so renders can draw it).
struct TodayContent: View {
    let state: TodayState
    let loaded: Bool
    let open: (Route) -> Void
    @Environment(\.dynamicTypeSize) private var typeSize

    var body: some View {
        VStack(alignment: .leading, spacing: Space.xl) {
            Text(Date.now.formatted(.dateTime.weekday(.wide).day().month(.wide)).uppercased())
                .font(.caption.weight(.semibold)).kerning(1).foregroundStyle(.secondary)
            rings
            Text(state.sentence)
                .font(.title3).fixedSize(horizontal: false, vertical: true)
                .opacity(loaded ? 1 : 0)
            if !state.events.isEmpty { soFar }
            if !state.needs.isEmpty { waiting }
        }
        .padding(.horizontal, Space.l).padding(.vertical, Space.m)
        .frame(maxWidth: 640, alignment: .leading)
        .frame(maxWidth: .infinity)
    }

    @ViewBuilder private var rings: some View {
        let layout = typeSize.isAccessibilitySize ? AnyLayout(VStackLayout(spacing: Space.l)) : AnyLayout(HStackLayout(alignment: .top))
        layout {
            TodayRing(value: state.needs.count, fill: state.needs.isEmpty ? 0 : min(1, Double(state.needs.count) / 3),
                      tone: Tone.needsYou, title: "Needs you", detail: state.needsDetail)
            TodayRing(value: state.busy, of: state.agentsToday > 0 ? state.agentsToday : nil,
                      fill: state.agentsToday > 0 ? Double(state.busy) / Double(state.agentsToday) : 0,
                      tone: Tone.working, title: "Agents at work",
                      detail: state.busy == 0 ? "none right now" : "\(state.busy) busy")
            TodayRing(value: state.machinesOnline, of: state.machines > 0 ? state.machines : nil,
                      fill: state.machines > 0 ? Double(state.machinesOnline) / Double(state.machines) : 0,
                      tone: Tone.done, title: "Machines",
                      detail: state.machines == 0 ? "none yet" : "\(state.machinesOnline) of \(state.machines) online")
        }
    }

    private var soFar: some View {
        VStack(alignment: .leading, spacing: Space.m) {
            Text("So far today").font(.headline)
            ForEach(state.events.prefix(6)) { item in
                Button {
                    if let thread = item.threadId ?? item.message.threadId { open(.thread(thread, focus: item.message.id)) }
                } label: { TodayEventRow(item: item) }
                .buttonStyle(.plain)
            }
        }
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
}

/// One line of the day so far: when, a mark (✅ done, a decision, or what it was), what, and who where.
struct TodayEventRow: View {
    let item: InboxItem

    var body: some View {
        let m = item.message
        let done = m.body.hasPrefix("✅")
        HStack(alignment: .firstTextBaseline, spacing: Space.m) {
            Text(Date(timeIntervalSince1970: m.createdAt).formatted(date: .omitted, time: .shortened))
                .font(.caption.monospacedDigit()).foregroundStyle(.secondary)
                .frame(minWidth: 44, alignment: .leading)
            Image(systemName: done ? "checkmark.circle.fill" : m.decision != nil ? "arrow.triangle.branch" : "bubble.left.fill")
                .foregroundStyle(done ? Tone.done : m.decision != nil ? Tone.warm : Tone.new)
                .accessibilityLabel(done ? "Done:" : m.decision != nil ? "Decision:" : "")
            VStack(alignment: .leading, spacing: 2) {
                Text(TodayState.headline(m.body)).font(.body).lineLimit(2)
                Text([m.author?.name, item.threadTitle].compactMap { $0 }.joined(separator: " · "))
                    .font(.caption).foregroundStyle(.secondary).lineLimit(1)
            }
            Spacer(minLength: 0)
        }
        .contentShape(Rectangle())
    }
}
