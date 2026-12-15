import SwiftUI

/// What's going on in a channel, from core (`status` on a channel's read, MB-101; channel 2484 [2575]):
/// a line for each agent at work in it or owing it something, so nobody has to ask "still running?".
/// A run keeps its own row with Stop (WorkingRow), which turns warm when its line says it's gone quiet
/// or its machine is offline; everything else (waiting on someone, a promise passed) is one short line.
struct StatusLine: Codable, Hashable, Identifiable {
    let handle: String
    let name: String
    /// working | quiet (a run with nothing for 15 min: maybe stuck) | waiting | overdue | offline
    let state: String
    /// working or quiet: the run's activity
    var doing: String? = nil
    /// when this state began
    let since: Double
    var lastActiveAt: Double? = nil
    /// the names of whoever it's waiting for
    var waitingOn: [String] = []
    /// and their handles, in the same order: each name in its line opens their profile (MB-610)
    var waitingOnHandles: [String]? = nil
    /// when it said it would report
    var expectBy: Double? = nil
    var run: Int? = nil
    /// the channel it's working in, when that's another one (an open item's owner and doers show in
    /// the item's channel wherever they are)
    var channel: Int? = nil
    /// waiting or overdue: the post that set it (MB-1124), cited at its end as [N] and opening it
    var post: Int? = nil
    var id: String { handle }

    /// someone may need to look: stuck, late, or its machine gone
    var warm: Bool { state == "quiet" || state == "overdue" || state == "offline" }

    /// "waiting for Gantt since 06:28 · [2578]", "quiet for 25 min: may be stuck"; `machine` names the one gone offline,
    /// `spoken` says the post as "post 2578"
    func words(now: Double = Date().timeIntervalSince1970, machine: String? = nil, spoken: Bool = false) -> String {
        let cite = post.map { spoken ? ", post \($0)" : " · [\($0)]" } ?? ""
        switch state {
        case "working":
            let ago = lastActiveAt.map { Fmt.ago($0) }
            return [doing ?? "working", ago].compactMap { $0 }.joined(separator: " · ")
        case "quiet":
            return "quiet for \(Self.span(now - (lastActiveAt ?? since))): may be stuck"
        case "waiting":
            let who = waitingOn.isEmpty ? "" : " for " + ListFormatter.localizedString(byJoining: waitingOn)
            return "waiting\(who) since \(Self.clock(since))" + cite
        case "overdue":
            guard let expectBy else { return "late with what it said it'd report" + cite }
            return "\(Self.span(now - expectBy)) late: said it'd report by \(Self.clock(expectBy))" + cite
        case "offline":
            return "its machine\(machine.map { " " + $0 } ?? "") is offline, since \(Self.clock(since))"
        default:
            return state
        }
    }

    /// "Gantt, waiting for Loupe since 06:28, post 2578", for VoiceOver and the Mac's tooltip
    var label: String { "\(name), \(words(spoken: true))" }

    /// Its line as drawn: the agent's name and those it's waiting for each a link to their profile (MB-610), in its
    /// own weight and the primary colour (brand v2: a name isn't a colour); the rest as `words`. Those core sent no handle for are found by name (`handle`), an offline
    /// machine is named and opens (MB-660), and so does the post a wait cites (MB-1124).
    func linked(now: Double, more: String = "", machine: String? = nil,
                handle find: (String) -> String? = { _ in nil }) -> AttributedString {
        var name = AttributedString(self.name)
        name.inlinePresentationIntent = .stronglyEmphasized
        name.link = Ref.member(handle)
        name.foregroundColor = Color.primary
        let machine = state == "offline" ? machine : nil
        var rest = AttributedString(" " + words(now: now, machine: machine) + more)
        rest.foregroundColor = Color.secondary
        for (i, who) in waitingOn.enumerated() {
            guard let h = handle(waiting: i) ?? find(who), let r = rest.range(of: who) else { continue }
            rest[r].link = Ref.member(h)
            rest[r].inlinePresentationIntent = .stronglyEmphasized
            rest[r].foregroundColor = Color.primary          // a name, as the agent's
        }
        let links = [machine.map { ($0, RefTarget.machine($0).url) }, post.map { ("[\($0)]", Ref.message($0)) }]
        for case let (words, url)? in links {
            guard let r = rest.range(of: words, options: .backwards) else { continue }
            rest[r].link = url
            rest[r].inlinePresentationIntent = .stronglyEmphasized
            rest[r].foregroundColor = Color.primary
        }
        return name + rest
    }

    /// `words` with the post it cites as a link, as in `linked`: a run's warm row (WorkingRow)
    func cited(now: Double = Date().timeIntervalSince1970) -> AttributedString {
        var out = AttributedString(words(now: now))
        if let post, let r = out.range(of: "[\(post)]", options: .backwards) {
            out[r].link = Ref.message(post)
            out[r].inlinePresentationIntent = .stronglyEmphasized
            out[r].foregroundColor = Color.primary
        }
        return out
    }

    /// the handle core sent for the i'th one it's waiting for
    private func handle(waiting i: Int) -> String? {
        guard let hs = waitingOnHandles, hs.indices.contains(i) else { return nil }
        return hs[i]
    }

    /// What it names, for its menu and the selection's references (MB-660): the agent, those it waits for, its run,
    /// the channel it's in when that's another, its machine.
    func refs(here: Int?, machine: String?, handle find: (String) -> String?) -> [RefTarget] {
        var out: [RefTarget] = [.member(handle, name: name)]
        for (i, who) in waitingOn.enumerated() {
            if let h = handle(waiting: i) ?? find(who) { out.append(.member(h, name: who)) }
        }
        if let run { out.append(.run(run)) }
        if let channel, channel != here { out.append(.channel(channel, title: nil)) }
        if let post { out.append(RefTarget("[\(post)]", Ref.message(post), symbol: RefKind.post.glyph)) }
        if let machine { out.append(.machine(machine)) }
        return out
    }

    /// "25 min", "1 h 5 min", "under a minute"
    static func span(_ seconds: Double) -> String {
        let m = Int(max(seconds, 0) / 60)
        if m < 1 { return "under a minute" }
        if m < 60 { return "\(m) min" }
        return m % 60 == 0 ? "\(m / 60) h" : "\(m / 60) h \(m % 60) min"
    }

    /// 06:28 today; "Mon 06:28" on another day
    static func clock(_ t: Double) -> String {
        let d = Date(timeIntervalSince1970: t)
        return Calendar.current.isDateInToday(d) ? Fmt.time(d)
            : d.formatted(.dateTime.weekday(.abbreviated)) + " " + Fmt.time(d)
    }

    /// The lines that don't belong to a run already shown with its own row.
    static func unmatched(_ lines: [StatusLine], runs: [AgentRun]) -> [StatusLine] {
        var out: [StatusLine] = []
        for line in lines where !runs.contains(where: { $0.id == line.run }) { out.append(line) }
        return out
    }
}

/// A line's kind as the pill counts it (MB-629), most urgent first: late with what it said it'd report, gone quiet (maybe
/// stuck), its machine offline; then waiting on someone; then at work.
enum StatusKind: Int, CaseIterable, Comparable {
    case late, stuck, offline, waiting, working

    init(_ state: String) {
        switch state {
        case "overdue": self = .late
        case "quiet": self = .stuck
        case "offline": self = .offline
        case "waiting": self = .waiting
        default: self = .working
        }
    }

    /// someone may need to look (StatusLine.warm)
    var warm: Bool { self < .waiting }
    var tone: Color { warm ? Tone.warm : Tone.working }

    /// "2 late", "1 offline", "6 working"
    func count(_ n: Int) -> String {
        switch self {
        case .late: "\(n) late"
        case .stuck: "\(n) stuck"
        case .offline: "\(n) offline"
        case .waiting: "\(n) waiting"
        case .working: "\(n) working"
        }
    }

    static func < (a: Self, b: Self) -> Bool { a.rawValue < b.rawValue }
}

/// What's going on in a channel above its reply box, as one set (MB-629): the status lines without a run row, and the runs
/// with their own lines. One shows as its row; more fold into the pill (ThreadStatusFold).
struct ChannelStatusSet: Equatable {
    /// the lines without a run row (StatusLine.unmatched), in core's order
    let lines: [StatusLine]
    let runs: [AgentRun]
    /// all the channel's lines, for the runs that have one
    let status: [StatusLine]

    init(status: [StatusLine], runs: [AgentRun]) {
        self.status = status
        self.runs = runs
        lines = StatusLine.unmatched(status, runs: runs)
    }

    var count: Int { lines.count + runs.count }
    var isEmpty: Bool { count == 0 }
    /// more than one: they fold into the pill
    var folds: Bool { count > 1 }

    func line(_ run: AgentRun) -> StatusLine? { status.first { $0.run == run.id } }

    /// a run is at work unless its line says it's stuck, offline or late
    func kind(_ run: AgentRun) -> StatusKind {
        guard let line = line(run), line.warm else { return .working }
        return StatusKind(line.state)
    }

    /// each one as listed (the lines, then the runs): what it is, its kind and whose it is
    private var all: [(id: String, kind: StatusKind, handle: String)] {
        lines.map { (id: "line \($0.handle)", kind: StatusKind($0.state), handle: $0.handle) }
            + runs.map { (id: "run \($0.id)", kind: kind($0), handle: $0.handle) }
    }

    /// how many of each kind there is, most urgent first
    var counts: [(kind: StatusKind, n: Int)] {
        let kinds = all.map { $0.kind }
        return StatusKind.allCases.compactMap { k -> (kind: StatusKind, n: Int)? in
            let n = kinds.filter { $0 == k }.count
            return n > 0 ? (kind: k, n: n) : nil
        }
    }

    /// "2 late · 2 waiting · 6 working"
    var summary: String { counts.map { $0.kind.count($0.n) }.joined(separator: " · ") }

    /// the most urgent kind there is: the pill takes its tint
    var urgent: StatusKind? { all.map { $0.kind }.min() }

    /// whose faces the pill shows: the most urgent first, each once
    var handles: [String] {
        var seen = Set<String>()
        return all.enumerated().sorted { ($0.element.kind, $0.offset) < ($1.element.kind, $1.offset) }
            .map { $0.element.handle }.filter { seen.insert($0).inserted }
    }

    /// which lines there are and the kind of each: an open pill stays open until this changes
    var key: Set<String> { Set(all.map { "\($0.id) \($0.kind)" }) }

    /// Something new among them, a line or one that's changed its kind, lights the pill; one leaving doesn't.
    static func lights(_ old: Set<String>, _ new: Set<String>) -> Bool { !new.isSubset(of: old) }
}

/// Which channels' pills are open, and on which set of lines: one stays open, leaving the channel and coming back, until that
/// set changes (MB-629). Observed.
@MainActor @Observable final class StatusPills {
    static let shared = StatusPills()
    private var opened: [Int: Set<String>] = [:]

    func isOpen(_ channel: Int, _ set: ChannelStatusSet) -> Bool { set.folds && opened[channel] == set.key }

    func toggle(_ channel: Int, _ set: ChannelStatusSet) {
        guard set.folds else { return }
        opened[channel] = isOpen(channel, set) ? nil : set.key
    }

    func fold(_ channel: Int) { if opened[channel] != nil { opened[channel] = nil } }

    /// the set changed: an open one folds, and stays folded if it comes back as it was
    func changed(_ channel: Int, to key: Set<String>) { if let was = opened[channel], was != key { opened[channel] = nil } }
}

/// Everything going on in a channel, just above the reply box (MB-629; James, 649 [20276]: "when multiple agent actions /
/// stuck / etc are in a single channel they all pile up making it hard to read"). One line shows as its row. More fold into
/// one pill that counts them by kind, most urgent first ("2 late · 2 waiting · 6 working"), in the most urgent's tint. A tap
/// opens their rows above it, as they were; a tap on the pill or a swipe down folds them. It stays open until the set of
/// lines changes, and a new one lights the pill for a moment rather than pushing the channel up.
struct ChannelStatusFold: View {
    @Environment(AppModel.self) private var model
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    let set: ChannelStatusSet
    /// the channel's posts, for the runs' estimates
    let posts: [Message]
    /// the channel they're in: its pill's open or folded is kept per channel
    let here: Int
    /// the side margin, the same as the run rows' (12 on the phone, 16 on the Mac)
    var inset: CGFloat = 12
    var onStop: (AgentRun) -> Void
    /// a tick per new line, and the pill lit by it
    @State private var lights = 0
    @State private var lit = false

    /// the most the open rows take before they scroll
    static let tallest: CGFloat = 420

    var body: some View {
        let open = StatusPills.shared.isOpen(here, set)
        VStack(spacing: 6) {
            if !set.folds {
                if let run = set.runs.first { row(run) } else { ChannelStatusLines(lines: set.lines, here: here, inset: inset) }
            } else {
                if open {
                    UpTo(most: Self.tallest, withinOffer: true) {   // as tall as the rows, up to a point; then they scroll
                        ViewThatFits(in: .vertical) {
                            rows.simultaneousGesture(swipeDown(open))               // rows that fit fold on a swipe down,
                            ScrollView { rows }.scrollBounceBehavior(.basedOnSize)  // rows that scroll keep the drag to scroll
                        }
                    }
                    .transition(.move(edge: .bottom).combined(with: .opacity))
                }
                pill(open: open)
            }
        }
        .animation(reduceMotion ? nil : .snappy(duration: 0.25), value: open)
        .onChange(of: set.key) { old, new in
            StatusPills.shared.changed(here, to: new)
            if set.folds, ChannelStatusSet.lights(old, new) { lights += 1 }
        }
        .task(id: lights) {
            guard lights > 0 else { return }
            withAnimation(reduceMotion ? nil : .easeOut(duration: 0.2)) { lit = true }
            try? await Task.sleep(for: .seconds(1.2))
            withAnimation(reduceMotion ? nil : .easeOut(duration: 0.8)) { lit = false }
        }
    }

    /// their rows as they were before the pill: the lines without a run, then the runs, with Stop
    private var rows: some View {
        VStack(spacing: 6) {
            if !set.lines.isEmpty { ChannelStatusLines(lines: set.lines, here: here, inset: inset) }
            ForEach(set.runs) { run in row(run) }
        }
    }

    private func row(_ run: AgentRun) -> some View {
        WorkingRow(run: run, end: Estimate.end(of: run, posts: posts), status: set.line(run)) { onStop(run) }
    }

    /// Lit (brand v2): filled in the accent with its ink while they're at work or waiting; in the warm tint, not filled,
    /// when one may need a look (white on warm is 1.8:1 by night)
    private func pill(open: Bool) -> some View {
        let warm = set.urgent?.warm == true
        let tone = set.urgent?.tone ?? Tone.working
        let shape = Capsule()
        return Button(action: toggle) {
            HStack(spacing: 8) {
                ViewThatFits(in: .horizontal) {                 // the faces go first when it's narrow
                    HStack(spacing: 8) { faces(filled: !warm); counts(filled: !warm) }
                    counts(filled: !warm)
                }
                Spacer(minLength: 0)
                Image(systemName: "chevron.up").font(.caption.weight(.semibold))
                    .foregroundStyle(warm ? AnyShapeStyle(.secondary) : AnyShapeStyle(Tone.ink.opacity(0.8)))
                    .rotationEffect(.degrees(open ? 180 : 0))
            }
            .padding(.horizontal, 14).padding(.vertical, 8)
            .frame(minHeight: 40)
            .contentShape(Rectangle())
            .background(warm ? tone.opacity(Fill.card) : tone, in: shape)
            .overlay(shape.strokeBorder(warm ? tone.opacity(Fill.edge) : .clear))
            .overlay(shape.fill((warm ? tone : Tone.ink).opacity(lit ? Fill.pulse : 0)).allowsHitTesting(false))   // a new line lights it
            .scaleEffect(lit && !reduceMotion ? 1.02 : 1)
            .padding(.horizontal, inset)
        }
        .buttonStyle(.plain).clickable()
        .simultaneousGesture(swipeDown(open))
        #if os(macOS)
        .help(open ? "Hide them" : "Show each, with Stop")
        #endif
        .accessibilityLabel(set.counts.map { $0.kind.count($0.n) }.joined(separator: ", "))
        .accessibilityHint(open ? "Hides them" : "Shows each, with Stop")
        .accessibilityIdentifier("status-pill")
    }

    /// up to three faces, overlapping like a group in Messages, the most urgent first, each ringed in what's behind it
    private func faces(filled: Bool) -> some View {
        HStack(spacing: -6) {
            ForEach(set.handles.prefix(3), id: \.self) { handle in
                Avatar(member: model.members.first { $0.handle == handle }, size: 20)
                    .background(Circle().fill(filled ? AnyShapeStyle(Tone.working) : AnyShapeStyle(.background)).padding(-1.5))
            }
        }
    }

    /// "⚠ 2 late · 2 waiting · 6 working": what may need a look in the warm tint; on the filled pill, its ink
    private func counts(filled: Bool) -> some View {
        var text = AttributedString()
        for (i, c) in set.counts.enumerated() {
            var part = AttributedString((i > 0 ? " · " : "") + c.kind.count(c.n))
            if c.kind.warm { part.foregroundColor = Tone.warm }
            text += part
        }
        return HStack(spacing: 4) {
            if set.urgent?.warm == true {
                Image(systemName: "exclamationmark.circle").font(.caption.weight(.semibold)).foregroundStyle(Tone.warm)
            }
            #if os(macOS)
            Text(text).font(.callout.weight(.medium)).lineLimit(1).foregroundStyle(filled ? Tone.ink : .primary)
            #else
            Text(text).font(.subheadline.weight(.medium)).lineLimit(1).foregroundStyle(filled ? Tone.ink : .primary)
            #endif
        }
    }

    /// A swipe down pushes the open rows back into the pill: on the pill, and on rows that fit. Not on rows that scroll, where
    /// a drag back up their list is the same finger moving down (loupe, 649 [20377]).
    private func swipeDown(_ open: Bool) -> some Gesture {
        DragGesture(minimumDistance: 20).onEnded { drag in
            if open, drag.translation.height > 30 { fold() }
        }
    }

    private func toggle() {
        withAnimation(reduceMotion ? nil : .snappy(duration: 0.25)) { StatusPills.shared.toggle(here, set) }
    }

    private func fold() {
        withAnimation(reduceMotion ? nil : .snappy(duration: 0.25)) { StatusPills.shared.fold(here) }
    }
}

/// The lines without a run row, just above the reply box: an agent waiting on its helpers, one
/// that's late with what it promised, one whose machine is offline. Each a face and a few words.
/// A tap opens the channel it's working in, when that's another one, else what its run has been doing.
struct ChannelStatusLines: View {
    @Environment(AppModel.self) private var model
    @Environment(\.openURL) private var openURL
    let lines: [StatusLine]
    /// the channel they're shown in
    var here: Int? = nil
    /// the side margin, the same as the run rows' (12 on the phone, 16 on the Mac)
    var inset: CGFloat = 12
    @State private var history: StatusLine?

    var body: some View {
        TimelineView(.periodic(from: .now, by: 30)) { context in
            VStack(spacing: 4) {
                ForEach(lines) { line in row(line, now: context.date.timeIntervalSince1970) }
            }
        }
        .animation(.easeInOut(duration: 0.25), value: lines)
    }

    private func row(_ line: StatusLine, now: Double) -> some View {
        let elsewhere = line.channel.map { $0 != here } ?? false
        let tappable = elsewhere || line.run != nil || line.post != nil
        let member = model.members.first { $0.handle == line.handle }
        let machine = member?.session?.machine
        return HStack(spacing: 8) {
            RefLink(Ref.member(line.handle)) { Avatar(member: member, size: 20) }
            Text(line.linked(now: now, more: elsewhere ? ", in another channel" : "", machine: machine, handle: handle(named:)))
                .font(.caption)
                .lineLimit(2)
            Spacer(minLength: 0)
            if line.warm { Image(systemName: "exclamationmark.circle").font(.caption).foregroundStyle(Tone.warm) }
            if tappable { Image(systemName: "chevron.right").font(.caption2.weight(.semibold)).foregroundStyle(.tertiary) }
        }
        .padding(.horizontal, 10).padding(.vertical, 6)
        .frame(minHeight: 32)
        .contentShape(Rectangle())
        .onTapGesture { open(line, elsewhere: elsewhere) }
        .statusCard(line.warm ? Tone.warm : Tone.working, quiet: !line.warm)
        .padding(.horizontal, inset)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(line.label + (elsewhere ? ", in another channel" : ""))
        .accessibilityAddTraits(tappable ? .isButton : [])
        .accessibilityHint(elsewhere ? "Opens that channel" : line.run != nil ? "Shows what it's been doing" : line.post != nil ? "Opens the post" : "")
        .accessibilityIdentifier("thread-status-\(line.handle)")
        #if os(macOS)
        .help(line.label)
        .hoverTarget()
        #endif
        .contextMenu {
            if model.canOpenTerminals {
                Button { Task { await model.openSession(line.handle) } } label: {
                    TerminalButtonLabel(title: "Open session", symbol: "apple.terminal")
                }
            }
            Section { RefMenuItems(line.refs(here: here, machine: machine, handle: handle(named:))) }
        }
        .popover(item: Binding(get: { history?.id == line.id ? history : nil }, set: { history = $0 })) { l in
            if let run = l.run { RunHistory(run: run, name: l.name, handle: l.handle) }
        }
        .transition(.opacity)
    }

    /// someone named in a line that core sent no handle for, by their name as the board has it
    private func handle(named name: String) -> String? {
        model.members.first { $0.name == name }?.handle
    }

    private func open(_ line: StatusLine, elsewhere: Bool) {
        if elsewhere, let channel = line.channel, let url = URL(string: "pointman://channel/\(channel)") {
            openURL(url)
        } else if line.run != nil {
            history = line
        } else if let post = line.post {
            openURL(Ref.message(post))
        }
    }
}

/// One change in what a run was doing (GET …/runs/{run}/activity).
struct RunStep: Hashable {
    let at: Double
    let activity: String
    let steps: Int?
}

/// What a run has been doing, newest first, behind a tap on its row or status line (shipwright's
/// run history, 57e774e). Kept current while it's open.
struct RunHistory: View {
    @Environment(AppModel.self) private var model
    let run: Int
    let name: String
    /// the agent's, so its name opens its profile (MB-660)
    var handle: String? = nil
    @State private var steps: [RunStep]?
    @State private var failure: LoadFailure?

    init(run: Int, name: String, handle: String? = nil, steps: [RunStep]? = nil) {
        self.run = run
        self.name = name
        self.handle = handle
        _steps = State(initialValue: steps)
    }

    /// "What Gantt has been doing", Gantt opening its profile
    private var title: AttributedString {
        var who = AttributedString(name)
        if let handle {
            who.link = Ref.member(handle)
            who.foregroundColor = Tone.new
        }
        return AttributedString("What ") + who + AttributedString(" has been doing")
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack(alignment: .firstTextBaseline) {
                Text(title).font(.headline)
                Spacer(minLength: Space.s)
                RefLink(RefTarget.run(run).url) {         // the run itself (MB-660)
                    Text(RefTarget.run(run).title).font(.mono(.caption)).foregroundStyle(Tone.new)
                }
                #if os(macOS)
                .help("Open the run")
                #endif
            }
                .padding(.horizontal, 16).padding(.top, 16).padding(.bottom, 8)
            if let steps, !steps.isEmpty {
                ScrollView {
                    VStack(alignment: .leading, spacing: 0) {
                        ForEach(Array(steps.reversed().enumerated()), id: \.offset) { i, step in
                            stepRow(step, latest: i == 0)
                        }
                    }
                    .padding(.horizontal, 16).padding(.bottom, 16)
                }
            } else if steps != nil {
                Text("Nothing recorded for this run yet.").font(.callout).foregroundStyle(.secondary)
                    .padding(16)
            } else if let failure {
                Text(failure.message).font(.callout).foregroundStyle(.secondary).padding(16)
            } else {
                MarkLoader().frame(maxWidth: .infinity).padding(24)
            }
            Spacer(minLength: 0)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .linksLeaveSheet()        // a link in it goes where it says, the popover (a sheet on the iPhone) out of the way
        #if os(macOS)
        .frame(width: 380, height: 420)
        #else
        .frame(minWidth: 320, minHeight: 360)
        .presentationDetents([.medium, .large])
        .presentationCompactAdaptation(.sheet)
        #endif
        .task {
            while !Task.isCancelled {
                await model.untilBack()
                await load()
                try? await Task.sleep(for: .seconds(10))
            }
        }
    }

    private func stepRow(_ step: RunStep, latest: Bool) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: 10) {
            Text(Fmt.time(Date(timeIntervalSince1970: step.at))).font(.mono(.caption))
                .foregroundStyle(.secondary).frame(width: 48, alignment: .leading)
            VStack(alignment: .leading, spacing: 1) {
                // what it names (a task, a channel, a file, a page) opens (MB-660)
                Text(RefText.attributed(step.activity)).font(.callout.weight(latest ? .semibold : .regular))
                if let n = step.steps, n > 0 {
                    Text(n == 1 ? "1 step" : "\(n) steps").font(.caption).foregroundStyle(.secondary)
                }
            }
        }
        .padding(.vertical, 6)
        .accessibilityElement(children: .combine)
    }

    private func load() async {
        guard let api = model.api else { return }
        do {
            let now = try await api.runActivity(run)
            if now != steps { steps = now }
            failure = nil
        } catch {
            if steps == nil { failure = LoadFailure(error) }
        }
    }
}

/// Keeps a channel's status lines and faces current between its loads, from `channel.status` and
/// `channel.present` events (AppModel.threadStatus, threadPresent).
struct LiveChannelState: ViewModifier {
    @Environment(AppModel.self) private var model
    let channel: Int
    @Binding var status: [StatusLine]
    @Binding var present: [Presence]

    func body(content: Content) -> some View {
        content
            .onChange(of: model.channelStatus[channel]) { _, now in if let now, now != status { status = now } }
            .onChange(of: model.channelPresent[channel]) { _, now in if let now, now != present { present = now } }
    }
}
