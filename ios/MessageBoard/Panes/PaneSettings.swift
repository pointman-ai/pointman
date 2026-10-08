import SwiftUI

// Settings › Panes (docs/dev/panes.md, "Agents drive panes"; MB-345): agents arrange the panes of the
// person they work for unless that person turns it off, for all of them or for some. Kept in core
// (/v1/me/panes), so it's the same on each of your devices; an agent's tools then say so. Shared with
// the Mac.

struct PaneSettings: Codable, Hashable {
    /// agents may open, move and close your panes
    var agents = true
    /// handles of agents that may not
    var blocked: [String] = []
}

struct PanesSection: View {
    @Environment(AppModel.self) private var model
    @State private var settings: PaneSettings?
    @State private var problem: String?

    var body: some View {
        Section {
            if let settings {
                Toggle("Let agents arrange my panes", isOn: Binding(get: { settings.agents }, set: { on in
                    save { $0.agents = on }
                }))
                .accessibilityIdentifier("panes-agents")
                if settings.agents {
                    ForEach(settings.blocked, id: \.self) { handle in
                        LabeledContent("@\(handle)") {
                            Button("Allow") { save { $0.blocked.removeAll { $0 == handle } } }
                        }
                    }
                    if !agents.isEmpty {
                        Menu("Not this agent…") {
                            ForEach(agents, id: \.self) { handle in
                                Button("@\(handle)") { save { $0.blocked.append(handle) } }
                            }
                        }
                    }
                }
            } else if let problem {
                Text(problem).foregroundStyle(.secondary)
            } else {
                ProgressView()
            }
        } header: {
            Text("Panes")
        } footer: {
            Text("Agents you work with open, move and close panes beside their work, each change with Undo. They never see what's in a pane, and a shell still needs this device to sign.")
        }
        .task { await load() }
    }

    /// agents in the workspace that aren't blocked yet
    private var agents: [String] {
        model.members.filter { $0.isAgent && !(settings?.blocked.contains($0.handle) ?? false) }.map(\.handle).sorted()
    }

    private func load() async {
        guard let api = model.api else { return }
        do { settings = try await api.paneSettings() } catch { problem = "This board doesn't keep pane settings yet." }
    }

    /// shown at once, then saved; put back if core says no
    private func save(_ change: (inout PaneSettings) -> Void) {
        guard let api = model.api, var next = settings else { return }
        let before = next
        change(&next)
        settings = next
        Task {
            do { settings = try await api.savePaneSettings(next) } catch {
                settings = before
                model.notice = "Couldn't save that: \(LoadFailure(error).message)"
            }
        }
    }
}
