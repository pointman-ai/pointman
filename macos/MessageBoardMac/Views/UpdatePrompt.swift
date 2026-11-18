import SwiftUI

// The Mac app updating itself (MB-548): its one prompt, on the main window, and Settings › General › Updates.

extension View {
    /// The updater's prompt on this window, and `app.mac.updates` passed on to it as this Mac reads it.
    func offersUpdates() -> some View { modifier(OffersUpdates()) }
}

private struct OffersUpdates: ViewModifier {
    @Environment(AppModel.self) private var model
    @State private var updater = MacUpdater.shared

    func body(content: Content) -> some View {
        content
            .onChange(of: (model.config ?? AppConfig()).macUpdates, initial: true) { _, on in updater.automatic = on }
            .sheet(isPresented: Binding(get: { updater.prompting }, set: { if !$0 { updater.later() } })) {
                UpdatePrompt(updater: updater)
            }
    }
}

/// The prompt: a build that's ready (Return restarts into it, Esc leaves it for when Pointman quits), or, asked for
/// from Check for Updates…, each step and how it ended (Return or Esc closes it); after a restart that didn't happen
/// with the new build installed, Return is Restart Pointman. Those two wait `MacUpdater.armAfter` before their keys
/// answer, so a key meant for something else doesn't.
struct UpdatePrompt: View {
    let updater: MacUpdater
    @State private var armed = false

    var body: some View {
        VStack(alignment: .leading, spacing: 18) {
            HStack(alignment: .top, spacing: 16) {
                Image(nsImage: NSApp.applicationIconImage)
                    .resizable()
                    .frame(width: 56, height: 56)
                VStack(alignment: .leading, spacing: 8) {
                    Text(title)
                        .font(.headline)
                    Text(detail)
                        .fixedSize(horizontal: false, vertical: true)
                        .foregroundStyle(.secondary)
                        .textSelection(.enabled)
                }
            }
            HStack {
                if busy { ProgressView().controlSize(.small) }
                Spacer()
                buttons
            }
        }
        .padding(22)
        .frame(width: 460)
        .task {
            try? await Task.sleep(for: MacUpdater.armAfter)
            armed = true
        }
    }

    @ViewBuilder private var buttons: some View {
        switch updater.state {
        case .ready:
            Button("Later") { updater.later() }
                .keyboardShortcut(.cancelAction)
                .disabled(!armed)
                .accessibilityIdentifier("update-later")
            Button("Restart Now") { updater.restartNow() }
                .keyboardShortcut(.defaultAction)
                .disabled(!armed)
                .accessibilityIdentifier("update-restart")
        case .restarting:
            EmptyView()
        case .failed where updater.installed != nil:            // the new build on disk, this one still running (MB-775)
            Button("Later") { updater.later() }
                .keyboardShortcut(.cancelAction)
                .disabled(!armed)
                .accessibilityIdentifier("update-later")
            Button("Restart Pointman") { updater.restartInstalled() }
                .keyboardShortcut(.defaultAction)
                .disabled(!armed)
                .accessibilityIdentifier("update-restart")
        case .checking, .fetching:
            Button("Hide") { updater.later() }
                .keyboardShortcut(.cancelAction)
        default:
            Button("OK") { updater.later() }
                .keyboardShortcut(.defaultAction)
                .accessibilityIdentifier("update-ok")
        }
    }

    private var busy: Bool {
        switch updater.state {
        case .checking, .fetching, .restarting: true
        default: false
        }
    }

    var title: String {
        switch updater.state {
        case .idle, .checking: "Checking for updates…"
        case .fetching(let r): "Fetching Pointman \(r.build)…"
        case .ready(let r, _): "Pointman \(r.build) is ready"
        case .restarting(let r): "Restarting into Pointman \(r.build)…"
        case .upToDate: "Pointman is up to date"
        case .failed: updater.installed.map { "Pointman \($0) is installed" } ?? "Pointman couldn't update"
        case .notTheDownload: "This Pointman doesn't update itself"
        }
    }

    var detail: String {
        let have = updater.running.map { "You have \($0). " } ?? ""
        switch updater.state {
        case .idle, .checking:
            return "Looking at the download's newest build."
        case .fetching(let r):
            return "\(Int64(r.size).formatted(.byteCount(style: .file))) from GitHub, then its checksum, signature and Gatekeeper are checked before it's offered."
        case .ready(let r, _):
            let built = r.built.map { "Built \($0.formatted(.dateTime.day().month().hour().minute())). " } ?? ""
            return "\(built)\(have)Restart now to use it, or it goes in when you quit Pointman."
        case .restarting:
            return "Pointman opens again in a moment, and this Mac's node starts again with it."
        case .upToDate:
            return "\(have)That's the newest build of the download."
        case .failed(let why):
            return updater.installed == nil ? "\(why) The Pointman you have stays as it is." : "\(why) Restart Pointman to use it."   // a newer build on disk (MB-775)
        case .notTheDownload(let why):
            return why
        }
    }
}

/// Settings › General › Updates (Mac): whether this Mac checks by itself (`app.mac.updates`, its own layer), the
/// build it runs, and how the last check went, with Check Now (or Restart Now, for a build that's ready).
struct UpdatesSection: View {
    @Environment(AppModel.self) private var model
    @State private var updater: MacUpdater
    @State private var saving = false
    @State private var problem: String?

    @MainActor init(updater: MacUpdater = .shared) {
        _updater = State(initialValue: updater)
    }

    var body: some View {
        let on = (model.config ?? AppConfig()).macUpdates
        Section {
            Toggle("Check for updates automatically", isOn: Binding(get: { on }, set: { save($0) }))
                .disabled(saving || model.api == nil || updater.whyNot != nil)
                .settingStop(SettingsItem.updates.id, activate: { save(!on) })
                .accessibilityIdentifier("general-updates")
            LabeledContent("This build", value: build)
            LabeledContent(status) {
                Button(isReady ? "Restart Now" : installed != nil ? "Restart Pointman" : "Check Now") { act() }
                    .disabled(busy || updater.whyNot != nil)
            }
            .settingStop("general.updates.check", activate: { act() })
            if let problem { Text(problem).foregroundStyle(Tone.warm) }
        } header: {
            Text("Updates")
        } footer: {
            Text(updater.whyNot ?? "Pointman checks the download's newest build a minute after it opens and every four hours, and offers it once it's fetched and checked. This Mac's own (app.\(model.config?.device ?? "<device>").toml): your other Macs keep theirs.")
        }
    }

    private var build: String {
        let marketing = Bundle.main.infoDictionary?["CFBundleShortVersionString"] as? String ?? "?"
        return "\(marketing) (\(updater.running ?? "?"))"
    }

    private var isReady: Bool {
        if case .ready = updater.state { return true }
        return false
    }

    private var busy: Bool {
        switch updater.state {
        case .checking, .fetching, .restarting: true
        default: false
        }
    }

    private var status: String {
        let when = updater.checked.map { " (\($0.formatted(.relative(presentation: .named))))" } ?? ""
        switch updater.state {
        case .idle: return "Not checked yet"
        case .checking: return "Checking…"
        case .fetching(let r): return "Fetching \(r.build)…"
        case .ready(let r, _): return updater.atQuit ? "\(r.build) goes in when you quit" : "\(r.build) is ready"
        case .restarting(let r): return "Restarting into \(r.build)…"
        case .upToDate: return "Up to date\(when)"
        case .failed(let why): return installed.map { "\($0) is installed: restart Pointman to use it" } ?? "Last check didn't work\(when): \(why)"
        case .notTheDownload: return "Not the download"
        }
    }

    /// the new build on disk with this one still running, after a step that failed (read only then: it's a disk read)
    private var installed: String? {
        if case .failed = updater.state { return updater.installed }
        return nil
    }

    private func act() {
        if isReady { updater.restartNow() } else if installed != nil { updater.restartInstalled() } else { Task { await updater.check() } }
    }

    private func save(_ on: Bool) {
        guard !saving else { return }
        saving = true
        problem = nil
        Task {
            if let said = await model.setMacUpdates(on) { problem = "Couldn't save that for this Mac: \(said)" }
            saving = false
        }
    }
}

extension AppModel {
    /// `app.mac.updates` for this Mac alone (its own layer), as setMacNode sets app.mac.node: nil once saved, or why
    /// not. With no name for this device from core nothing is sent, since it would go to every device.
    func setMacUpdates(_ on: Bool) async -> String? {
        guard (config ?? AppConfig()).macUpdates != on else { return nil }
        return await setConfig(quiet: true) { c in
            guard c.device != nil else { throw ConfigRefused(message: "core hasn't said this Mac's name yet") }
            return [AppConfig.macUpdatesKey: .bool(on)]
        }
    }
}
