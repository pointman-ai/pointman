import SwiftUI

// Settings › Panes (docs/dev/panes.md, "Agents drive panes"; MB-345): agents arrange the panes of the
// person they work for unless that person turns it off, for all of them or for some. Two of your
// settings (`app.panes.agents`, `app.panes.blocked`; docs/dev/config.md, MB-367), kept in core, so it's
// the same on each of your devices and in app.toml; an agent's tools then say so. Then how see-through
// panes and terminals are, and whose colours a terminal has (James, thread 5827 [6494]). Shared with the Mac.

struct PanesSection: View {
    @Environment(AppModel.self) private var model
    @FocusState private var stop: PaneLookStop?

    var body: some View {
        Section {
            // this device's own (James, thread 7235 [7331]): off, its panes are its own
            if let device = model.paneLayout?.device {
                Toggle("Share panes with my other devices", isOn: Binding(get: { device.shares }, set: { on in
                    Task { if let said = await model.sharePanes(on) { model.notice = "Couldn't change that: \(said)" } }
                }))
                .accessibilityIdentifier("panes-share")
            }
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
                OpacityRow(title: "Pane opacity", key: AppConfig.opacityKey, saved: settings.panesOpacity, stop: .panes, focus: $stop)
                    .accessibilityIdentifier("panes-opacity")
                OpacityRow(title: "Terminal opacity", key: AppConfig.terminalOpacityKey, saved: settings.terminalOpacity,
                           stop: .terminal, focus: $stop)
                    .accessibilityIdentifier("panes-terminal-opacity")
                terminalTheme(settings)
            } else {
                ProgressView()
            }
        } header: {
            Text("Panes")
        } footer: {
            Text("Each device has panes of its own, unless you share them: devices that share show the same ones. Agents you work with open, move and close panes beside their work, on the device they name, each change with Undo. They never see what's in a pane, and a shell still needs this device to sign. Below 100%, the theme's backdrop shows through panes and terminals. These follow you to each of your devices and to ~/.config/pointman/app.toml.")
        }
        .task { await model.refreshConfig() }
    }

    /// Whose colours a terminal has: the theme showing's (Automatic), or a theme's own.
    private func terminalTheme(_ settings: AppConfig) -> some View {
        let choices = PaneLooks.terminalThemes(ThemeRegistry.shared)
        // one the app doesn't know (yet) is drawn as Automatic, so it's shown as that
        let picked = choices.contains { $0.id == settings.terminalTheme } ? settings.terminalTheme : AppConfig.automaticTerminal
        let pick = { (id: String) in save { _ in [AppConfig.terminalThemeKey: .string(id)] } }
        return Picker("Terminal theme", selection: Binding(get: { picked }, set: pick)) {
            ForEach(choices) { Text($0.name).tag($0.id) }
        }
        .paneLookStop(.theme, $stop) { by in
            if let next = cycled(picked, in: choices.map(\.id), by: by) { pick(next) }
        }
        .accessibilityIdentifier("panes-terminal-theme")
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

/// Settings › Panes' choices for how panes look, apart from the views.
enum PaneLooks {
    /// an opacity's step: 5%
    static let step = 0.05

    /// An opacity `by` steps on, in whole percents, kept to 10–100%.
    static func stepped(_ value: Double, by: Int) -> Double {
        min(1, max(AppConfig.leastOpacity, ((value + step * Double(by)) * 100).rounded() / 100))
    }

    struct Choice: Identifiable, Equatable {
        let id: String
        let name: String
    }

    /// A terminal's themes to pick from: Automatic, then each theme with terminal colours of its own, by name.
    static func terminalThemes(_ themes: ThemeRegistry) -> [Choice] {
        let own = themes.all.filter { $0.terminal != nil }
            .sorted { ($0.name.lowercased(), $0.id) < ($1.name.lowercased(), $1.id) }
        return [Choice(id: AppConfig.automaticTerminal, name: "Automatic")] + own.map { Choice(id: $0.id, name: $0.name) }
    }
}

/// An opacity, 10–100%: shown as it moves, and saved once it rests, so a drag or held keys are one change.
private struct OpacityRow: View {
    @Environment(AppModel.self) private var model
    let title: String
    let key: String
    /// as your settings have it
    let saved: Double
    let stop: PaneLookStop
    var focus: FocusState<PaneLookStop?>.Binding
    /// while it moves, and until it's saved
    @State private var moving: Double?
    @State private var saving: Task<Void, Never>?

    var body: some View {
        let value = moving ?? saved
        let slider = Slider(value: Binding(get: { value }, set: { set($0) }), in: AppConfig.leastOpacity...1)
            .accessibilityLabel(title)
        let percent = Text(value, format: .percent.precision(.fractionLength(0))).monospacedDigit().foregroundStyle(.secondary)
        Group {
            #if os(macOS)
            LabeledContent(title) {             // the Mac's form: its name on the left, as each row there
                HStack(spacing: Space.s) {
                    slider
                    percent.frame(minWidth: 36, alignment: .trailing)
                }
            }
            #else
            VStack(alignment: .leading, spacing: Space.xs) {
                HStack {
                    Text(title)
                    Spacer()
                    percent
                }
                slider
            }
            #endif
        }
        .paneLookStop(stop, focus) { by in set(PaneLooks.stepped(value, by: by)) }
    }

    private func set(_ value: Double) {
        let value = PaneLooks.stepped(value, by: 0)
        moving = value
        saving?.cancel()
        saving = Task {
            try? await Task.sleep(for: .milliseconds(400))
            guard !Task.isCancelled else { return }
            await model.setConfig { [key] _ in [key: .number(value)] }
            if !Task.isCancelled { moving = nil }
        }
    }
}

/// A stop of Settings › Panes' looks on the Mac (James, 5179 [5994]: everything by keyboard): ↑ and ↓ move
/// between the two opacities and the terminal's theme, ← and → change the one you're on.
enum PaneLookStop: CaseIterable {
    case panes, terminal, theme
}

extension View {
    /// The stop `stop` of Settings › Panes' keys on the Mac, `change` being what ← and → do. Nothing on iOS.
    fileprivate func paneLookStop(_ stop: PaneLookStop, _ focus: FocusState<PaneLookStop?>.Binding,
                                  change: @escaping (Int) -> Void) -> some View {
        modifier(PaneLookKeys(stop: stop, focus: focus, change: change))
    }
}

private struct PaneLookKeys: ViewModifier {
    let stop: PaneLookStop
    var focus: FocusState<PaneLookStop?>.Binding
    let change: (Int) -> Void

    func body(content: Content) -> some View {
        #if os(macOS)
        content
            .focusable()
            .focused(focus, equals: stop)
            .onKeyPress(.downArrow) { move(1) }
            .onKeyPress(.upArrow) { move(-1) }
            .onKeyPress(.leftArrow) { change(-1); return .handled }
            .onKeyPress(.rightArrow) { change(1); return .handled }
        #else
        content
        #endif
    }

    private func move(_ by: Int) -> KeyPress.Result {
        let all = PaneLookStop.allCases
        guard let i = all.firstIndex(of: stop), all.indices.contains(i + by) else { return .ignored }
        focus.wrappedValue = all[i + by]
        return .handled
    }
}
