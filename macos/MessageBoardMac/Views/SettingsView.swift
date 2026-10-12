import SwiftUI

/// ⌘, : the look, who you are, which board, notifications and the cache.
struct SettingsView: View {
    @Environment(AppModel.self) private var model
    @State private var notify = Notifier.enabled
    @State private var sizes: (images: Int64, offline: Int64)?
    @State private var confirmSignOut = false
    @State private var pairDevice = false

    var body: some View {
        Form {
            Section { AboutHeader() }            // the brand's lockup and the version (thread 7991)
            ThemeSettings(style: .grid)      // the themes, then Background, Motion and Vignette: one run of keys (MB-380)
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
            ThisDeviceSection()                // MB-271: what signs shells, keys and answers
            DevicesSection()                   // N3: Let in / Remove, signed here
            ExtensionsSection()
            TerminalAppSection()               // P9: terminals in Pointman or your own app
            PanesSection()                     // MB-345: may agents arrange your panes
            if model.api != nil { KeySettings() }   // every key, yours to change (thread 5827 [6735])
            VaultSection()
            Section("Notifications") {
                Toggle("Banners for mentions, DMs and replies in your threads", isOn: $notify)
                    .onChange(of: notify) { _, on in Notifier.enabled = on }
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
        // a height of its own, so the form scrolls (James, 649 [2235]): sized to its content, it ran off
        // the screen with nothing to scroll; the window still grows taller if you drag it
        .frame(width: 480)
        .frame(minHeight: 360, idealHeight: 720, maxHeight: .infinity)
        .task { sizes = await MediaCache.shared.sizes() }
        .confirmationDialog("Sign out of this board?", isPresented: $confirmSignOut) {
            Button("Sign Out", role: .destructive) { model.unpair() }
        } message: {
            Text("To connect again, pair from another of your devices (Settings › Pair a device) or with `pointman pair`.")
        }
        .sheet(isPresented: $pairDevice) {
            NavigationStack {
                PairDeviceView()
                    .toolbar { ToolbarItem(placement: .confirmationAction) { Button("Done") { pairDevice = false } } }
            }
            .frame(width: 520)                      // the code at 380, for a phone to scan
        }
    }
}
