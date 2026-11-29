import SwiftUI
import XCTest
#if os(macOS)
@testable import Message_Board
#else
@testable import MessageBoard
#endif

// Today as it was drawn before it was made of sections (main 01a9c587), frozen here as the "before" of
// James's rule (channel 7945 [7955]): Today keeps its look. TodayLookTests draws the same day with these and
// with today's sections, and they must match. Copied as they were, each named …Before; nothing here is
// the app's any more. TodayFake makes the sections core would send for a TodayStateBefore.
// Brand v2 (MB-800) changed Today's look on purpose, so it's mirrored here: Geist (the rings' numbers in its large
// title, the date and section titles as section labels, times in Geist Mono), Waiting on you's cards lit
// (LitCardBefore, as NeedsYouLit), and a decision in Needs you's red.

struct TodayStateBefore: Equatable, Codable {
    var needs: [NeedsYouItem] = []
    var working: [AgentRun] = []        // running now
    var today: [AgentRun] = []          // started since midnight, running or done
    var machinesOnline = 0
    var machines = 0
    var done: [InboxItem] = []          // today's results to you (✅), newest first
    var closed: [BoardV1.Item] = []     // tasks closed today, newest first

    /// Today's results and closed tasks together, newest first.
    var doneToday: [DoneEntryBefore] {
        (done.map(DoneEntryBefore.result) + closed.map(DoneEntryBefore.task)).sorted { $0.at > $1.at }
    }

    /// "decision, question", "2 decisions, 1 request", or "nothing"
    var needsDetail: String {
        // as core words it since MB-849: requests and questions are Asked's ring, so the rest are runs that are stuck
        let decisions = needs.filter(\.isDecision).count
        let counts = [(decisions, "decision"), (needs.count - decisions, "stuck run")].filter { $0.0 > 0 }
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
        item.closedAt?.timeIntervalSince1970 ?? 0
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
struct TodayRingBefore: View {
    let value: Int
    var of: Int? = nil
    let fill: Double
    let tone: Color
    let title: String
    let detail: String
    @Environment(\.dynamicTypeSize) private var typeSize

    var body: some View {
        VStack(spacing: Space.xs) {
            RingSquareBefore(most: ringSize) {
                ZStack {
                    DotRing(fill: fill, tone: tone)           // its 24 dots since brand v1 (channel 7991 [8906])
                    (Text("\(value)") + Text(of.map { "/\($0)" } ?? "").font(.title3).foregroundStyle(.secondary))
                        .font(.largeTitle.weight(.regular).monospacedDigit())
                        .minimumScaleFactor(0.5).lineLimit(1).padding(Space.m + Self.line / 2)
                }
            }
            VStack(spacing: 2) {
                Text(title).font(.subheadline.weight(.semibold)).multilineTextAlignment(.center)
                Text(detail).font(.caption).foregroundStyle(.secondary).multilineTextAlignment(.center)
            }
            // A deliberate change to this frozen copy (MB-1004): a ring's line keeps its words, on two lines if it must
            // (9219645a, MB-626). Without it an iPhone 17 Pro at the largest text cut "1 decision, 3 stuck runs" to one line.
            .fixedSize(horizontal: false, vertical: true)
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
struct RingSquareBefore: Layout {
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

/// One thing done today: a result posted to you, or a task closed.
enum DoneEntryBefore: Identifiable, Equatable {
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
        case .task(let t): TodayStateBefore.closedAt(t)
        }
    }
}

/// Today's three rings, each a button to what it counts (four while waiting since MB-849: Asked).
enum TodayRingKindBefore {
    case needsYou, asked, working, machines
}

/// Today's page, without its scrolling (so renders can draw it).
struct TodayContentBefore: View {
    let state: TodayStateBefore
    let loaded: Bool
    let open: (Route) -> Void
    var ring: (TodayRingKindBefore) -> Void = { _ in }
    /// Done on something waiting on you (nil in renders)
    var done: ((NeedsYouItem) -> Void)? = nil
    @Environment(\.dynamicTypeSize) private var typeSize
    @State private var showAllDone = false

    var body: some View {
        VStack(alignment: .leading, spacing: Space.xl) {
            Text(Date.now.formatted(.dateTime.weekday(.wide).day().month(.wide)).uppercased())
                .typeStyle(.label).foregroundStyle(.secondary)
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
                TodayRingBefore(value: state.needs.count, fill: state.needs.isEmpty ? 0 : min(1, Double(state.needs.count) / 3),
                          tone: Tone.needsYou, title: "Needs you", detail: state.needsDetail)
            }
            .accessibilityHint("Opens Inbox")
            // A deliberate change to this frozen copy (MB-849): while nothing's known, Today waits with core's four
            // rings, Asked second and "Agents" ("Agents at work" no longer fits four across an iPhone), so the row
            // doesn't jump when the page lands. Loaded days keep their three here.
            if !loaded {
                Button { ring(.asked) } label: {
                    TodayRingBefore(value: 0, fill: 0, tone: Tone.warm, title: "Asked", detail: "nothing")
                }
                .accessibilityHint("Opens what's asked of you, in Inbox")
            }
            Button { ring(.working) } label: {
                TodayRingBefore(value: state.busy, of: state.agentsToday > 0 ? state.agentsToday : nil,
                          fill: state.agentsToday > 0 ? Double(state.busy) / Double(state.agentsToday) : 0,
                          tone: Tone.working, title: loaded ? "Agents at work" : "Agents",   // waiting: core's four-ring word (MB-849)
                          detail: state.busy == 0 ? "none right now" : "\(state.busy) busy")
            }
            .accessibilityHint("Shows who's working")
            Button { ring(.machines) } label: {
                TodayRingBefore(value: state.machinesOnline, of: state.machines > 0 ? state.machines : nil,
                          fill: state.machines > 0 ? Double(state.machinesOnline) / Double(state.machines) : 0,
                          tone: Tone.done, title: "Nodes",                 // core counts nodes now (649 [15908])
                          detail: state.machines == 0 ? "none yet" : "\(state.machinesOnline) of \(state.machines) online")
            }
            .accessibilityHint("Opens Machines")
        }
        .buttonStyle(.plain)
    }

    private var waiting: some View {
        VStack(alignment: .leading, spacing: Space.m) {
            Text("Waiting on you").typeStyle(.label)
            ForEach(state.needs.prefix(3)) { item in
                Button { open(.channel(item.channel.id, focus: item.message.id)) } label: {
                    NeedsYouRowBefore(item: item)
                        .padding(Space.m)
                        .background { LitCardBefore() }
                }
                .buttonStyle(.plain)
                // Done as on the Needs you page (James, 649 [6608]): right-click or a long press, and a swipe on iOS
                .contextMenu {
                    if let done { Button { done(item) } label: { Label("Done", systemImage: "checkmark") } }
                }
                .accessibilityAction(named: "Done") { done?(item) }
                #if os(iOS)
                .modifier(SwipeToDoneBefore(on: done != nil) { done?(item) })
                #endif
            }
        }
    }

    private var doneToday: some View {
        let all = state.doneToday
        return VStack(alignment: .leading, spacing: Space.s) {
            HStack {
                Text("Done today").typeStyle(.label)
                Spacer()
                Text("\(all.count)").font(.subheadline.monospacedDigit()).foregroundStyle(.secondary)
            }
            ForEach(showAllDone ? all : Array(all.prefix(5))) { entry in
                switch entry {
                case .result(let item):
                    Button {
                        open(.channel(item.message.channelId, focus: item.message.id))
                    } label: { TodayDoneRowBefore(item: item) }
                    .buttonStyle(.plain)
                case .task(let task):
                    Button { open(.item(task.id)) } label: { TodayClosedRowBefore(task: task) }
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

/// A Waiting on you card's ground, lit (brand v2): Needs you's tint and edge, as NeedsYouLit draws it.
struct LitCardBefore: View {
    var body: some View {
        let shape = RoundedRectangle(cornerRadius: Radius.card, style: .continuous)
        shape.fill(Tone.needsYou.opacity(Fill.needsCard))
            .overlay(shape.strokeBorder(Tone.needsYou.opacity(Fill.needsEdge)))
    }
}

/// A card swiped left for Done, as the Needs you list's rows are (James, 649 [6608]): Today's cards sit in a
/// scroll view, not a list, so it's drawn here. Sideways drags only, beside the page's scrolling; a green
/// tick shows behind as it goes. Past `goes`, it slides off and is done; short of it, it springs back.
struct SwipeToDoneBefore: ViewModifier {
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
struct TodayDoneRowBefore: View {
    let item: InboxItem

    var body: some View {
        let m = item.message
        HStack(spacing: Space.m) {
            Avatar(member: m.author, size: 28)
            Text(TodayStateBefore.headline(m.body)).font(.subheadline).lineLimit(1)
            Spacer(minLength: Space.s)
            Text(Date(timeIntervalSince1970: m.createdAt).formatted(date: .omitted, time: .shortened))
                .font(.mono(.caption)).foregroundStyle(.secondary)
        }
        .padding(.vertical, Space.xs)
        .contentShape(Rectangle())
        .accessibilityElement(children: .combine)
    }
}

/// A task closed today, on one line: a green tick, its ref and title, who owned it, and when.
struct TodayClosedRowBefore: View {
    @Environment(AppModel.self) private var model
    let task: BoardV1.Item

    var body: some View {
        HStack(spacing: Space.m) {
            Image(systemName: "checkmark.circle.fill").font(.system(size: 22)).foregroundStyle(Tone.done)
                .frame(width: 28, height: 28)
            Text([task.ref, task.title].compactMap { $0 }.joined(separator: " · ")).font(.subheadline).lineLimit(1)
            Spacer(minLength: Space.s)
            if let owner = task.ownerHandle { Avatar(member: model.members.first { $0.handle == owner }, size: 20) }
            Text(Date(timeIntervalSince1970: TodayStateBefore.closedAt(task)).formatted(date: .omitted, time: .shortened))
                .font(.mono(.caption)).foregroundStyle(.secondary)
        }
        .padding(.vertical, Space.xs)
        .contentShape(Rectangle())
        .accessibilityElement(children: .combine)
        .accessibilityLabel("Closed \(task.ref ?? ""): \(task.title)")
    }
}

/// One thing waiting on you: a decision (the hand) or a question, where, who asked and what.
struct NeedsYouRowBefore: View {
    @Environment(AppModel.self) private var model
    @Environment(\.dynamicTypeSize) private var typeSize
    let item: NeedsYouItem

    var body: some View {
        let m = item.message
        HStack(alignment: .top, spacing: 10) {
            Avatar(member: m.author, size: avatarSize)
            VStack(alignment: .leading, spacing: Space.xs) {
                if typeSize.isAccessibilitySize {     // the largest sizes: what and where, then when
                    (Text(Image(systemName: icon)).foregroundStyle(tint)
                     + Text(" " + item.label).fontWeight(.semibold)
                     + Text(" " + where_))
                        .font(.caption).foregroundStyle(.secondary)
                    Text(Fmt.ago(m.createdAt)).font(.mono(.caption)).foregroundStyle(.secondary)
                } else {
                    HStack(spacing: 5) {
                        Image(systemName: icon).font(.caption2).foregroundStyle(tint)
                        Text(item.label).font(.caption.weight(.semibold))
                            .foregroundStyle(.secondary)
                        Text(where_).font(.caption).foregroundStyle(.secondary).lineLimit(1)
                        Spacer(minLength: 4)
                        Text(Fmt.ago(m.createdAt)).font(.mono(.caption)).foregroundStyle(.secondary)
                    }
                }
                Text(item.channel.title ?? "Channel \(item.channel.id)").fontWeight(.semibold)
                    .lineLimit(typeSize.isAccessibilitySize ? 2 : 1)
                (Text(m.author?.name ?? "Someone").fontWeight(.medium)
                 + Text("  ") + Text(MessageText.attributed(PostLinks.shorten(m.body), me: model.me?.handle)).foregroundStyle(.secondary))   // @you red (brand v2)
                    .font(.subheadline).lineLimit(typeSize.isAccessibilitySize ? 4 : 2)
                if let d = m.decision {
                    Text(d.options.enumerated().map { "\($0.offset + 1). \($0.element)" }.joined(separator: "   "))
                        .font(.caption).foregroundStyle(.secondary).lineLimit(1)
                }
            }
        }
        .padding(.vertical, 4)
        .accessibilityElement(children: .combine)
    }

    #if os(macOS)
    private let avatarSize: CGFloat = 28
    #else
    private let avatarSize: CGFloat = 34               // the Inbox's rows, so the columns line up
    #endif

    private var icon: String { item.isDecision ? "hand.point.up.left.fill" : item.isRequest ? "hand.raised.fill" : "questionmark.bubble.fill" }
    private var tint: Color { Tone.needsYou }                  // a decision waits on you too (brand v2)

    private var where_: String { item.channel.isDM ? "· DM" : "" }
}
