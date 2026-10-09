import SwiftUI

// A terminal as a panel (Tiles; James, 649 [4311]): its own session (Support/Terminals.swift), so a
// window has as many as you open (James, 4841 [4843]). With none, it offers each machine's Open
// terminal, as the Machines page does: owners only, behind Touch ID, and only where a node takes
// terminals. A session opened elsewhere gets a panel of its own (Panels.placeTerminal).

struct TerminalPanel: View {
    @Environment(AppModel.self) private var model
    @Environment(Navigator.self) private var nav
    @Environment(\.panelFocused) private var panelFocused
    let panel: Panel
    /// the list has the keys (not a folder field): a digit opens that machine's terminal (MB-302)
    @FocusState private var listFocused: Bool

    private var session: TerminalSession? {
        guard let id = panel.content?.session else { return nil }
        return model.terminals.first { $0.id.uuidString == id }
    }

    var body: some View {
        Group {
            if let session {
                TerminalPane(session: session, inPanel: true, reopened: take, done: { take(nil) })
            } else {
                opener
            }
        }
        .onChange(of: session?.ended ?? false, initial: true) { _, ended in if ended { exited() } }
        .onDisappear {                              // the panel closed (⌘W): its terminal ends with it
            let id = panel.id, held = session
            DispatchQueue.main.async { if nav.panels.tree.panel(id) == nil, let held { model.dismissTerminal(held) } }
        }
    }

    /// Its shell exited or its agent's session ended: the panel closes, or goes back to Open a terminal
    /// with no line to open the same one again (`app.panes.terminal.on_exit`; James, 4841 [5609]).
    private func exited() {
        guard let s = session else { return }
        model.dismissTerminal(s)
        switch (model.config ?? AppConfig()).terminalOnExit {
        case .close where nav.panels.tree.leaves.count > 1:
            withAnimation(.snappy(duration: 0.2)) { nav.panels.close(panel.id) }
        case .close:
            nav.panels.set(panel.id, content: nil)          // the window's last panel stays, asking what goes in it
        case .retry:
            nav.panels.set(panel.id, content: PanelContent(kind: .terminal))
        }
    }

    /// This panel shows `s` now (nil: its opener again).
    private func take(_ s: TerminalSession?) {
        // what it opens is kept, so a closed one can open again in one click
        nav.panels.set(panel.id, content: PanelContent(kind: .terminal, session: s?.id.uuidString,
                                                       pane: s.map { PanelLayoutBridge.terminalSpec($0.target) } ?? panel.content?.pane))
    }

    /// what the layout says this panel opened, when it isn't open now
    private var saved: TerminalTarget? {
        guard case .object(let t)? = panel.content?.pane?.raw["terminal"], let machine = t["machine"]?.string else { return nil }
        if t["kind"]?.string == "session", let handle = t["handle"]?.string { return .session(handle, on: machine) }
        return .shell(on: machine, in: t["folder"]?.string)
    }

    private var opener: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: Space.m) {
                Label("Open a terminal", systemImage: "apple.terminal").font(.headline)
                if let again = saved, model.canOpenTerminals {
                    // the layout had one here (from core, or before a relaunch): one click opens it again
                    Button {
                        Task { await model.openTerminal(again) { take($0) } }
                    } label: {
                        Label("Open \(again.title)", systemImage: "arrow.clockwise")
                            .frame(maxWidth: .infinity, alignment: .leading)
                    }
                    .buttonStyle(.borderedProminent)
                    .keyboardShortcut(.defaultAction)
                    .accessibilityIdentifier("terminal-reopen")
                }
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
                            OpenTerminalRow(machine: m) { take($0) }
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
            Task { await model.openTerminal(.shell(on: m.machine, in: OpenTerminalRow.savedFolder(m.machine))) { take($0) } }
            return .handled
        }
        .task { await model.refreshStatus() }               // which machines take terminals now
    }
}
