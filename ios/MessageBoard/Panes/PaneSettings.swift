import SwiftUI

// Settings › Panes (docs/dev/panes.md, "Agents drive panes"; MB-345): agents arrange the panes of the
// person they work for unless that person turns it off, for all of them or for some. Two of your
// settings (`app.panes.agents`, `app.panes.blocked`; docs/dev/config.md, MB-367), kept in core, so it's
// the same on each of your devices and in app.toml; an agent's tools then say so. Shared with the Mac.

struct PanesSection: View {
    @Environment(AppModel.self) private var model

    var body: some View {
        Section {
            if let settings = model.config {
                Toggle("Let agents arrange my panes", isOn: Binding(get: { settings.panesAgents }, set: { on in
                    save { _ in [AppConfig.agentsKey: .bool(on)] }
                }))
                .accessibilityIdentifier("panes-agents")
                if settings.panesAgents {
                    ForEach(settings.panesBlocked, id: \.self) { handle in
                        LabeledContent("@\(handle)") {
                            Button("Allow") { save { blocked($0.panesBlocked.filter { $0 != handle }) } }
                        }
                    }
                    if !agents.isEmpty {
                        Menu("Not this agent…") {
                            ForEach(agents, id: \.self) { handle in
                                Button("@\(handle)") { save { blocked($0.panesBlocked + [handle]) } }
                            }
                        }
                    }
                }
                Picker("When a terminal ends", selection: Binding(get: { settings.terminalOnExit }, set: { pick in
                    save { _ in [AppConfig.onExitKey: .string(pick.rawValue)] }
                })) {
                    Text("Close its pane").tag(AppConfig.OnExit.close)
                    Text("Back to Open a terminal").tag(AppConfig.OnExit.retry)
                }
                .accessibilityIdentifier("panes-terminal-on-exit")
                Picker("Pane bar", selection: Binding(get: { settings.panesBar }, set: { pick in
                    save { _ in [AppConfig.barKey: .string(pick.rawValue)] }
                })) {
                    Text("Always").tag(AppConfig.Bar.always)
                    Text("On hover").tag(AppConfig.Bar.hover)
                    Text("Hidden").tag(AppConfig.Bar.hidden)
                }
                .accessibilityIdentifier("panes-bar")
            } else {
                ProgressView()
            }
        } header: {
            Text("Panes")
        } footer: {
            Text("Agents you work with open, move and close panes beside their work, each change with Undo. They never see what's in a pane, and a shell still needs this device to sign. These follow you to each of your devices and to ~/.config/pointman/app.toml.")
        }
        .task { await model.refreshConfig() }
    }

    /// agents in the workspace that aren't blocked yet
    private var agents: [String] {
        let blocked = model.config?.panesBlocked ?? []
        return model.members.filter { $0.isAgent && !blocked.contains($0.handle) }.map(\.handle).sorted()
    }

    private func blocked(_ handles: [String]) -> [String: JSONValue] {
        [AppConfig.blockedKey: .array(handles.map(JSONValue.string))]
    }

    /// shown at once, then saved with the version it was read at; put back if core says no
    private func save(_ change: @escaping (AppConfig) -> [String: JSONValue]) {
        Task { await model.setConfig(change) }
    }
}
