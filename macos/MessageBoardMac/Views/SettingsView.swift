import SwiftUI

/// ⌘, : the look, who you are, which board, notifications and the cache.
struct SettingsView: View {
    @Environment(AppModel.self) private var model
    @State private var notify = Notifier.enabled
    @State private var sizes: (images: Int64, offline: Int64)?
    @State private var confirmSignOut = false
    @State private var pairDevice = false

    var body: some View {
        @Bindable var model = model
        Form {
            Section("Theme") { LookPicker() }
            Section("Board") {
                if let api = model.api {
                    LabeledContent("Server", value: api.baseURL.absoluteString)
                    if let me = model.me {
                        LabeledContent("Signed in as") {
                            HStack(spacing: 6) {
                                Avatar(member: me, size: 18)
                                Text("\(me.name) (@\(me.handle))")
                            }
                        }
                    }
                    LabeledContent("Live updates", value: model.liveUpdates ? "On" : "Polling")
                    if let status = model.status {
                        LabeledContent("Server version", value: status.server.version)
                        LabeledContent("The Mac agent", value: model.macOnline ? "Online" : "Offline")
                    }
                    Button("Pair a Device…") { pairDevice = true }
                    Button("Sign Out…", role: .destructive) { confirmSignOut = true }
                } else {
                    Text("Not connected.").foregroundStyle(.secondary)
                }
            }
            ProfilePictureSection()
            MachinesSection()
            SignedInAppsSection()
            IntegrationsSection()
            VaultSection()
            Section("Notifications") {
                Toggle("Banners for mentions, DMs and replies in your threads", isOn: $notify)
                    .onChange(of: notify) { _, on in Notifier.enabled = on }
            }
            Section {
                Toggle("Load threads through API v1", isOn: $model.threadsOnV1)
            } header: {
                Text("Advanced")
            } footer: {
                Text("Testing core's new API: threads should look exactly the same. Turn it off if anything's missing.")
            }
            Section("Cache") {
                if let sizes {
                    LabeledContent("Images", value: Fmt.bytes(Int(sizes.images)))
                    LabeledContent("Downloaded files", value: Fmt.bytes(Int(sizes.offline)))
                }
                Button("Clear Cache") {
                    Task {
                        await MediaCache.shared.clear()
                        sizes = await MediaCache.shared.sizes()
                    }
                }
            }
        }
        .formStyle(.grouped)
        .frame(width: 480)
        .fixedSize(horizontal: false, vertical: true)
        .task { sizes = await MediaCache.shared.sizes() }
        .confirmationDialog("Sign out of this board?", isPresented: $confirmSignOut) {
            Button("Sign Out", role: .destructive) { model.unpair() }
        } message: {
            Text("To connect again, pair from another of your devices (Settings › Pair a device) or with mb pair.")
        }
        .sheet(isPresented: $pairDevice) {
            NavigationStack {
                PairDeviceView()
                    .toolbar { ToolbarItem(placement: .confirmationAction) { Button("Done") { pairDevice = false } } }
            }
            .frame(width: 440)
        }
    }
}
