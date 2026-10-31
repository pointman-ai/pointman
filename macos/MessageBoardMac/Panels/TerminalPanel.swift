import SwiftUI

// A terminal as a panel (Tiles; James, 649 [4311]): its own session (Support/Terminals.swift), so a
// window has as many as you open (James, 4841 [4843]). With none, it offers each machine's Open
// terminal, as the Machines page does: owners only, and only where a node takes
// terminals. A session opened elsewhere gets a panel of its own (Panels.placeTerminal).

struct TerminalPanel: View {
    @Environment(AppModel.self) private var model
    @Environment(Navigator.self) private var nav
    @Environment(\.panelFocused) private var panelFocused
    let panel: Panel

    private var session: TerminalSession? {
        guard let id = panel.content?.session else { return nil }
        return model.terminals.first { $0.id.uuidString == id }
    }

    var body: some View {
        Group {
            if let session {
                TerminalPane(session: session, reopened: take, done: { take(nil) })
            } else {
                opener
            }
        }
        .onChange(of: session?.ended ?? false, initial: true) { _, ended in if ended { exited() } }
        // an agent's pane with a shell for it to type in opens by itself, once (thread 7347 [7365])
        .task(id: saved?.paneRef) { if session == nil { await model.openForAgent(saved) { take($0) } } }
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
                                                       pane: s.map { PanelLayoutBridge.terminalSpec($0.target, keeping: panel.content?.pane) } ?? panel.content?.pane))
    }

    /// what the layout says this panel opened, when it isn't open now
    private var saved: TerminalTarget? { PanelLayoutBridge.terminalTarget(panel.content?.pane) }

    /// Open a terminal, by keyboard (KeyPicker; James, 5179 [5994]): each machine's shell in the folder it
    /// last opened in, its number opening it (⌘D, 3, 1 as before); type a folder (~/… or /…) to open the
    /// shell there instead; Return opens again what this panel had, while nothing's typed. Esc puts the
    /// panel back to "What goes here?".
    private var opener: some View {
        VStack(spacing: Space.m) {
            if !model.canOpenTerminals {
                Label("Open a terminal", systemImage: "apple.terminal").font(.headline)
                Text("Only the workspace's owners open terminals.").foregroundStyle(.secondary)
            } else if model.machines.isEmpty {
                Label("Open a terminal", systemImage: "apple.terminal").font(.headline)
                MarkLoader().controlSize(.small)
            } else {
                KeyPicker(title: "Open a terminal", prompt: "Find a machine, or type a folder (~/…)", rows: rows,
                          numbered: true, focusWhen: panelFocused, typed: folderRows, preferred: saved == nil ? nil : "again",
                          pick: { r, typed in open(r, typed: typed) },
                          back: { [panels = nav.panels, id = panel.id] in panels.set(id, content: nil) },
                          numbersIn: panel.id)
                Text("A shell is sealed between this Mac and its machine. An agent's session, opened from its thread, shows here too.")
                    .font(.caption).foregroundStyle(.tertiary).multilineTextAlignment(.center).frame(maxWidth: 320)
            }
        }
        .padding(Space.xl)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .task { await model.refreshStatus() }               // which machines take terminals now
    }

    /// each machine's shell (the first nine numbered), then this panel's last one again
    private var rows: [KeyPick] {
        let shells = model.machines.prefix(9).map { m in
            let folder = OpenTerminalRow.savedFolder(m.machine)
            return KeyPick(id: "shell:\(MachineNames.shared.name(m.machine))", title: "Shell on \(MachineNames.shared.name(m.machine))", detail: folder.isEmpty ? "home" : folder,
                           mark: .symbol("apple.terminal"),
                           unavailable: !m.takesTerminals ? "no terminals yet" : TerminalTyping.allowed ? nil : "typing is off")
        }
        guard let again = saved else { return shells }
        return shells + [KeyPick(id: "again", title: "Open \(again.title) again", mark: .symbol("arrow.clockwise"), action: true)]
    }

    /// a folder typed: a shell there on each machine that takes terminals
    private func folderRows(_ typed: String) -> [KeyPick] {
        let folder = typed.trimmingCharacters(in: .whitespaces)
        guard folder.hasPrefix("~") || folder.hasPrefix("/") else { return [] }
        return model.machines.filter(\.takesTerminals).map { m in
            KeyPick(id: "folder:\(MachineNames.shared.name(m.machine))", title: "Shell on \(MachineNames.shared.name(m.machine)) in \(folder)", mark: .symbol("folder"))
        }
    }

    private func open(_ r: KeyPick, typed: String) {
        guard model.canOpenTerminals, TerminalTyping.allowed else { return }
        if r.id == "again", let again = saved {
            Task { await model.openTerminal(again) { take($0) } }
        } else if r.id.hasPrefix("shell:") {
            let machine = String(r.id.dropFirst("shell:".count))
            Task { await model.openTerminal(.shell(on: machine, in: OpenTerminalRow.savedFolder(machine))) { take($0) } }
        } else if r.id.hasPrefix("folder:") {
            let machine = String(r.id.dropFirst("folder:".count)), folder = typed.trimmingCharacters(in: .whitespaces)
            OpenTerminalRow.saveFolder(folder, for: machine)
            Task { await model.openTerminal(.shell(on: machine, in: folder)) { take($0) } }
        }
    }
}
