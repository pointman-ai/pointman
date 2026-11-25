import SwiftUI

// Machines (Tesler, Pareto): the computers that run the board's agents, leading with what's wrong
// (one offline, agent runs that failed, files that didn't publish, a disk filling up, a machine
// waiting for approval) and a red badge while anything is. Shared with the Mac (SwiftUI only).

struct MachineProblem: Identifiable, Hashable {
    enum Kind: Int, Comparable {
        case offline, failedRuns, failedFiles, lowDisk, keys
        static func < (a: Kind, b: Kind) -> Bool { a.rawValue < b.rawValue }
    }
    let kind: Kind
    let id: String
    let title: String
    let detail: String
    /// when it happened, for "new since you last looked" (failed runs)
    var at: Double? = nil
    /// where tapping it goes
    var route: Route? = nil
    /// the machine it's about: tapping it opens that machine (one offline, failed files, a full disk)
    var machine: String? = nil
    /// what else it names, for its menu (MB-660): the failed run and its agent
    var refs: [RefTarget] = []
    var machineLink: Bool { kind == .failedFiles || kind == .lowDisk || kind == .offline }

    var icon: String {
        switch kind {
        case .offline: "bolt.horizontal.circle"
        case .failedRuns: "exclamationmark.bubble"
        case .failedFiles: "exclamationmark.triangle"
        case .lowDisk: "internaldrive"
        case .keys: "key"
        }
    }
}

enum MachineHealth {
    static let lowDiskGb = 20.0
    /// failed agent runs this recent are listed
    static let runWindow: Double = 24 * 3600

    /// What's wrong, most serious first.
    static func problems(status: ServerStatus?, runs: [AgentRun], keys: [MachineKey],
                         now: Double = Date().timeIntervalSince1970) -> [MachineProblem] {
        var out: [MachineProblem] = []
        for a in status?.agents ?? [] {
            let name = a.info.hostname ?? a.name
            if !a.online {
                out.append(MachineProblem(kind: .offline, id: "offline-\(a.name)", title: "\(name) is offline",
                                          detail: "Last seen \(Fmt.ago(a.lastSeen)). Its agents won't wake, and its files won't publish, until it's back.",
                                          machine: name))
            }
            let failed = max(a.info.queue?.failed ?? 0, a.info.failures?.count ?? 0)
            if failed > 0 {
                let first = a.info.failures?.first
                let file = first.map { ($0.path as NSString).lastPathComponent }
                out.append(MachineProblem(kind: .failedFiles, id: "files-\(a.name)",
                                          title: "\(failed) file\(failed == 1 ? "" : "s") didn't publish on \(name)",
                                          detail: [file, first?.error].compactMap { $0 }.joined(separator: ": "), machine: name))
            }
            if let gb = a.info.diskFreeGb, gb < lowDiskGb {
                out.append(MachineProblem(kind: .lowDisk, id: "disk-\(a.name)", title: "\(name) has \(Int(gb)) GB free",
                                          detail: "Publishing stops when the disk fills up.", machine: name))
            }
        }
        // a machine with no Python node (every Rust one) is offline when none of its nodes is: its row's dot was red
        // and Today counted it offline while this list said every machine was online
        for m in Nodes.machines(status: status, nodes: status?.nodes) where m.agent == nil && !m.online {
            let seen = m.nodes.compactMap(\.lastSeen).max()
            out.append(MachineProblem(kind: .offline, id: "offline-\(MachineNames.shared.name(m.machine))", title: "\(MachineNames.shared.name(m.machine)) is offline",
                                      detail: "\(seen.map { "Last seen \(Fmt.ago($0))." } ?? "It hasn't checked in yet.") Its agents won't wake until it's back.",
                                      machine: m.machine))
        }
        let failedRuns = runs.filter { $0.status == "failed" && ($0.finishedAt ?? $0.startedAt) > now - runWindow }
        if let last = failedRuns.max(by: { ($0.finishedAt ?? $0.startedAt) < ($1.finishedAt ?? $1.startedAt) }) {
            let n = failedRuns.count
            out.append(MachineProblem(kind: .failedRuns, id: "runs-\(last.id)",
                                      title: n == 1 ? "\(last.name)'s run failed" : "\(n) agent runs failed today",
                                      detail: "\(n == 1 ? "" : "\(last.name): ")\(last.error ?? "it stopped") · \(Fmt.ago(last.finishedAt ?? last.startedAt))",
                                      at: last.finishedAt ?? last.startedAt,
                                      route: last.channelId.map { .channel($0, focus: last.triggerMessageId) },      // at the post that started it (MB-610)
                                      refs: [RefTarget(RefLook(.run, "\(last.name)'s run", state: "failed"), Ref.run(String(last.id))),
                                             .member(last.handle)]))
        }
        let waiting = keys.filter { $0.status != "approved" }
        if !waiting.isEmpty {
            out.append(MachineProblem(kind: .keys, id: "keys", title: waiting.count == 1
                                          ? "\(waiting[0].machine) is waiting for approval"
                                          : "\(waiting.count) machines are waiting for approval",
                                      detail: "Approve in Settings › Privacy & Security once the fingerprint matches what the machine shows."))
        }
        return out.sorted { $0.kind < $1.kind }
    }

    /// The badge: everything wrong now, but failed runs only if they're newer than your last look.
    static func badge(_ problems: [MachineProblem], seenAt: Double) -> Int {
        problems.filter { $0.kind != .failedRuns || ($0.at ?? 0) > seenAt }.count
    }
}

/// One problem: what's wrong, in red, and what it means.
struct MachineProblemRow: View {
    let problem: MachineProblem

    var body: some View {
        HStack(alignment: .top, spacing: Space.m) {
            Image(systemName: problem.icon).font(.body.weight(.semibold)).foregroundStyle(Tone.needsYou)
                .frame(width: 24)
            VStack(alignment: .leading, spacing: 2) {
                Text(problem.title).fontWeight(.semibold)
                if !problem.detail.isEmpty {
                    Text(problem.detail).font(.callout).foregroundStyle(.secondary).lineLimit(3)
                }
            }
        }
        .padding(.vertical, 2)
        .accessibilityElement(children: .combine)
    }
}

/// Nothing wrong: one calm line.
struct AllGoodRow: View {
    let machines: Int

    var body: some View {
        if machines == 0 {
            Label(Self.words(machines), systemImage: "circle.dashed").foregroundStyle(.secondary)
        } else {
            Label(Self.words(machines), systemImage: "checkmark.circle.fill").foregroundStyle(Tone.done)
        }
    }

    /// What it says: with no machines yet, that there's nothing to check ("All 0 machines are online" was
    /// a new board's first sight of Machines; iobugs, channel 7376).
    static func words(_ machines: Int) -> String {
        if machines == 0 { return "No machines yet, so nothing to check." }
        let who = machines == 1 ? "The machine is" : machines == 2 ? "Both machines are" : "All \(machines) machines are"
        return "\(who) online, and nothing failed today."
    }
}

/// One machine: online or not, when it last checked in, its disk, and what it's publishing.
struct MachineRow: View {
    @Environment(\.dynamicTypeSize) private var typeSize
    let agent: AgentStatus
    /// the machine's node that reports its keep-awake status, for the awake mark beside the name (MB-782)
    var awakeNode: NodeInfo? = nil

    var body: some View {
        HStack(spacing: Space.m) {
            Circle().fill(agent.online ? Tone.done : Tone.needsYou).frame(width: 9, height: 9)
                .accessibilityLabel(agent.online ? "online" : "offline")
            VStack(alignment: .leading, spacing: 2) {
                HStack(spacing: Space.xs) {
                    Text(agent.info.hostname ?? agent.name).font(.mono(.body)).fontWeight(.semibold)
                    if agent.online { AwakeMark(status: awakeNode?.awake, settings: awakeNode?.settings?.keepAwake, size: 12) }
                }
                Text(line).font(.caption).foregroundStyle(.secondary).lineLimit(typeSize.isAccessibilitySize ? 3 : 1)
                if typeSize.isAccessibilitySize { disk }    // the largest sizes: under, not beside
            }
            if !typeSize.isAccessibilitySize {
                Spacer(minLength: Space.s)
                disk
            }
        }
        .padding(.vertical, 2)
        .accessibilityElement(children: .combine)
    }

    @ViewBuilder private var disk: some View {
        if let gb = agent.info.diskFreeGb {
            Text("\(Int(gb)) GB free").font(.mono(.caption))
                .foregroundStyle(gb < MachineHealth.lowDiskGb ? Tone.needsYou : .secondary)
        }
    }

    /// "Online · 3 publishing · 2 queued", or "Offline · last seen 2 h ago".
    private var line: String {
        guard agent.online else { return "Offline · last seen \(Fmt.ago(agent.lastSeen))" }
        var bits = ["Online"]
        if let active = agent.info.queue?.active?.count, active > 0 { bits.append("\(active) publishing") }
        if let queued = agent.info.queue?.queued, queued > 0 { bits.append("\(queued) queued") }
        if let v = agent.info.version { bits.append("v\(v)") }
        return bits.joined(separator: " · ")
    }
}
