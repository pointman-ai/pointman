import SwiftUI

/// A /spawn or /despawn in a channel (by a person or an agent), drawn as a card: the agent, what it
/// is and where it runs, who spawned it, and how far along it is (spawning, waiting on its setup card, ready, failed,
/// despawned).
struct SpawnInfo: Codable, Hashable {
    let handle: String
    var type: String? = nil
    var label: String? = nil
    var machine: String? = nil
    var dir: String? = nil
    var status: String
    var by: String? = nil
    var note: String? = nil
    var task: String? = nil         // what it was spawned to do (the /spawn's lines below the command)
    /// status `setup`: a spawn from a profile waiting on its setup card (AP4; depcore, channel 7431 [13411])
    var setup: SetupWait? = nil

    struct SetupWait: Codable, Hashable {
        /// its setup approvals' ids
        let approvals: [String]?
        /// whose devices decide ("@james")
        let who: [String]?

        enum CodingKeys: String, CodingKey { case approvals, who = "for" }
    }

    /// "Waiting on @james" (its setup card's), short enough for the card's one line on a phone
    var setupWaiting: String {
        let who = setup?.who ?? []
        return who.isEmpty ? "Waiting for its setup" : "Waiting on \(ExtensionList.list(who))"
    }
}

extension Message {
    var spawn: SpawnInfo? {
        guard kind == "spawn", !deleted, let raw = meta["spawn"],
              let data = try? JSONEncoder().encode(raw) else { return nil }
        return try? JSONDecoder().decode(SpawnInfo.self, from: data)
    }
}

/// One line (James, 649 [4407]: "small, not a lot of vertical space"): the agent's face, "@handle ·
/// claude on mac-m4 · by @james", how far along it is, and when; a tap unfolds the task, the folder
/// and a failure's reason. The post has no header of its own (PostEntry): the line says who did it.
struct SpawnCard: View {
    @Environment(AppModel.self) private var model
    let info: SpawnInfo
    /// when it happened, at the line's end (the Mac shows it on hover instead)
    var date: Date? = nil
    @State private var open = false

    /// the agent (a despawned one is no longer listed: its handle still gives its colour and initials)
    private var member: Member {
        model.members.first { $0.handle == info.handle }
            ?? Member(id: 0, handle: info.handle, name: info.handle, kind: "agent", description: nil,
                      lastSeen: nil, wake: nil)
    }

    private var despawned: Bool { info.status == "despawned" }

    private var state: (text: String, icon: String, color: Color) {
        switch info.status {
        case "ready": return ("Ready", "checkmark.circle.fill", .green)
        case "failed": return ("Couldn't start", "exclamationmark.triangle.fill", .orange)
        case "despawned": return ("Despawned", "moon.zzz.fill", .secondary)
        case "setup": return (info.setupWaiting, "person.badge.clock", Tone.warm)
        default: return ("Spawning…", "hourglass", .accentColor)
        }
    }

    private var task: String? { info.task.flatMap { $0.isEmpty || despawned ? nil : $0 } }
    private var note: String? { info.note.flatMap { $0.isEmpty ? nil : $0 } }
    private var folds: Bool { task != nil || note != nil || info.dir != nil }

    var body: some View {
        VStack(alignment: .leading, spacing: Space.xs) {
            if folds {
                Button {
                    withAnimation(.snappy(duration: 0.2)) { open.toggle() }
                } label: {
                    line
                }
                .buttonStyle(.plain)
                .accessibilityHint(open ? "Folds the task away" : "Shows what it was spawned to do")
            } else {
                line                                         // nothing to fold: its links still take their taps (MB-660)
            }
            if info.status == "failed", let note {
                Text(note).font(.callout).foregroundStyle(.secondary).textSelection(.enabled)
            }
            if open { details.transition(.opacity) }
        }
        .padding(.horizontal, Space.s).padding(.vertical, 5)
        .background(.quaternary.opacity(0.5), in: RoundedRectangle(cornerRadius: 8, style: .continuous))
        .frame(maxWidth: 560, alignment: .leading)
        .accessibilityIdentifier("spawn-\(info.handle)")
    }

    /// The handle and the state keep their room; what it runs, then who did it, give way first.
    private var line: some View {
        HStack(spacing: 6) {
            RefLink(Ref.member(info.handle)) {      // the agent, and who spawned it: their profiles (MB-610)
                HStack(spacing: 6) {
                    Avatar(member: member, size: 18).opacity(despawned ? 0.5 : 1)
                    Text("@\(info.handle)").fontWeight(.semibold).lineLimit(1)
                }
            }
            .layoutPriority(3)
            if let kind = info.label ?? info.type {
                dot
                Text(kind).foregroundStyle(.secondary).lineLimit(1).layoutPriority(1)
            }
            if let machine = info.machine {                  // where it runs, with its state (MB-660)
                if info.label ?? info.type == nil { dot }
                Text("on").foregroundStyle(.secondary).lineLimit(1)
                RefChip(model.look(machine: machine), url: Ref.machine(machine), small: true).layoutPriority(1)
            }
            dot
            // the people its setup waits on open their profiles (MB-660)
            (Text(Image(systemName: state.icon)) + Text(PeopleLinks.linked(" " + state.text,
                                                                           (info.setup?.who ?? []).map { ($0, String($0.drop { $0 == "@" })) })))
                .foregroundStyle(state.color).lineLimit(1).layoutPriority(3)
            if let by = info.by {
                RefLink(Ref.member(by)) { Text("by @\(by)").foregroundStyle(.tertiary).lineLimit(1) }
            }
            Spacer(minLength: 0)
            if let date {
                Text(Fmt.time(date)).font(.mono(.caption2)).foregroundStyle(.tertiary).fixedSize().layoutPriority(2)
            }
            if folds {
                Image(systemName: "chevron.right").font(.caption2.weight(.semibold)).foregroundStyle(.tertiary)
                    .rotationEffect(.degrees(open ? 90 : 0))
            }
        }
        .font(.callout)
        .contentShape(Rectangle())
    }

    private var dot: some View { Text("·").foregroundStyle(.tertiary) }

    private var details: some View {
        VStack(alignment: .leading, spacing: Space.xs) {
            if let note, info.status != "failed" {
                Text(note).font(.caption).foregroundStyle(info.status == "failed" ? Tone.warm : .secondary)
            }
            if let task {                                    // its refs, @names, posts and links open (MB-660)
                Text(RefText.attributed(task)).font(.caption).textSelection(.enabled)
            }
            if let dir = info.dir {
                Text(dir).font(.mono(.caption)).foregroundStyle(.secondary).lineLimit(1).truncationMode(.middle)
            }
        }
        .padding(.leading, 24)                               // under the handle, past the face
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}
