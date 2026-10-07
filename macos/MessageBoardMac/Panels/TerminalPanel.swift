import SwiftUI

// A terminal as a panel (Tiles; James, 649 [4311]): the app's one terminal (Support/Terminals.swift)
// drawn here rather than in the pane on the window's right, while the window has a terminal panel.
// With none open, it offers each machine's Open terminal, as the Machines page does: owners only,
// behind Touch ID, and only where a node takes terminals. A session opened elsewhere comes here too.

struct TerminalPanel: View {
    @Environment(AppModel.self) private var model

    var body: some View {
        if let session = model.terminal {
            TerminalPane(session: session, inPanel: true)
        } else {
            opener
        }
    }

    private var opener: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: Space.m) {
                Label("Open a terminal", systemImage: "apple.terminal").font(.headline)
                if !model.canOpenTerminals {
                    Text("Only the workspace's owners open terminals.").foregroundStyle(.secondary)
                } else if model.machines.isEmpty {
                    ProgressView().controlSize(.small)
                } else {
                    ForEach(model.machines) { m in
                        VStack(alignment: .leading, spacing: Space.xs) {
                            Text(m.machine).font(.callout.weight(.semibold))
                            OpenTerminalRow(machine: m)
                        }
                    }
                }
                Text("An agent's session, opened from its thread, shows here too.")
                    .font(.caption).foregroundStyle(.tertiary)
            }
            .frame(maxWidth: 520, alignment: .leading)
            .padding(Space.xl)
            .frame(maxWidth: .infinity)
        }
        .task { await model.refreshStatus() }               // which machines take terminals now
    }
}
