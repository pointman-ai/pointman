import SwiftUI

struct PairingRequest: Identifiable {
    let url: URL
    let token: String
    let name: String?
    var id: String { url.absoluteString + token }
}

struct RootView: View {
    @Environment(AppModel.self) private var model
    @State private var pairing: PairingRequest?

    var body: some View {
        Group {
            if model.isPaired {
                MainTabs()
            } else {
                PairingView()
            }
        }
        .onOpenURL { url in
            if let (u, t, n) = model.handle(url: url) { pairing = PairingRequest(url: u, token: t, name: n) }
        }
        .sheet(item: $pairing) { request in
            ConfirmPairingView(request: request)
        }
        .tint(Color("AccentColor"))
    }
}

struct MainTabs: View {
    @Environment(AppModel.self) private var model
    @State private var showSettings = false

    var body: some View {
        @Bindable var model = model
        TabView(selection: $model.tab) {
            stack(.feed) { FeedView() }
                .tabItem { Label("Feed", systemImage: "square.stack.fill") }
                .badge(model.newCount)
                .tag(Tab.feed)
            stack(.projects) { ProjectsView() }
                .tabItem { Label("Projects", systemImage: "folder.fill") }
                .tag(Tab.projects)
            stack(.notes) { NotesView() }
                .tabItem { Label("Notes", systemImage: "text.bubble.fill") }
                .badge(model.status?.counts.openNotes ?? 0)
                .tag(Tab.notes)
            stack(.mac) { MacView() }
                .tabItem { Label("Mac", systemImage: "desktopcomputer") }
                .tag(Tab.mac)
        }
        .task {
            // keep the Mac's status and the unread count fresh while the app is open
            while !Task.isCancelled {
                await model.refreshStatus()
                await refreshNewCount()
                try? await Task.sleep(for: .seconds(30))
            }
        }
        .sheet(isPresented: $showSettings) { SettingsView() }
        .environment(\.showSettings, { showSettings = true })
    }

    private func stack<Content: View>(_ tab: Tab, @ViewBuilder _ content: () -> Content) -> some View {
        NavigationStack(path: model.binding(for: tab)) {
            content()
                .navigationDestination(for: Route.self) { route in
                    RouteView(route: route)
                }
        }
    }

    private func refreshNewCount() async {
        guard model.tab != .feed, let api = model.api, let page = try? await api.feed(limit: 50) else { return }
        model.newCount = page.items.filter { $0.version.createdAt > model.lastSeenFeedAt }.count
    }
}

struct RouteView: View {
    let route: Route
    var body: some View {
        switch route {
        case .asset(let id, let seek): AssetDetailView(assetId: id, initialSeek: seek)
        case .project(let project): ProjectDetailView(project: project)
        case .assetFolder(let project, let folder): ProjectDetailView(project: project, folder: folder)
        case .folder(let path): FileBrowserView(path: path)
        case .requests: RequestsView()
        }
    }
}

private struct ShowSettingsKey: EnvironmentKey {
    static let defaultValue: () -> Void = {}
}

extension EnvironmentValues {
    var showSettings: () -> Void {
        get { self[ShowSettingsKey.self] }
        set { self[ShowSettingsKey.self] = newValue }
    }
}

struct SettingsButton: View {
    @Environment(\.showSettings) private var showSettings
    var body: some View {
        Button(action: showSettings) { Image(systemName: "gearshape") }
            .accessibilityLabel("Settings")
    }
}
