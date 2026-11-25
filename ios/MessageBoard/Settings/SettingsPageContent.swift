import SwiftUI
#if os(iOS)
import UserNotifications
#endif

/// One Settings page's sections, the same on the Mac and on iOS (channel 649 [9176]; the before → after table is
/// in board-docs/settings/proposal.md). The Mac draws them beside its sidebar, iOS on a page pushed from its list.
struct SettingsPageContent: View {
    let page: SettingsPage

    var body: some View {
        switch page {
        case .account:
            ProfilePictureSection()
            BoardSection()
            DevicesPageSections()
            SignOutSection()
        case .general:
            GeneralSection()
            NotificationsSection()
            SharePanesSection()
            #if os(macOS)
            UpdatesSection()
            #endif
        case .appearance:
            #if os(macOS)
            ThemeSettings(style: .grid)
            #else
            ThemeSettings()
            #endif
            PaneLookSection()
        case .keys:
            #if os(macOS)
            ReplyBoxSection()
            #endif
            KeySettings()
        case .terminals:
            #if os(macOS)
            TerminalAppSection()
            #endif
            TerminalSettingsSection()
        case .agents:
            #if os(macOS)
            if !SettingsNav.shared.form {                           // an MCP server's form has the page to itself
                ThisMacSection()
                AgentPanesSection()
            }
            #else
            AgentPanesSection()
            #endif
            ExtensionsSection()
            #if os(macOS)
            if !SettingsNav.shared.form { MarketplaceSection() }
            #else
            MarketplaceSection()
            #endif
        case .machines:
            MachineSettingsContent()
        case .security:
            MachinesSection()
            VaultSection()
            TraceKeepSection()
        case .advanced:
            ConnectionSection()
            StorageSection()
            SettingsFilesSection()
            AboutSection()
        }
    }
}

// MARK: - Account & devices

/// Settings › Account & devices › Board: which board you're signed in to, and whether it's live.
struct BoardSection: View {
    @Environment(AppModel.self) private var model

    var body: some View {
        Section {
            LabeledContent("Board") {
                HStack(spacing: Space.s) {
                    Text(model.api?.baseURL.host() ?? "Not connected")
                    Circle().fill(model.liveUpdates ? Tone.done : Tone.warm).frame(width: 7, height: 7)
                        .accessibilityLabel(model.liveUpdates ? "Live" : "Polling")
                }
            }
            .settingStop(SettingsItem.board.id)
            if model.keychainLoaded { SwitchWorkspaceRow() }   // it reads your account once, when it's made (MB-770)
            PairDeviceRow()
        }
    }
}

/// Pair a Device: the code another device scans (Settings › Pair a device, as the sign-out message says).
struct PairDeviceRow: View {
    #if os(macOS)
    @State private var pairing = false
    #endif

    var body: some View {
        #if os(macOS)
        Button("Pair a Device…") { pairing = true }
            .settingStop(SettingsItem.pair.id, activate: { pairing = true })
            .accessibilityIdentifier("settings-pair")
            .sheet(isPresented: $pairing) {
                NavigationStack {
                    PairDeviceView()
                        .toolbar { ToolbarItem(placement: .confirmationAction) { Button("Done") { pairing = false } } }
                }
                .frame(width: 520)
            }
        #else
        NavigationLink {
            PairDeviceView()
        } label: {
            Label("Pair a Device", systemImage: "qrcode")
        }
        .accessibilityIdentifier("settings-pair")
        #endif
    }
}

/// This device, then your devices (Let in, Remove), then the apps signed in as you. One row per device, its key
/// and its sign-in together, waits for core to say which sign-in is which device's (AppOut.device_id).
struct DevicesPageSections: View {
    var body: some View {
        ThisDeviceSection()                // MB-271: what signs shells, keys and answers
        DevicesSection()                   // N3: Let in / Remove, signed here
        SignedInAppsSection()
    }
}

/// Sign Out of this device, last on the page; it asks first.
struct SignOutSection: View {
    @Environment(AppModel.self) private var model
    @State private var confirming = false

    private var what: String {
        #if os(macOS)
        "This Mac"
        #else
        UIDevice.current.userInterfaceIdiom == .pad ? "This iPad" : "This iPhone"
        #endif
    }

    var body: some View {
        if model.api != nil {
            Section {
                Button("Sign Out of \(what)…", role: .destructive) { confirming = true }
                    .settingStop(SettingsItem.signOut.id, activate: { confirming = true })
                    .accessibilityIdentifier("settings-sign-out")
                    .confirmationDialog("Sign out of this board?", isPresented: $confirming, titleVisibility: .visible) {
                        Button("Sign Out", role: .destructive) {
                            SettingsNav.shared.shown = false
                            KeychainAccountStore.shared.clear()      // your Pointman account too: the next sign-in asks again
                            model.unpair()
                        }
                    } message: {
                        Text(AccountsConfig.current != nil
                             ? "To connect again, sign in with Pointman, or pair from another of your devices (Settings › Account & devices › Pair a Device)."
                             : "To connect again, pair from another of your devices (Settings › Account & devices › Pair a Device) or with `pointman pair`.")
                    }
            }
        }
    }
}

// MARK: - General

/// Settings › General: where web links open, Today's sections, and (on the Mac) the app's zoom.
struct GeneralSection: View {
    @Environment(AppModel.self) private var model
    #if os(macOS)
    @AppStorage(AppZoom.key) private var zoom = 1.0
    #endif

    var body: some View {
        Section {
            let settings = model.config ?? AppConfig()
            let pick = { (open: AppConfig.LinksOpen) in model.saveConfig { _ in [AppConfig.linksKey: .string(open.rawValue)] } }
            Picker(selection: Binding(get: { settings.linksOpen }, set: pick)) {
                Text("A pane beside the channel").tag(AppConfig.LinksOpen.pane)
                Text("Your browser").tag(AppConfig.LinksOpen.browser)
            } label: { SettingName("Open web links in", settings.file(AppConfig.linksKey)) }
            .settingStop(SettingsItem.links.id, change: { by in
                if let next = cycled(settings.linksOpen, in: [.pane, .browser], by: by) { pick(next) }
            })
            .accessibilityIdentifier("general-links")
            TodaySectionsRow()
            #if os(macOS)
            let now = AppZoom.clamped(zoom)
            Picker("Zoom", selection: Binding(get: { AppZoom.steps.min { abs($0 - now) < abs($1 - now) } ?? 1 },
                                              set: { zoom = $0 })) {
                ForEach(AppZoom.steps, id: \.self) { Text($0, format: .percent.precision(.fractionLength(0))).tag($0) }
            }
            .settingStop(SettingsItem.zoom.id, change: { by in if let next = AppZoom.step(by, from: now) { zoom = next } })
            .accessibilityIdentifier("general-zoom")
            #endif
        } footer: {
            #if os(macOS)
            Text("Agents open web pages in a pane to show you, unless they open in your browser. Zoom is this Mac's, as View › Zoom In (⌘+) and Zoom Out (⌘−) set it.")
            #else
            Text("Agents open web pages in a pane to show you, unless they open in your browser.")
            #endif
        }
    }
}

/// Settings › General › Notifications: on the Mac, banners for what needs you; on iOS, whether they're on.
struct NotificationsSection: View {
    #if os(macOS)
    @State private var on = Notifier.enabled
    #else
    @State private var status: UNAuthorizationStatus = .notDetermined
    #endif

    var body: some View {
        Section {
            #if os(macOS)
            Toggle("Banners for mentions, DMs and replies in threads you follow", isOn: $on)
                .onChange(of: on) { _, on in Notifier.enabled = on }
                .settingStop(SettingsItem.notifications.id, activate: { on.toggle() })
                .accessibilityIdentifier("general-notifications")
            #else
            Group {
                switch status {
                case .authorized, .provisional, .ephemeral:
                    LabeledContent("Notifications") { Label("On", systemImage: "bell.badge.fill") }
                case .denied:
                    Button("Turned off: open Settings") {
                        if let url = URL(string: UIApplication.openSettingsURLString) { UIApplication.shared.open(url) }
                    }
                default:
                    Button("Turn on notifications") { Task { await request() } }
                }
            }
            .accessibilityIdentifier("general-notifications")
            #endif
        } header: {
            Text("Notifications")
        } footer: {
            #if os(iOS)
            Text("Pointman checks for new messages in the background and tells you when something lands. With a paid developer account and APNs keys on the server, notifications arrive instantly instead.")
            #endif
        }
        #if os(iOS)
        .task { await load() }
        #endif
    }

    #if os(iOS)
    private func load() async {
        status = await UNUserNotificationCenter.current().notificationSettings().authorizationStatus
    }

    private func request() async {
        let granted = (try? await UNUserNotificationCenter.current().requestAuthorization(options: [.alert, .badge, .sound])) ?? false
        if granted { UIApplication.shared.registerForRemoteNotifications() }
        BackgroundRefresh.schedule()
        await load()
    }
    #endif
}

// MARK: - Keys

#if os(macOS)
/// Settings › Keys › Reply box: vim keys in the Mac's reply box (`app.compose.vim`; James, channel 649 [6925]).
struct ReplyBoxSection: View {
    @Environment(AppModel.self) private var model

    var body: some View {
        let settings = model.config ?? AppConfig()
        let set = { (on: Bool) in model.saveConfig { _ in [AppConfig.vimKey: .bool(on)] } }
        Section {
            Toggle(isOn: Binding(get: { settings.composeVim }, set: set)) {
                SettingName("Vim keys", settings.file(AppConfig.vimKey))
            }
            .settingStop(SettingsItem.vim.id, activate: { set(!settings.composeVim) })
            .accessibilityIdentifier("keys-vim")
        } header: {
            Text("Reply box")
        } footer: {
            Text("Esc goes to normal mode (motions, operators, counts, visual), i back to typing; Return sends in either.")
        }
    }
}
#endif

// MARK: - Privacy & Security

/// How long a workspace keeps its agents' runs' words (MB-680; James, channel 23172 [23403]): 30 days, 90, a year or
/// for good (0). Core keeps `Workspace.traceDays`; any other number it holds shows as its days, among the choices.
enum TraceKeep {
    static let choices = [30, 90, 365, 0]
    /// The privacy policy's section on what's kept of agents' runs.
    static let privacy = URL(string: "https://pointman.ai/privacy#agents-run-records")!

    static func words(_ days: Int) -> String {
        switch days {
        case 0: "Forever"
        case 1: "1 day"
        case 365: "1 year"
        default: "\(days) days"
        }
    }

    /// Forever is the longest.
    private static func length(_ days: Int) -> Int { days == 0 ? Int.max : days }

    /// The picker's choices, shortest first and Forever last, with `days` among them when it isn't one.
    static func choices(with days: Int?) -> [Int] {
        guard let days, !choices.contains(days) else { return choices }
        return (choices + [days]).sorted { length($0) < length($1) }
    }

    /// ← and → on the Mac: the next choice shorter or longer, stopping at either end (loupe, channel 23172 [23644]: a
    /// held key never sweeps round into the shortest).
    static func stepped(_ days: Int, by: Int) -> Int {
        let all = choices(with: days)
        guard let i = all.firstIndex(of: days) else { return days }
        return all[min(max(i + by, 0), all.count - 1)]
    }

    /// Going from `from` to `to` deletes words: core's hourly prune removes what's older, for good (loupe, [23644]).
    static func shortens(from: Int, to: Int) -> Bool { length(to) < length(from) }

    /// Who changes it: the workspace's owners and admins. Everyone else reads it.
    static func canChange(_ role: String?) -> Bool { ["owner", "admin"].contains(role ?? "") }

    /// What goes after that time and what stays; to those who can't change it, who can.
    static func footer(canChange: Bool) -> String {
        "After this long, agents' runs lose their words and logs: prompts, replies, thinking, tool calls and results. "
            + "Their shape stays: tools, timings, tokens and cost." + (canChange ? "" : " The workspace's owners and admins change it.")
    }

    /// Asked before a shorter time is sent, the same on every app.
    static func ask(_ days: Int) -> String { "Delete agents' run words older than \(words(days).lowercased())?" }
    static let askWhy = "Core removes them within the hour, and they can't be brought back. Their shape stays."
    static let askYes = "Delete Older Words"
}

/// The workspace's Traces kept for, as core has it, and changing it: a longer time is sent at once, a shorter one (which
/// deletes words) waits in `asking` until it's confirmed or cancelled.
@MainActor @Observable
final class TraceKeepState {
    private(set) var workspace: Components.Schemas.Workspace?
    /// a shorter time picked, waiting for its confirmation
    var asking: Int?
    private(set) var saving = false
    private(set) var problem: String?

    init(workspace: Components.Schemas.Workspace? = nil) { self.workspace = workspace }

    var days: Int? { workspace?.traceDays.map(Int.init) }
    var canChange: Bool { TraceKeep.canChange(BoardV1.word(workspace?.role, "ROLE_")) }

    func load(_ api: API?, model: AppModel) async {
        guard let api else { return }
        let v1 = BoardV1(api)
        do {
            guard let ws = try await model.workspaceID(v1) else { return }
            workspace = try await v1.workspaceSettings(ws)
            problem = nil
        } catch {
            problem = LoadFailure(error).message
        }
    }

    /// A choice made (the picker, ← →): shorter asks first, longer goes.
    func pick(_ new: Int, api: API?, model: AppModel) async {
        guard let days, new != days, canChange else { return }
        if TraceKeep.shortens(from: days, to: new) { asking = new } else { await send(new, api: api, model: model) }
    }

    /// The shorter time confirmed: the one the alert showed, passed in, since closing the alert clears `asking`
    /// before the confirm's task runs (loupe, channel 23172 [23769]).
    func confirm(_ new: Int, api: API?, model: AppModel) async {
        guard new == asking || asking == nil, canChange else { return }
        asking = nil
        await send(new, api: api, model: model)
    }

    private func send(_ new: Int, api: API?, model: AppModel) async {
        guard let api, !saving else { return }
        saving = true
        defer { saving = false }
        let v1 = BoardV1(api)
        do {
            guard let ws = try await model.workspaceID(v1) else { return }
            workspace = try await v1.setTraceDays(new, in: ws)
            problem = nil
        } catch {
            problem = LoadFailure(error).message
        }
    }
}

/// Settings › Privacy & Security › Traces kept for (MB-680): a picker for the workspace's owners and admins, the value
/// for everyone else, and what goes and what stays, with the privacy policy's section. A shorter time asks first, in an
/// alert: ↩ deletes, Esc cancels on the Mac (a confirmationDialog's buttons take no Return there).
struct TraceKeepSection: View {
    @Environment(AppModel.self) private var model
    @State private var keep: TraceKeepState

    /// `workspace`: what to show before core answers (renders give it, with no board to ask)
    init(workspace: Components.Schemas.Workspace? = nil) { _keep = State(initialValue: TraceKeepState(workspace: workspace)) }

    var body: some View {
        Section {
            if keep.canChange, let days = keep.days {
                Picker(selection: Binding(get: { days }, set: { pick in Task { await keep.pick(pick, api: model.api, model: model) } })) {
                    ForEach(TraceKeep.choices(with: days), id: \.self) { Text(TraceKeep.words($0)).tag($0) }
                } label: { Text("Traces kept for") }
                .disabled(keep.saving)
                .settingStop(SettingsItem.traces.id, change: { by in
                    Task { await keep.pick(TraceKeep.stepped(days, by: by), api: model.api, model: model) }
                })
                .accessibilityIdentifier("security-traces")
            } else {
                LabeledContent("Traces kept for", value: keep.days.map(TraceKeep.words) ?? (keep.problem == nil ? "…" : "Not known"))
                    .settingStop(SettingsItem.traces.id)
                    .accessibilityIdentifier("security-traces")
            }
            if let problem = keep.problem {
                Text(problem).font(.caption).foregroundStyle(Tone.needsYou)
            }
        } header: {
            Text(keep.workspace?.name.map { "Workspace: \($0)" } ?? "Workspace")
        } footer: {
            VStack(alignment: .leading, spacing: 4) {
                Text(TraceKeep.footer(canChange: keep.canChange || keep.workspace == nil))
                Link("What we keep of agents' runs", destination: TraceKeep.privacy).tint(Tone.new)   // a link: blue whatever the tint (MB-803)
                    .settingRef(SettingsItem.traces.id, TraceKeep.privacy)
                    .accessibilityIdentifier("security-traces-privacy")
            }
        }
        .alert(keep.asking.map(TraceKeep.ask) ?? "", isPresented: Binding(get: { keep.asking != nil }, set: { if !$0 { keep.asking = nil } }),
               presenting: keep.asking) { days in
            Button(TraceKeep.askYes, role: .destructive) { Task { await keep.confirm(days, api: model.api, model: model) } }
                .keyboardShortcut(.defaultAction)
            Button("Cancel", role: .cancel) { keep.asking = nil }
        } message: { _ in
            Text(TraceKeep.askWhy)
        }
        .task { await keep.load(model.api, model: model) }
    }
}

// MARK: - Advanced

/// Settings › Advanced › Connection: the board, how it keeps up, and the versions.
struct ConnectionSection: View {
    @Environment(AppModel.self) private var model
    #if os(macOS)
    /// this Mac's node among your machines (agent.toml's name), which its row opens (MB-660)
    @State private var machine: String?
    #endif

    var body: some View {
        Section("Connection") {
            if let api = model.api {
                LabeledContent("Board", value: api.baseURL.absoluteString)
                    .textSelection(.enabled)
                    .settingStop(SettingsItem.connection.id)
                LabeledContent("Updates", value: model.liveUpdates ? "Live" : "Polling")
                if let status = model.status {
                    LabeledContent("Core's version", value: status.server.version)
                    #if os(macOS)
                    LabeledContent("This Mac's node") {
                        if let machine {
                            let look = model.look(machine: machine)
                            RefChip(look.state == nil ? RefLook(.machine, machine, state: model.macOnline ? "online" : "offline") : look,
                                    url: Ref.machine(machine))
                                .settingRef("advanced.connection.node", Ref.machine(machine))
                        } else {
                            Text(model.macOnline ? "Online" : "Offline")
                        }
                    }
                    .task { machine = ThisMacNode.machineHere() }
                    #endif
                }
                #if os(iOS)
                LabeledContent("This device's name", value: model.deviceName)
                #endif
            } else {
                Text("Not connected.").foregroundStyle(.secondary)
            }
        }
    }
}

/// Settings › Advanced › Storage: what this device keeps, and clearing it.
struct StorageSection: View {
    @State private var sizes: (images: Int64, offline: Int64)?

    var body: some View {
        Section {
            if let sizes {
                LabeledContent("Images", value: ByteCountFormatter.string(fromByteCount: sizes.images, countStyle: .file))
                LabeledContent("Downloaded files", value: ByteCountFormatter.string(fromByteCount: sizes.offline, countStyle: .file))
            }
            Button("Clear Images") { Task { await clear(offline: false) } }
                .settingStop(SettingsItem.storage.id, activate: { Task { await clear(offline: false) } })
                .accessibilityIdentifier("storage-clear-images")
            Button("Clear Everything, Downloads Too", role: .destructive) { Task { await clear(offline: true) } }
                .settingStop("advanced.storage.all", activate: { Task { await clear(offline: true) } })
                .accessibilityIdentifier("storage-clear-all")
        } header: {
            Text("Storage")
        } footer: {
            Text("Images come back as you scroll to them. Downloaded files are kept to open offline.")
        }
        .task { await load() }
    }

    private func load() async { sizes = await MediaCache.shared.sizes() }

    private func clear(offline: Bool) async {
        await MediaCache.shared.clear(offline: offline)
        await load()
    }
}

/// Settings › Advanced › Settings files: where your settings live and what this device's own file is.
struct SettingsFilesSection: View {
    @Environment(AppModel.self) private var model

    var body: some View {
        Section {
            LabeledContent("Yours", value: "~/.config/pointman/app.toml")
                .textSelection(.enabled)
                .settingStop(SettingsItem.files.id)
            if let device = model.config?.device {
                LabeledContent("This device's", value: "app.\(device).toml")
                    .textSelection(.enabled)
            }
        } header: {
            Text("Settings files")
        } footer: {
            Text("Your settings follow you to every device and to app.toml on each of your machines (`pointman config` edits them there). A group's file (app.desktop.toml, app.mobile.toml) or a device's sets one for those alone; a setting set there says so under its name. Theme, scene, zoom and where terminals open are this device's own.")
        }
    }
}

/// Settings › Advanced › About: the lockup and the version.
struct AboutSection: View {
    var body: some View {
        Section {
            AboutHeader()
                .settingStop(SettingsItem.about.id)
        }
        #if os(iOS)
        .listRowBackground(Color.clear)
        #endif
    }
}
