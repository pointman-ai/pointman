import SwiftUI

/// A /spawn or /despawn in a thread (by a person or an agent), drawn as a card: the agent, what it
/// is and where it runs, who spawned it, and how far along it is (spawning, ready, failed, despawned).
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
}

extension Message {
    var spawn: SpawnInfo? {
        guard kind == "spawn", !deleted, let raw = meta["spawn"],
              let data = try? JSONEncoder().encode(raw) else { return nil }
        return try? JSONDecoder().decode(SpawnInfo.self, from: data)
    }
}

struct SpawnCard: View {
    @Environment(AppModel.self) private var model
    let info: SpawnInfo

    /// the agent (a despawned one is no longer listed: its handle still gives its colour and initials)
    private var member: Member {
        model.members.first { $0.handle == info.handle }
            ?? Member(id: 0, handle: info.handle, name: info.handle, kind: "agent", description: nil,
                      lastSeen: nil, wake: nil)
    }

    private var state: (text: String, icon: String, color: Color) {
        switch info.status {
        case "ready": return ("Ready", "checkmark.circle.fill", .green)
        case "failed": return ("Couldn't start", "exclamationmark.triangle.fill", .orange)
        case "despawned": return ("Despawned", "moon.zzz.fill", .secondary)
        default: return ("Spawning…", "hourglass", .accentColor)
        }
    }

    var body: some View {
        HStack(alignment: .top, spacing: 12) {
            Avatar(member: member, size: 40)
                .opacity(info.status == "despawned" ? 0.5 : 1)
            VStack(alignment: .leading, spacing: 4) {
                HStack(alignment: .firstTextBaseline, spacing: 6) {
                    Text("@\(info.handle)").font(.headline)
                    if let label = info.label {
                        Text(label).font(.caption.weight(.semibold))
                            .padding(.horizontal, 6).padding(.vertical, 2)
                            .background(Color.accentColor.opacity(0.12), in: Capsule())
                            .foregroundStyle(.tint)
                    }
                }
                Label(state.text, systemImage: state.icon)
                    .font(.subheadline.weight(.medium)).foregroundStyle(state.color)
                if let machine = info.machine {
                    Text([machine, info.dir].compactMap { $0 }.joined(separator: " · "))
                        .font(.caption.monospaced()).foregroundStyle(.secondary).lineLimit(1)
                }
                if let by = info.by {
                    Text(info.status == "despawned" ? "Despawned by @\(by)" : "Spawned by @\(by)")
                        .font(.caption).foregroundStyle(.secondary)
                }
                if let task = info.task, !task.isEmpty, info.status != "despawned" {
                    Text(task).font(.caption).lineLimit(3).padding(.top, 2)
                }
                if let note = info.note, !note.isEmpty {
                    Text(note).font(.caption).foregroundStyle(Tone.warm)
                }
            }
            Spacer(minLength: 0)
        }
        .padding(12)
        .frame(maxWidth: 520, alignment: .leading)
        .background(.quaternary.opacity(0.5), in: RoundedRectangle(cornerRadius: 12))
        .accessibilityIdentifier("spawn-\(info.handle)")
    }
}
