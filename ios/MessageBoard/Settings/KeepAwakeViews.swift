import SwiftUI

// Settings › Machines (MB-782; loupe's page, pointman://asset/3710): each machine, what it's doing now, and its own page
// with Keep awake first. Saves as you go; the Mac has keys for it (↑↓, Return, 1–4, S, Z, ⌫, Esc). Shared with the Mac.

/// The small mark beside a machine's name: a sun when it's kept awake (the accent, the app's "at work" colour), a grey
/// slashed sun when it should be but something stops it, a moon while a "let it sleep" session runs; nothing otherwise.
struct AwakeMark: View {
    let status: AwakeStatus?
    var settings: KeepAwakeSettings?
    var size: CGFloat = 13

    var body: some View {
        if let kind = AwakeWords.mark(status, settings: settings) {
            Image(systemName: kind.symbol)
                .font(.system(size: size, weight: .semibold))
                .foregroundStyle(kind == .awake ? Tone.working : Color.secondary)
                .overlay { if kind == .blocked { Slash().stroke(Color.secondary, lineWidth: 1.4).frame(width: size, height: size) } }
                .accessibilityLabel(AwakeWords.status(status, settings: settings))
                .accessibilityIdentifier("awake-mark")
                #if os(macOS)
                .help(AwakeWords.status(status, settings: settings))
                #endif
        }
    }

    private struct Slash: Shape {
        func path(in r: CGRect) -> Path {
            var p = Path()
            p.move(to: CGPoint(x: r.minX + 1, y: r.maxY - 1))
            p.addLine(to: CGPoint(x: r.maxX - 1, y: r.minY + 1))
            return p
        }
    }
}

/// The node a machine's page is about: the one that reports settings, else any online, else the first
extension MachineNodes {
    var settingsNode: NodeInfo? {
        nodes.first { $0.settings != nil || $0.settingsVersion != nil } ?? nodes.first(where: \.online) ?? nodes.first
    }
}

// MARK: the list

/// One machine in Settings › Machines: its name, what it's doing now (Words › Status), and its awake mark.
struct MachineSettingsRow: View {
    @Environment(\.dynamicTypeSize) private var typeSize
    let machine: MachineNodes

    var body: some View {
        let node = machine.settingsNode
        HStack(spacing: Space.m) {
            MachineDot(online: machine.online)
            VStack(alignment: .leading, spacing: 2) {
                Text(MachineNames.shared.name(machine.machine)).fontWeight(.semibold)
                Text(line).font(.caption).foregroundStyle(.secondary).lineLimit(typeSize.isAccessibilitySize ? 4 : 1)
            }
            Spacer(minLength: Space.s)
            AwakeMark(status: machine.online ? node?.awake : nil, settings: node?.settings?.keepAwake)
        }
        .padding(.vertical, 2)
        .accessibilityElement(children: .combine)
        .accessibilityIdentifier("machine-settings-\(machine.machine)")
    }

    /// "Kept awake · 2 agent runs", "Sleeps as usual", "Offline · last seen 3 h ago"
    var line: String {
        let node = machine.settingsNode
        guard machine.online else {
            return "Offline · last seen \(AwakeWords.ago(machine.nodes.compactMap(\.lastSeen).max()))"
        }
        guard let node, node.settings != nil || node.awake != nil else { return "Update its node to change this here" }
        return AwakeWords.status(node.awake, settings: node.settings?.keepAwake)
    }
}

/// Settings › Machines on the iPhone and iPad: the list, each machine opening its page.
struct MachineSettingsList: View {
    @Environment(AppModel.self) private var model

    var body: some View {
        Section {
            if model.machines.isEmpty {
                Text(model.status == nil ? "Loading…" : "No machine has checked in yet.").foregroundStyle(.secondary)
                    .settingStop(SettingsItem.machines.id)
            }
            ForEach(model.machines) { m in
                #if os(iOS)
                NavigationLink { MachineSettingsPage(machine: m.machine) } label: { MachineSettingsRow(machine: m) }
                #else
                Button { MachineSettingsNav.shared.open(m.machine) } label: { MachineSettingsRow(machine: m).contentShape(Rectangle()) }
                    .buttonStyle(.plain)
                    .settingStop(m.id == model.machines.first?.id ? SettingsItem.machines.id : "machines.machine.\(m.machine)",
                                 activate: { MachineSettingsNav.shared.open(m.machine) })
                #endif
            }
        } footer: {
            Text("Each machine's own settings, kept in its node.toml. Changes reach an offline machine when it's back.")
        }
    }
}

/// The Mac's page: which machine is open (nil: the list). One machine opens at once.
@MainActor @Observable
final class MachineSettingsNav {
    static let shared = MachineSettingsNav()
    var open: String?

    func open(_ machine: String) { open = machine }
    func close() { open = nil }
}

/// What Settings › Machines draws: the list, and on the Mac a machine's page in its place once opened.
struct MachineSettingsContent: View {
    @Environment(AppModel.self) private var model
    #if os(macOS)
    private var nav: MachineSettingsNav { .shared }
    #endif

    var body: some View {
        #if os(macOS)
        if let open = nav.open ?? (model.machines.count == 1 ? model.machines[0].machine : nil), model.machines.contains(where: { $0.machine == open }) {
            MachineSettingsSections(machine: open, back: model.machines.count > 1 ? { nav.close() } : nil)
        } else {
            MachineSettingsList()
        }
        #else
        MachineSettingsList()
        #endif
    }
}

#if os(iOS)
/// A machine's page, pushed (iPhone and iPad).
struct MachineSettingsPage: View {
    let machine: String

    var body: some View {
        List { MachineSettingsSections(machine: machine, back: nil) }
            .lookSky()
            .navigationTitle(MachineNames.shared.name(machine))
            .navigationBarTitleDisplayMode(.inline)
    }
}
#endif

// MARK: a machine's sections

/// The machine's status, For now, Keep awake, Battery and display, and Times: the sections of its page.
struct MachineSettingsSections: View {
    @Environment(AppModel.self) private var model
    let machine: String
    /// the Mac with several machines: Esc and ← go back to the list
    let back: (() -> Void)?

    var body: some View {
        if let m = model.machines.first(where: { $0.machine == machine }), let node = m.settingsNode {
            KeepAwakeSections(machine: m, node: node, back: back)
                .id(machine)
        } else {
            Section { Text("This machine isn't known yet.").foregroundStyle(.secondary) }
        }
    }
}

extension EnvironmentValues {
    /// renders and tests: the page starts from this editor, in the phase it's in
    @Entry var awakeEditorSeed: AwakeEditor? = nil
}

struct KeepAwakeSections: View {
    @Environment(AppModel.self) private var model
    @Environment(\.awakeEditorSeed) private var seed
    let machine: MachineNodes
    let node: NodeInfo
    let back: (() -> Void)?
    @State private var editor: AwakeEditor?
    @State private var until = Date().addingTimeInterval(3600)
    @State private var asking = false
    @State private var editing: WindowDraft?

    var body: some View {
        let editor = editor ?? seed ?? AwakeEditor(node: node, backend: model.awakeBackend)
        Group {
            if self.editor == nil { Color.clear.frame(height: 0).onAppear { self.editor = editor } }
            KeepAwakeBody(editor: editor, machine: machine, back: back, asking: $asking, until: $until, editing: $editing)
        }
        .onChange(of: node) { _, fresh in editor.update(from: fresh) }
        .onChange(of: model.jobTick) { _, tick in if let tick { editor.jobChanged("job_\(tick.id)") } }
    }
}

struct WindowDraft: Identifiable, Equatable {
    var id = UUID()
    var index: Int?
    var window: AwakeWindow
}

struct KeepAwakeBody: View {
    @Environment(AppModel.self) private var model
    @Environment(\.dynamicTypeSize) private var typeSize
    @Environment(\.settingStops) private var stops
    @Environment(\.openURL) private var openURL
    @Bindable var editor: AwakeEditor
    let machine: MachineNodes
    let back: (() -> Void)?
    @Binding var asking: Bool
    @Binding var until: Date
    @Binding var editing: WindowDraft?

    private var name: String { MachineNames.shared.name(machine.machine) }
    private var settings: KeepAwakeSettings { editor.settings ?? KeepAwakeSettings() }
    private var canChange: Bool { model.canChangeSettings(of: machine.machine) }
    private var online: Bool { machine.online }

    var body: some View {
        if let note = notice {
            Section {
                Text(note).font(.callout).foregroundStyle(Tone.warm).accessibilityIdentifier("awake-notice")
                if case .unreadable = editor.phase {
                    Button("Retry") { Task { await editor.retry() } }.accessibilityIdentifier("awake-retry")
                }
            }
        }
        statusSection
            .onChange(of: settings.session) { _, now in
                // the session's row ended where the keys were: they go on to the first row under it, not nowhere
                if now == nil, stops?.current.wrappedValue == "machines.session" { stops?.current.wrappedValue = "machines.hour" }
            }
        if !editor.supported {
            Section {
                Text("Its node is too old to change this here.").foregroundStyle(.secondary)
                if let need = nodeUpdate, UpkeepModel.canFix(need, me: model.me?.handle, role: model.workspaceRole) {
                    updateRow(need)
                } else if let v = editor.node.version {
                    Text("It runs v\(v).").font(.caption).foregroundStyle(.secondary)
                }
            }
        } else {
            forNow
            modes
            battery
            if settings.shownMode == .schedule { times }
            if !canChange {
                Section { Text(AwakeAccess.readOnlyWords(approvedBy: model.approver(of: machine.machine))).font(.caption).foregroundStyle(.secondary) }
            }
        }
    }

    /// this machine's node, when Upkeep says it needs updating
    private var nodeUpdate: PartNeed? {
        model.upkeep.needs.first { $0.machine == machine.machine && $0.part.kind == "node" && $0.action == "update" }
    }

    /// "Update mac-m4's node" with "0.4.2 → 0.4.8" under it: Upkeep's own fix, and its words while it runs
    private func updateRow(_ need: PartNeed) -> some View {
        let progress = model.upkeep.progress[need.id]
        return Button { updateNode(need) } label: {
            HStack {
                VStack(alignment: .leading, spacing: 2) {
                    Text("Update \(name)'s node")
                    Text(progress?.words ?? UpkeepModel.line(need.part, action: "update")).font(.caption)
                        .foregroundStyle(progress?.failed == true ? Tone.needsYou : Color.secondary)
                }
                Spacer()
                if progress?.running == true { ProgressView().controlSize(.small) }
            }
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .disabled(progress?.running == true)
        .settingStop("machines.update", activate: { updateNode(need) }, key: awakeKeys)
        .accessibilityIdentifier("awake-update-node")
    }

    private func updateNode(_ need: PartNeed) {
        let open = openURL
        Task {
            guard let api = model.api, let ws = try? await model.workspaceID(BoardV1(api)) else { return }
            model.upkeep.start([need], api: api, ws: ws) { url in open(url) }
        }
    }

    /// the line at the top after a conflict, or the machine being offline
    private var notice: String? {
        if case .unreadable(let why) = editor.phase {
            return "\(name)'s node.toml doesn't read, so nothing was changed: \(why). Fix ~/.config/pointman/node.toml there, then Retry."
        }
        if editor.phase == .conflict {
            return "Changed on \(name) meanwhile, so this is what it has now. Your change wasn't saved."
        }
        if !online { return "\(name) is offline · last seen \(Fmt.ago(machine.nodes.compactMap(\.lastSeen).max())). Changes take effect when it's back." }
        return nil
    }

    // MARK: status

    private var statusSection: some View {
        Section {
            HStack(alignment: .top, spacing: Space.m) {
                AwakeMark(status: online ? editor.status : nil, settings: settings, size: 20)
                    .frame(width: 24)
                VStack(alignment: .leading, spacing: 2) {
                    Text(AwakeWords.status(editor.status, settings: settings)).fontWeight(.semibold)
                        .foregroundStyle(online ? Color.primary : Color.secondary)
                    if let d = AwakeWords.detail(editor.status, settings: settings) {
                        Text(d).font(.caption).foregroundStyle(.secondary)
                    }
                }
            }
            .accessibilityElement(children: .combine)
        } header: {
            #if os(macOS)
            if back != nil { Text("Machines › \(name)") } else { Text(name) }
            #endif
        }
    }

    // MARK: for now

    @ViewBuilder private var forNow: some View {
        Section("For now") {
            if let session = settings.session {
                HStack {
                    VStack(alignment: .leading, spacing: 2) {
                        Text(AwakeWords.sessionTitle(session)).fontWeight(.medium)
                        if let note = AwakeWords.sessionNote(session, me: model.me?.handle) {
                            Text(note).font(.caption).foregroundStyle(.secondary)
                        }
                    }
                    Spacer()
                    spinner("keep_awake.session")
                    Button("End now") { save(.session(nil)) }
                        .buttonStyle(.borderless).foregroundStyle(Tone.working)
                        .accessibilityIdentifier("awake-end")
                }
                .settingStop("machines.session", activate: { save(.session(nil)) }, delete: { save(.session(nil)) }, key: awakeKeys)
            }
            do {
                action("Keep awake for an hour", key: "machines.hour") { start(hours: 1) }
                action("Keep awake for 3 hours", key: "machines.three") { start(hours: 3) }
                #if os(macOS)
                action("Keep awake until…", shortcut: "S", key: "machines.for") { foldUntil(open: !asking) }
                if asking { untilRow }
                #else
                action("Keep awake until…", key: "machines.until", chevron: true) { asking = true }
                #endif
                action("Keep awake until I turn it off", key: "machines.off") { save(.session(AwakeSession(awake: true, until: nil, by: model.me?.handle, why: nil))) }
                action("Let it sleep for an hour", shortcut: "Z", key: "machines.sleep") { start(hours: 1, awake: false) }
            }
            if let m = failed(["keep_awake.session"]) { failure(m) }
        }
        .disabled(!canChange)
        #if !os(macOS)
        .popover(isPresented: $asking) { untilPicker }
        #endif
    }

    private func action(_ title: String, shortcut: String? = nil, key: String, chevron: Bool = false, _ run: @escaping () -> Void) -> some View {
        Button(action: run) {
            HStack {
                Text(title)
                Spacer()
                #if os(macOS)
                if let shortcut { Text(shortcut).font(.caption.monospaced()).foregroundStyle(.secondary) }
                #endif
                if chevron { Image(systemName: "chevron.right").font(.caption.weight(.semibold)).foregroundStyle(.tertiary) }
            }
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .settingStop(key, activate: run, key: awakeKeys)
        .accessibilityIdentifier(key)
    }

    #if os(macOS)
    /// S (or Return on "Keep awake until…") opens it under the row: ↑↓ change the time, Return starts the hold, Esc folds it away
    private var untilRow: some View {
        HStack {
            DatePicker("Until", selection: $until, in: Date()..., displayedComponents: [.date, .hourAndMinute])
                .datePickerStyle(.field).labelsHidden()
                .onKeyPress(.escape) {
                    // Esc folds the row and leaves the keys on "Keep awake until…": it never reaches the page's back
                    foldUntil(open: false)
                    return .handled
                }
                // the field is an NSDatePicker: it takes Esc as cancelOperation before SwiftUI's key press sees it
                .onExitCommand { foldUntil(open: false) }
            Spacer()
            Button("Keep awake") { startUntil() }.buttonStyle(.borderless).foregroundStyle(Tone.working)
        }
        .padding(.leading, Space.m)
        .settingStop("machines.untilrow", activate: { startUntil() }, change: { by in until = max(Date(), until.addingTimeInterval(Double(by) * 900)) }, key: awakeKeys)
        .accessibilityIdentifier("awake-until-row")
    }
    #endif

    /// the date row opens under "Keep awake until…" with the keys on it, and folds away with the keys back on its row
    private func foldUntil(open: Bool) {
        asking = open
        #if os(macOS)
        stops?.current.wrappedValue = open ? "machines.untilrow" : "machines.for"
        #endif
    }

    private func startUntil() {
        foldUntil(open: false)
        save(.session(AwakeSession(awake: true, until: until, by: model.me?.handle, why: nil)))
    }

    private var untilPicker: some View {
        VStack(spacing: Space.m) {
            DatePicker("Until", selection: $until, in: Date()..., displayedComponents: [.date, .hourAndMinute])
            Button("Keep awake") {
                asking = false
                save(.session(AwakeSession(awake: true, until: until, by: model.me?.handle, why: nil)))
            }
            .keyboardShortcut(.defaultAction)
        }
        .padding()
        .frame(minWidth: 260)
    }

    private func start(hours: Double, awake: Bool = true) {
        save(.session(AwakeSession(awake: awake, until: Date().addingTimeInterval(hours * 3600), by: model.me?.handle, why: nil)))
    }

    // MARK: the modes

    private var modes: some View {
        Section {
            ForEach(Array(AwakeMode.picks.enumerated()), id: \.element) { i, mode in
                modeRow(mode, number: i + 1)
            }
            #if os(macOS)
            if settings.shownMode == .working { lingerRow }
            #endif
            if let m = failed(["keep_awake.mode", "keep_awake.linger"]) { failure(m) }
        } header: {
            Text("Keep awake")
        } footer: {
            if let sav = savingNote { sav }
        }
        .disabled(!canChange)
    }

    @ViewBuilder private func modeRow(_ mode: AwakeMode, number: Int) -> some View {
        let on = settings.shownMode == mode
        Button { save(.mode(mode)) } label: {
            HStack(alignment: .firstTextBaseline, spacing: Space.m) {
                Image(systemName: "checkmark").font(.body.weight(.semibold)).foregroundStyle(Tone.working)
                    .opacity(on ? 1 : 0).frame(width: 18)
                VStack(alignment: .leading, spacing: 2) {
                    Text(mode.title)
                    Text(mode.blurb(linger: settings.shownLinger, os: os)).font(.caption).foregroundStyle(.secondary)
                }
                Spacer(minLength: 0)
                spinner("keep_awake.mode", only: on)
                #if os(macOS)
                Text("\(number)").font(.caption.monospaced()).foregroundStyle(.secondary)
                #endif
            }
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityAddTraits(on ? .isSelected : [])
        .accessibilityIdentifier("awake-mode-\(mode.rawValue)")
        .settingStop("machines.mode.\(mode.rawValue)", activate: { save(.mode(mode)) }, key: awakeKeys)
    }

    private var os: String { AwakeWords.osName(machine.nodes.first?.platform) }

    private var lingerRow: some View {
        HStack {
            Text("and after work ends for").font(.callout).foregroundStyle(.secondary).padding(.leading, 18 + Space.m)
            Spacer()
            Picker("Linger", selection: Binding(get: { settings.shownLinger }, set: { save(.linger($0)) })) {
                ForEach([300.0, 600, 1800, 3600], id: \.self) { Text(AwakeWords.duration($0)).tag($0) }
            }
            .labelsHidden().fixedSize()
        }
        .settingStop("machines.linger", change: { by in
            let all = [300.0, 600, 1800, 3600]
            let i = all.firstIndex(of: settings.shownLinger) ?? 1
            save(.linger(all[max(0, min(all.count - 1, i + by))]))
        }, key: awakeKeys)
    }

    // MARK: battery and display

    private var battery: some View {
        Section {
            HStack {
                Toggle("On battery too", isOn: Binding(get: { settings.onBattery ?? false }, set: { save(.onBattery($0)) }))
                    .disabled(!canChange)
                spinner("keep_awake.on_battery")
            }
                .settingStop("machines.battery", activate: { save(.onBattery(!(settings.onBattery ?? false))) }, key: awakeKeys)
                .accessibilityIdentifier("awake-battery")
            #if os(macOS)
            if settings.onBattery == true {
                HStack {
                    Text("but let it sleep below").font(.callout).foregroundStyle(.secondary)
                    Spacer()
                    Picker("Below", selection: Binding(get: { settings.shownStopBelow }, set: { save(.stopBelow($0)) })) {
                        ForEach([10, 20, 30, 50], id: \.self) { Text("\($0) %").tag($0) }
                    }
                    .labelsHidden().fixedSize()
                    .disabled(!canChange)
                }
                .settingStop("machines.below", change: { by in
                    let all = [10, 20, 30, 50]
                    let i = all.firstIndex(of: settings.shownStopBelow) ?? 1
                    save(.stopBelow(all[max(0, min(all.count - 1, i + by))]))
                }, key: awakeKeys)
            }
            #endif
            HStack {
                Toggle("Keep the display on", isOn: Binding(get: { settings.display ?? false }, set: { save(.display($0)) }))
                    .disabled(hint != nil || !canChange)
                spinner("keep_awake.display")
            }
                .settingStop("machines.display", activate: { save(.display(!(settings.display ?? false))) }, key: awakeKeys)
                .accessibilityIdentifier("awake-display")
            if let m = failed(["keep_awake.on_battery", "keep_awake.stop_below_percent", "keep_awake.display"]) { failure(m) }
        } header: {
            Text("Battery and display")
        } footer: {
            if let hint { Text(hint + " ") + batteryWords } else { batteryWords }
        }
        .disabled(!canChange)
    }

    private var hint: String? {
        guard let h = editor.status?.hint, !h.isEmpty else { return nil }
        return h
    }

    private var batteryWords: Text {
        // Low Power Mode is macOS's: the sentence is left out for any other platform
        let lowPower = os == "macOS" ? " Low Power Mode always lets it sleep." : ""
        return Text((settings.onBattery == true ? "On battery it sleeps below \(settings.shownStopBelow) %." : "On battery it sleeps as usual.") + lowPower)
    }

    // MARK: times

    private var times: some View {
        Section {
            ForEach(Array(settings.windows.enumerated()), id: \.offset) { i, w in
                Button { editing = WindowDraft(index: i, window: w) } label: {
                    HStack { Text(w.words); Spacer(); Image(systemName: "chevron.right").font(.caption.weight(.semibold)).foregroundStyle(.tertiary) }
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .settingStop("machines.time.\(i)", activate: { editing = WindowDraft(index: i, window: w) },
                             delete: { removeWindow(i) }, key: awakeKeys)
            }
            Button("Add a time…") { editing = WindowDraft(index: nil, window: AwakeWindow(days: [1, 2, 3, 4, 5], from: "08:00", to: "23:00")) }
                .settingStop("machines.time.add", activate: { editing = WindowDraft(index: nil, window: AwakeWindow(days: [1, 2, 3, 4, 5], from: "08:00", to: "23:00")) }, key: awakeKeys)
            if let m = failed(["keep_awake.windows"]) { failure(m) }
        } header: {
            Text("Times")
        } footer: {
            Text("In \(name)'s own time. Outside these times it sleeps as usual.")
        }
        .disabled(!canChange)
        .sheet(item: $editing, onDismiss: { stops?.focusPage() }) { draft in
            WindowEditor(draft: draft) { saved in
                var all = settings.windows
                if let i = draft.index, all.indices.contains(i) { if let saved { all[i] = saved } else { all.remove(at: i) } }
                else if let saved { all.append(saved) }
                save(.windows(all))
            }
        }
    }

    private func removeWindow(_ i: Int) {
        var all = settings.windows
        guard all.indices.contains(i) else { return }
        all.remove(at: i)
        save(.windows(all))
    }

    // MARK: saving

    /// "Saving…" after 0.4 s, "Waits for studio…" (offline) or "studio hasn't answered yet…" (online), or nothing
    private var savingNote: Text? {
        switch editor.phase {
        case .savingShown: Text("Saving…")
        case .queued:
            if machine.nodes.contains(where: \.online) {
                Text("\(name) hasn't answered yet. It takes effect when it does.")
            } else {
                Text("Waits for \(name).")
            }
        default: nil
        }
    }

    /// the error, when the change that failed was to one of these settings
    private func failed(_ paths: [String]) -> String? {
        if case .failed(let path, let message) = editor.phase, paths.contains(path) {
            let w = AwakeFailureWords.words(path: path, message: message)
            return w.detail.map { "\(w.headline)\n\($0)" } ?? w.headline
        }
        return nil
    }

    /// a small spinner at the end of the row being saved, until the node answers
    @ViewBuilder private func spinner(_ path: String, only: Bool = true) -> some View {
        if only, editor.savingPath == path, editor.phase == .saving || editor.phase == .savingShown {
            ProgressView().controlSize(.small).accessibilityLabel("Saving").accessibilityIdentifier("awake-saving")
        }
    }

    private func failure(_ message: String) -> some View {
        let lines = message.split(separator: "\n", maxSplits: 1).map(String.init)
        return HStack(alignment: .firstTextBaseline) {
            VStack(alignment: .leading, spacing: 2) {
                Text(lines.first ?? message).font(.caption).foregroundStyle(Tone.needsYou)
                if lines.count > 1 { Text(lines[1]).font(.caption2).foregroundStyle(.secondary) }
            }
            Spacer()
            Button("Retry") { Task { await editor.retry() } }.font(.caption).buttonStyle(.borderless)
        }
        .accessibilityIdentifier("awake-failed")
    }

    private func save(_ edit: AwakeEdit) {
        guard canChange else { return }
        Task { await editor.apply(edit) }
    }

    /// Keys of the page from any row (Mac): 1–4 pick the mode, S a session, Z lets it sleep, ← goes back
    private var awakeKeys: (KeyPress) -> KeyPress.Result {
        { press in
            guard canChange || press.key == .escape else { return .ignored }
            guard press.modifiers.subtracting([.numericPad]).isEmpty else { return .ignored }
            switch press.characters.lowercased() {
            case "1": save(.mode(.off))
            case "2": save(.mode(.working))
            case "3": save(.mode(.always))
            case "4": save(.mode(.schedule))
            case "s": foldUntil(open: !asking)
            case "z": start(hours: 1, awake: false)
            default:
                if press.key == .escape {
                    if asking { foldUntil(open: false); return .handled }
                    (back ?? stops?.back)?(); return .handled
                }
                return .ignored
            }
            return .handled
        }
    }
}

/// A time's editor: days (M T W T F S S), From and To, and Delete Time. Return saves; Esc closes without saving.
struct WindowEditor: View {
    @Environment(\.dismiss) private var dismiss
    @State var draft: WindowDraft
    let done: (AwakeWindow?) -> Void

    init(draft: WindowDraft, done: @escaping (AwakeWindow?) -> Void) {
        _draft = State(initialValue: draft)
        self.done = done
    }

    var body: some View {
        VStack(alignment: .leading, spacing: Space.m) {
            HStack {
                ForEach(1...7, id: \.self) { d in
                    let on = draft.window.days.contains(d)
                    Button { toggle(d) } label: {
                        Text(AwakeWindow.letters[d - 1]).font(.callout.weight(.semibold)).frame(width: 30, height: 30)
                            .background(Circle().fill(on ? Tone.working : Color.secondary.opacity(0.15)))
                            .foregroundStyle(on ? Color.white : Color.primary)
                    }
                    .buttonStyle(.plain)
                    .accessibilityLabel(["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"][d - 1])
                    .accessibilityAddTraits(on ? .isSelected : [])
                }
            }
            DatePicker("From", selection: time(\.from), displayedComponents: .hourAndMinute)
            DatePicker("To", selection: time(\.to), displayedComponents: .hourAndMinute)
            HStack {
                if draft.index != nil {
                    Button("Delete Time", role: .destructive) { done(nil); dismiss() }
                }
                Spacer()
                Button("Cancel") { dismiss() }.keyboardShortcut(.cancelAction)
                Button("Save") { done(draft.window); dismiss() }.keyboardShortcut(.defaultAction)
                    .disabled(draft.window.days.isEmpty)
            }
        }
        .padding()
        .frame(minWidth: 300)
    }

    private func toggle(_ d: Int) {
        if let i = draft.window.days.firstIndex(of: d) { draft.window.days.remove(at: i) } else { draft.window.days.append(d) }
        draft.window.days.sort()
    }

    /// a "08:00" string as a time of today for the picker
    private func time(_ key: WritableKeyPath<AwakeWindow, String>) -> Binding<Date> {
        Binding {
            let parts = draft.window[keyPath: key].split(separator: ":").compactMap { Int($0) }
            return Calendar.current.date(bySettingHour: parts.first ?? 0, minute: parts.last ?? 0, second: 0, of: Date()) ?? Date()
        } set: {
            let c = Calendar.current.dateComponents([.hour, .minute], from: $0)
            draft.window[keyPath: key] = String(format: "%02d:%02d", c.hour ?? 0, c.minute ?? 0)
        }
    }
}


/// Core's refusals in the row's own words: "stop_below_percent must be at most 100" → "The battery level must be 100% or less."
/// A refusal it can't put that way is "Couldn't change {label}." with core's words under it; a path it doesn't know stays as core said it.
enum AwakeFailureWords {
    static func words(path: String, message: String) -> (headline: String, detail: String?) {
        let known: [String: (label: String, unit: String)] = [
            "keep_awake.stop_below_percent": ("The battery level", "%"), "keep_awake.on_battery": ("On battery too", ""),
            "keep_awake.display": ("Keep the display on", "")]
        // node's own text never reaches the page: a refusal it can't put in words gets the fallback, and Retry
        guard let (label, unit) = known[path] else { return ("Couldn't change that setting.", nil) }
        let words = message.split(separator: " ").map(String.init)
        for (key, tail) in [("most", "or less"), ("least", "or more")] {
            if let i = words.firstIndex(of: key), i > 0, words[i - 1] == "at", i + 1 < words.count, Int(words[i + 1]) != nil {
                return ("\(label) must be \(words[i + 1])\(unit) \(tail).", nil)
            }
        }
        return ("Couldn't change “\(label)”.", nil)
    }

    static func plain(path: String, message: String) -> String { words(path: path, message: message).headline }
}
