import SwiftUI
import UserNotifications

struct SettingsView: View {
    @Environment(AppModel.self) private var model
    @Environment(\.dismiss) private var dismiss
    @State private var sizes: (images: Int64, offline: Int64) = (0, 0)
    @State private var notifications: UNAuthorizationStatus = .notDetermined
    @State private var confirmUnpair = false
    @State private var pairing = false

    var body: some View {
        @Bindable var model = model
        NavigationStack {
            Form {
                Section("Theme") { LookPicker() }
                Section("Server") {
                    if let me = model.me {
                        LabeledContent("You're", value: "@\(me.handle) (\(me.name))")
                    }
                    LabeledContent("Address", value: model.api?.baseURL.absoluteString ?? "–")
                    LabeledContent("This phone", value: model.deviceName)
                    if let s = model.status {
                        LabeledContent("Server version", value: s.server.version)
                    }
                    NavigationLink("Pair a device") { PairDeviceView() }
                    Button("Connect to a different server") { pairing = true }
                }
                ProfilePictureSection()
                MachinesSection()
                SignedInAppsSection()
                IntegrationsSection()
                VaultSection()
                Section {
                    switch notifications {
                    case .authorized, .provisional, .ephemeral:
                        Label("On", systemImage: "bell.badge.fill")
                    case .denied:
                        Button("Turned off: open Settings") {
                            if let url = URL(string: UIApplication.openSettingsURLString) { UIApplication.shared.open(url) }
                        }
                    default:
                        Button("Turn on notifications") { Task { await requestNotifications() } }
                    }
                } header: {
                    Text("Notifications")
                } footer: {
                    Text("Message Board checks for new messages in the background and tells you when something lands. With a paid developer account and APNs keys on the server, notifications arrive instantly instead.")
                }
                Section("Storage on this phone") {
                    LabeledContent("Image cache", value: ByteCountFormatter.string(fromByteCount: sizes.images, countStyle: .file))
                    LabeledContent("Saved offline", value: ByteCountFormatter.string(fromByteCount: sizes.offline, countStyle: .file))
                    Button("Clear image cache") { Task { await MediaCache.shared.clear(offline: false); await loadSizes() } }
                    Button("Clear everything, including offline", role: .destructive) {
                        Task { await MediaCache.shared.clear(offline: true); await loadSizes() }
                    }
                }
                Section {
                    Toggle("Load threads through API v1", isOn: $model.threadsOnV1)
                } header: {
                    Text("Advanced")
                } footer: {
                    Text("Testing core's new API: threads should look exactly the same. Turn it off if anything's missing.")
                }
                Section {
                    Button("Disconnect this phone", role: .destructive) { confirmUnpair = true }
                } footer: {
                    Text("Message Board \(Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String ?? "")")
                }
            }
            .navigationTitle("Settings")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar { ToolbarItem(placement: .confirmationAction) { Button("Done") { dismiss() } } }
            .task { await loadSizes(); await loadNotificationStatus() }
            .confirmationDialog("Disconnect from the server?", isPresented: $confirmUnpair, titleVisibility: .visible) {
                Button("Disconnect", role: .destructive) { model.unpair(); dismiss() }
            }
            .sheet(isPresented: $pairing) { PairingView() }
        }
    }

    private func loadSizes() async { sizes = await MediaCache.shared.sizes() }

    private func loadNotificationStatus() async {
        notifications = await UNUserNotificationCenter.current().notificationSettings().authorizationStatus
    }

    private func requestNotifications() async {
        let granted = (try? await UNUserNotificationCenter.current().requestAuthorization(options: [.alert, .badge, .sound])) ?? false
        if granted { UIApplication.shared.registerForRemoteNotifications() }
        BackgroundRefresh.schedule()
        await loadNotificationStatus()
    }
}
