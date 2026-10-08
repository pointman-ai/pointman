import SwiftUI

// A terminal as a panel (Tiles; James, 649 [4311]): the app's one terminal (Support/Terminals.swift)
// drawn here rather than in the pane on the window's right, while the window has a terminal panel.
// With none open, it offers each machine's Open terminal, as the Machines page does: owners only,
// behind Touch ID, and only where a node takes terminals. A session opened elsewhere comes here too.

struct TerminalPanel: View {
    @Environment(AppModel.self) private var model
    @Environment(\.panelFocused) private var panelFocused
    /// the list has the keys (not a folder field): a digit opens that machine's terminal (MB-302)
    @FocusState private var listFocused: Bool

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
                    ForEach(Array(model.machines.prefix(9).enumerated()), id: \.element.id) { i, m in
                        VStack(alignment: .leading, spacing: Space.xs) {
                            HStack(spacing: Space.s) {
                                Text("\(i + 1)").font(.caption.monospacedDigit().weight(.semibold)).foregroundStyle(.secondary)
                                    .frame(width: 18, height: 18)
                                    .background(RoundedRectangle(cornerRadius: 4).fill(Color.primary.opacity(0.08)))
                                    .opacity(m.takesTerminals ? 1 : 0.4)
                                    .help(m.takesTerminals ? "Press \(i + 1) to open a terminal on \(m.machine)" : "")
                                Text(m.machine).font(.callout.weight(.semibold))
                            }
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
        // ⌘D, 3, 1: a shell on the first machine, in the folder it last opened in. Plain digits only
        // while the list has the keys: in a folder field they're typed, and ⌘1–9 stay the channels'
        .focusable()
        .focusEffectDisabled()
        .focused($listFocused)
        .onAppear { if panelFocused { listFocused = true } }
        .onKeyPress(characters: .decimalDigits, phases: .down) { press in
            guard press.modifiers.isEmpty, let n = Int(press.characters), n >= 1, n <= min(9, model.machines.count) else { return .ignored }
            let m = model.machines[n - 1]
            guard m.takesTerminals, model.canOpenTerminals, TerminalTyping.allowed else { return .ignored }
            Task { await model.openTerminal(.shell(on: m.machine, in: OpenTerminalRow.savedFolder(m.machine))) }
            return .handled
        }
        .task { await model.refreshStatus() }               // which machines take terminals now
    }
}
