import SwiftUI

/// What's going on in a thread, from core (`status` on a thread's read, MB-101; thread 2484 [2575]):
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
    /// the thread it's working in, when that's another one (an open item's owner and doers show in
    /// the item's thread wherever they are)
    var thread: Int? = nil
    var id: String { handle }

    /// someone may need to look: stuck, late, or its machine gone
    var warm: Bool { state == "quiet" || state == "overdue" || state == "offline" }

    /// "waiting for Gantt since 06:28", "quiet for 25 min: may be stuck"
    func words(now: Double = Date().timeIntervalSince1970) -> String {
        switch state {
        case "working":
            let ago = lastActiveAt.map { Fmt.ago($0) }
            return [doing ?? "working", ago].compactMap { $0 }.joined(separator: " · ")
        case "quiet":
            return "quiet for \(Self.span(now - (lastActiveAt ?? since))): may be stuck"
        case "waiting":
            let who = waitingOn.isEmpty ? "" : " for " + ListFormatter.localizedString(byJoining: waitingOn)
            return "waiting\(who) since \(Self.clock(since))"
        case "overdue":
            guard let expectBy else { return "late with what it said it'd report" }
            return "\(Self.span(now - expectBy)) late: said it'd report by \(Self.clock(expectBy))"
        case "offline":
            return "its machine is offline, since \(Self.clock(since))"
        default:
            return state
        }
    }

    /// "Gantt, waiting for Loupe since 06:28", for VoiceOver and the Mac's tooltip
    var label: String { "\(name), \(words())" }

    /// Its line as drawn: the agent's name and those it's waiting for each a link to their profile (MB-610), in its
    /// own weight; the rest as `words`.
    func linked(now: Double, more: String = "") -> AttributedString {
        var name = AttributedString(self.name)
        name.inlinePresentationIntent = .stronglyEmphasized
        name.link = Ref.member(handle)
        var rest = AttributedString(" " + words(now: now) + more)
        rest.foregroundColor = Color.secondary
        for (who, handle) in zip(waitingOn, waitingOnHandles ?? []) {
            guard let r = rest.range(of: who) else { continue }
            rest[r].link = Ref.member(handle)
            rest[r].foregroundColor = Tone.new          // as a post's links
        }
        return name + rest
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

/// The lines without a run row, just above the reply box: an agent waiting on its helpers, one
/// that's late with what it promised, one whose machine is offline. Each a face and a few words.
/// A tap opens the thread it's working in, when that's another one, else what its run has been doing.
struct ThreadStatusLines: View {
    @Environment(AppModel.self) private var model
    @Environment(\.openURL) private var openURL
    let lines: [StatusLine]
    /// the thread they're shown in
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
        let elsewhere = line.thread.map { $0 != here } ?? false
        let tappable = elsewhere || line.run != nil
        return HStack(spacing: 8) {
            RefLink(Ref.member(line.handle)) { Avatar(member: model.members.first { $0.handle == line.handle }, size: 20) }
            Text(line.linked(now: now, more: elsewhere ? ", in another thread" : ""))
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
        .accessibilityLabel(line.label + (elsewhere ? ", in another thread" : ""))
        .accessibilityAddTraits(tappable ? .isButton : [])
        .accessibilityHint(elsewhere ? "Opens that thread" : line.run != nil ? "Shows what it's been doing" : "")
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
        }
        .popover(item: Binding(get: { history?.id == line.id ? history : nil }, set: { history = $0 })) { l in
            if let run = l.run { RunHistory(run: run, name: l.name) }
        }
        .transition(.opacity)
    }

    private func open(_ line: StatusLine, elsewhere: Bool) {
        if elsewhere, let thread = line.thread, let url = URL(string: "messageboard://thread/\(thread)") {
            openURL(url)
        } else if line.run != nil {
            history = line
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
    @State private var steps: [RunStep]?
    @State private var failure: LoadFailure?

    init(run: Int, name: String, steps: [RunStep]? = nil) {
        self.run = run
        self.name = name
        _steps = State(initialValue: steps)
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            Text("What \(name) has been doing").font(.headline)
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
            Text(Fmt.time(Date(timeIntervalSince1970: step.at))).font(.caption.monospacedDigit())
                .foregroundStyle(.secondary).frame(width: 48, alignment: .leading)
            VStack(alignment: .leading, spacing: 1) {
                Text(step.activity).font(.callout.weight(latest ? .semibold : .regular))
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

/// Keeps a thread's status lines and faces current between its loads, from `thread.status` and
/// `thread.present` events (AppModel.threadStatus, threadPresent).
struct LiveThreadState: ViewModifier {
    @Environment(AppModel.self) private var model
    let thread: Int
    @Binding var status: [StatusLine]
    @Binding var present: [Presence]

    func body(content: Content) -> some View {
        content
            .onChange(of: model.threadStatus[thread]) { _, now in if let now, now != status { status = now } }
            .onChange(of: model.threadPresent[thread]) { _, now in if let now, now != present { present = now } }
    }
}
