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
    /// when it said it would report
    var expectBy: Double? = nil
    var run: Int? = nil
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
struct ThreadStatusLines: View {
    @Environment(AppModel.self) private var model
    let lines: [StatusLine]
    /// the side margin, the same as the run rows' (12 on the phone, 16 on the Mac)
    var inset: CGFloat = 12

    var body: some View {
        TimelineView(.periodic(from: .now, by: 30)) { context in
            VStack(spacing: 4) {
                ForEach(lines) { line in row(line, now: context.date.timeIntervalSince1970) }
            }
        }
        .animation(.easeInOut(duration: 0.25), value: lines)
    }

    private func row(_ line: StatusLine, now: Double) -> some View {
        HStack(spacing: 8) {
            Avatar(member: model.members.first { $0.handle == line.handle }, size: 20)
            (Text(line.name).fontWeight(.semibold) + Text(" " + line.words(now: now)).foregroundStyle(.secondary))
                .font(.caption)
                .lineLimit(2)
            Spacer(minLength: 0)
            if line.warm { Image(systemName: "exclamationmark.circle").font(.caption).foregroundStyle(Tone.warm) }
        }
        .padding(.horizontal, 10).padding(.vertical, 6)
        .frame(minHeight: 32)
        .statusCard(line.warm ? Tone.warm : Tone.working, quiet: !line.warm)
        .padding(.horizontal, inset)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(line.label)
        .accessibilityIdentifier("thread-status-\(line.handle)")
        #if os(macOS)
        .help(line.label)
        #endif
        .transition(.opacity)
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
