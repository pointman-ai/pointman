import SwiftUI

// Settings on the iPhone and iPad (James, channel 649 [9157]; the proposal, [9171]–[9173], and loupe's picks,
// [9176]): the account card, then the pages as the Mac's sidebar has them, most used first, each pushed with its
// sections (SettingsPageContent); a search over every setting; the version at the foot.

struct SettingsView: View {
    @Environment(AppModel.self) private var model
    @Environment(\.dismiss) private var dismiss
    @Bindable private var nav = SettingsNav.shared
    @State private var query = ""
    @AppStorage(Look.key) private var look = Look.automatic

    var body: some View {
        NavigationStack(path: $nav.path) {
            List {
                if query.isEmpty { pages } else { results }
            }
            .searchable(text: $query, prompt: "Search")
            .navigationTitle("Settings")
            .navigationDestination(for: SettingsPage.self) { SettingsPageScreen(page: $0) }
            .toolbar {
                ToolbarItem(placement: .confirmationAction) {
                    Button("Done") { nav.shown = false; dismiss() }
                }
            }
        }
        // a page's link (a machine, an agent, an extension: MB-660) closes Settings first, so what it opens isn't behind
        // it; one Settings opens itself (the vault, for a secret) brings it back there
        .environment(\.closeCardSheet, { nav.shown = false })
    }

    @ViewBuilder private var pages: some View {
        Section {
            NavigationLink(value: SettingsPage.account) {
                HStack(spacing: Space.m) {
                    Avatar(member: model.me, size: 56)
                    VStack(alignment: .leading, spacing: 2) {
                        Text(model.me?.name ?? "Your account").font(.title3.weight(.semibold))
                        Text("Account, devices & sign-in").font(.subheadline).foregroundStyle(.secondary)
                    }
                }
                .padding(.vertical, Space.xs)
            }
            .accessibilityIdentifier("settings-page-account")
            if waitingDevices > 0 {
                NavigationLink(value: SettingsPage.account) {
                    HStack {
                        Text(waitingDevices == 1 ? "A device is waiting to be let in" : "\(waitingDevices) devices are waiting to be let in")
                        Spacer()
                        badge(waitingDevices)
                    }
                }
                .accessibilityIdentifier("settings-devices-waiting")
            }
        }
        ForEach(Array(SettingsPage.groups.enumerated()), id: \.offset) { _, group in
            Section {
                ForEach(group.filter(\.shown)) { page in
                    NavigationLink(value: page) {
                        HStack {
                            Label { Text(page.title) } icon: {
                                Image(systemName: page.symbol).foregroundStyle(.secondary)   // grey: no colour for decoration (brand v2)
                            }
                            Spacer()
                            if page == .security, machinesWaiting { badge(1) }
                            if let value = value(page) { Text(value).foregroundStyle(.secondary) }
                        }
                    }
                    .accessibilityIdentifier("settings-page-\(page.rawValue)")
                }
            }
        }
        Section {
        } footer: {
            VStack(spacing: Space.xs) {
                BrandLogo(.lockup, height: 16)
                footer.foregroundStyle(.secondary)
            }
            .frame(maxWidth: .infinity)
            .padding(.top, Space.s)
        }
    }

    private var results: some View {
        let hits = SettingsItem.search(query)
        return Group {
            if hits.isEmpty {
                Text("Nothing called that").foregroundStyle(.secondary)
            }
            ForEach(hits) { item in
                Button {
                    query = ""
                    nav.target = item.id
                    nav.path = [item.page]
                } label: {
                    HStack {
                        Label {
                            VStack(alignment: .leading, spacing: 1) {
                                Text(item.title).foregroundStyle(.primary)
                                Text(item.page.title).font(.caption).foregroundStyle(.secondary)
                            }
                        } icon: { Image(systemName: item.page.symbol).foregroundStyle(.secondary) }
                        Spacer()
                        Image(systemName: "chevron.right").font(.caption.weight(.semibold)).foregroundStyle(.tertiary)
                    }
                }
                .accessibilityIdentifier("settings-result-\(item.id)")
            }
        }
    }

    private func badge(_ n: Int) -> some View {
        Text("\(n)").font(.footnote.weight(.bold)).foregroundStyle(.white)
            .padding(.horizontal, 6).frame(minWidth: 21, minHeight: 21)
            .background(Capsule().fill(Tone.needsYou))
    }

    private func value(_ page: SettingsPage) -> String? {
        switch page {
        case .appearance: look.name
        default: nil
        }
    }

    private var waitingDevices: Int {
        let net = DeviceNetwork(devices: model.myDevices ?? [])
        return net.devices.filter { net.canLetIn($0) }.count
    }

    private var machinesWaiting: Bool { model.machineProblems.contains { $0.kind == .keys } }

    /// "Pointman 0.1.0 · board.example": the version is data, so it's Mono (brand v2)
    private var footer: Text {
        let version = Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String
        var out = Text("")
        if let version { out = Text("Pointman ").font(.footnote) + Text(version).font(.mono(.footnote)) }
        if let host = model.api?.baseURL.host() { out = out + Text(version == nil ? host : " · \(host)").font(.footnote) }
        return out
    }
}

/// One page, pushed from Settings' list: its sections, and the setting a search or link asked for, scrolled to.
struct SettingsPageScreen: View {
    let page: SettingsPage
    @Bindable private var nav = SettingsNav.shared

    var body: some View {
        ScrollViewReader { proxy in
            Form { SettingsPageContent(page: page) }
                .navigationTitle(page.title)
                .navigationBarTitleDisplayMode(.inline)
                .task {
                    guard let target = nav.target else { return }
                    try? await Task.sleep(for: .milliseconds(350))
                    withAnimation(.snappy) { proxy.scrollTo(target, anchor: .center) }
                    nav.target = nil
                }
        }
    }
}
