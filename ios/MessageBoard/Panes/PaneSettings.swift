import SwiftUI

// Panes' settings, on the pages they belong to (channel 649 [9176]: Settings › Panes held five topics). Agents
// arrange the panes of the person they work for unless that person turns it off, for all of them or for some
// (docs/dev/panes.md, "Agents drive panes"; MB-345): Agents & Extensions. How see-through panes are and their
// bar: Appearance. A terminal's end, colours and see-through: Terminals (James, channel 5827 [6494]). Whether this
// device shares its panes: General. Your settings (`app.panes.*`; docs/dev/config.md, MB-367) are kept in core,
// so each is the same on your devices and in app.toml; a value set in a group's or device's file says which,
// small, and a change goes to that file. Shared with the Mac.

/// Settings › General › Panes: whether this device shows the same panes as your others (James, channel 7235
/// [7331]: off, its panes are its own).
struct SharePanesSection: View {
    @Environment(AppModel.self) private var model

    var body: some View {
        if let device = model.paneLayout?.device {
            let share = { (on: Bool) in
                Task { if let said = await model.sharePanes(on) { model.notice = "Couldn't change that: \(said)" } }
            }
            Section {
                Toggle("Share panes with my other devices", isOn: Binding(get: { device.shares }, set: { share($0) }))
                    .settingStop(SettingsItem.sharePanes.id, activate: { _ = share(!device.shares) })
                    .accessibilityIdentifier("panes-share")
            } header: {
                Text("Panes")
            } footer: {
                Text("Each device has panes of its own, unless you share them: devices that share show the same ones.")
            }
        }
    }
}

/// Settings › Appearance › Panes: a pane's bar and how see-through panes are.
struct PaneLookSection: View {
    @Environment(AppModel.self) private var model

    var body: some View {
        Section {
            if let settings = model.config {
                let pick = { (bar: AppConfig.Bar) in model.saveConfig { _ in [AppConfig.barKey: .string(bar.rawValue)] } }
                Picker(selection: Binding(get: { settings.panesBar }, set: pick)) {
                    Text("Always").tag(AppConfig.Bar.always)
                    Text("On hover").tag(AppConfig.Bar.hover)
                    Text("Hidden").tag(AppConfig.Bar.hidden)
                } label: { SettingName("Pane bar", settings.file(AppConfig.barKey)) }
                .settingStop(SettingsItem.paneBar.id, change: { by in
                    if let next = cycled(settings.panesBar, in: [.always, .hover, .hidden], by: by) { pick(next) }
                })
                .accessibilityIdentifier("panes-bar")
                OpacityRow(title: "Pane opacity", key: AppConfig.opacityKey, saved: settings.panesOpacity,
                           file: settings.file(AppConfig.opacityKey), item: .paneOpacity)
                    .accessibilityIdentifier("panes-opacity")
            } else {
                MarkLoader()
            }
        } header: {
            Text("Panes")
        } footer: {
            Text("Below 100%, the theme's backdrop shows through panes. These follow you to each of your devices and to ~/.config/pointman/app.toml, \(SettingFrom.unless(model.config?.device)).")
        }
        .task { await model.refreshConfig() }
    }
}

/// Settings › Terminals: what a terminal pane does when it ends, whose colours it has, and how see-through it is.
struct TerminalSettingsSection: View {
    @Environment(AppModel.self) private var model

    var body: some View {
        Section {
            if let settings = model.config {
                let pick = { (onExit: AppConfig.OnExit) in model.saveConfig { _ in [AppConfig.onExitKey: .string(onExit.rawValue)] } }
                Picker(selection: Binding(get: { settings.terminalOnExit }, set: pick)) {
                    Text("Close its pane").tag(AppConfig.OnExit.close)
                    Text("Back to Open a terminal").tag(AppConfig.OnExit.retry)
                } label: { SettingName("When a terminal ends", settings.file(AppConfig.onExitKey)) }
                .settingStop(SettingsItem.onExit.id, change: { by in
                    if let next = cycled(settings.terminalOnExit, in: [.close, .retry], by: by) { pick(next) }
                })
                .accessibilityIdentifier("panes-terminal-on-exit")
                terminalTheme(settings)
                OpacityRow(title: "Terminal opacity", key: AppConfig.terminalOpacityKey, saved: settings.terminalOpacity,
                           file: settings.file(AppConfig.terminalOpacityKey), item: .terminalOpacity)
                    .accessibilityIdentifier("panes-terminal-opacity")
            } else {
                MarkLoader()
            }
        } header: {
            Text("Terminal panes")
        } footer: {
            Text("Below 100%, the theme's backdrop shows behind a terminal's text. These follow you to each of your devices and to ~/.config/pointman/app.toml, \(SettingFrom.unless(model.config?.device)).")
        }
        .task { await model.refreshConfig() }
    }

    /// Whose colours a terminal has: the theme showing's (Automatic), or a theme's own.
    private func terminalTheme(_ settings: AppConfig) -> some View {
        let choices = PaneLooks.terminalThemes(ThemeRegistry.shared)
        // one the app doesn't know (yet) is drawn as Automatic, so it's shown as that
        let picked = choices.contains { $0.id == settings.terminalTheme } ? settings.terminalTheme : AppConfig.automaticTerminal
        let pick = { (id: String) in model.saveConfig { _ in [AppConfig.terminalThemeKey: .string(id)] } }
        return Picker(selection: Binding(get: { picked }, set: pick)) {
            ForEach(choices) { Text($0.name).tag($0.id) }
        } label: { SettingName("Terminal theme", settings.file(AppConfig.terminalThemeKey)) }
        .settingStop(SettingsItem.terminalTheme.id, change: { by in
            if let next = cycled(picked, in: choices.map(\.id), by: by) { pick(next) }
        })
        .accessibilityIdentifier("panes-terminal-theme")
    }
}

/// Settings › Agents & Extensions › Agents: whether agents may open, move and close your panes, and which may not.
struct AgentPanesSection: View {
    @Environment(AppModel.self) private var model

    var body: some View {
        Section {
            if let settings = model.config {
                let allow = { (on: Bool) in model.saveConfig { _ in [AppConfig.agentsKey: .bool(on)] } }
                Toggle(isOn: Binding(get: { settings.panesAgents }, set: allow)) {
                    SettingName("Let agents arrange my panes", settings.file(AppConfig.agentsKey))
                }
                .settingStop(SettingsItem.agentPanes.id, activate: { allow(!settings.panesAgents) })
                .accessibilityIdentifier("panes-agents")
                if settings.panesAgents {
                    ForEach(settings.panesBlocked, id: \.self) { handle in
                        let unblock = { model.saveConfig { blocked($0.panesBlocked.filter { $0 != handle }) } }
                        LabeledContent {
                            Button("Allow", action: unblock)
                        } label: {
                            VStack(alignment: .leading, spacing: 2) {
                                HStack(spacing: 4) {                    // the agent opens its profile (MB-660)
                                    Text("Not")
                                    RefLink("@\(handle)", Ref.member(handle))
                                        .settingRef("agents.blocked.\(handle)", Ref.member(handle))
                                }
                                if let file = settings.file(AppConfig.blockedKey) { SettingFrom(file) }
                            }
                        }
                        .settingStop("agents.blocked.\(handle)", activate: unblock, delete: unblock)
                    }
                    if !agents.isEmpty {
                        Menu("Not this agent…") {
                            ForEach(agents, id: \.self) { handle in
                                Button("@\(handle)") { model.saveConfig { blocked($0.panesBlocked + [handle]) } }
                            }
                        }
                        .settingStop("agents.block")
                        .accessibilityIdentifier("panes-block")
                    }
                }
            } else {
                MarkLoader()
            }
        } header: {
            Text("Agents")
        } footer: {
            Text("Agents you work with open, move and close panes beside their work, on the device they name, each change with Undo. They never see what's in a pane, and a shell still needs this device to sign.")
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
}

extension AppModel {
    /// A change to your settings from Settings: shown at once, then saved with the version it was read at, to
    /// the file the value comes from; put back if core says no.
    func saveConfig(_ change: @escaping (AppConfig) -> [String: JSONValue]) {
        Task { await setConfig(change) }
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
    /// the group's or device's file it comes from (AppConfig.file)
    let file: String?
    /// its stop on the Mac and its search item
    let item: SettingsItem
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
            LabeledContent {                    // the Mac's form: its name on the left, as each row there
                HStack(spacing: Space.s) {
                    slider
                    percent.frame(minWidth: 36, alignment: .trailing)
                }
            } label: { SettingName(title, file) }
            #else
            VStack(alignment: .leading, spacing: Space.xs) {
                HStack {
                    Text(title)
                    Spacer()
                    percent
                }
                if let file { SettingFrom(file) }
                slider
            }
            #endif
        }
        .settingStop(item.id, change: { by in set(PaneLooks.stepped(value, by: by)) })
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

/// A setting's name in Settings and, when its value comes from a group's or device's file, that file under
/// it, small (docs/dev/config.md, "Per device and per group"); just the name for app.toml's and a default.
struct SettingName: View {
    let title: String
    let file: String?

    init(_ title: String, _ file: String?) {
        self.title = title
        self.file = file
    }

    var body: some View {
        if let file {
            VStack(alignment: .leading, spacing: 2) {
                Text(title)
                SettingFrom(file)
            }
        } else {
            Text(title)
        }
    }
}

/// "from app.mobile.toml": where a setting's value comes from, small.
struct SettingFrom: View {
    let file: String

    init(_ file: String) { self.file = file }

    static func text(_ file: String) -> String { "from \(file)" }

    /// The end of a Settings footer's "These follow you to each of your devices and to app.toml, …".
    static func unless(_ device: String?) -> String {
        let own = device.map { " (this device's is app.\($0).toml)" } ?? ""
        return "unless a group's or a device's file there sets one\(own)"
    }

    var body: some View {
        Text(Self.text(file)).font(.caption).foregroundStyle(.secondary)
    }
}
