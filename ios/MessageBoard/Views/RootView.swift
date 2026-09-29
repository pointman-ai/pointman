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
        .overlay(alignment: .top) {
            if let notice = model.notice {
                Text(notice).font(.footnote.weight(.medium)).multilineTextAlignment(.center)
                    .padding(.horizontal, 14).padding(.vertical, 10)
                    .background(.regularMaterial, in: Capsule())
                    .padding(.top, 8).padding(.horizontal, 16)
                    .transition(.move(edge: .top).combined(with: .opacity))
                    .task {
                        try? await Task.sleep(for: .seconds(5))
                        withAnimation { if model.notice == notice { model.notice = nil } }
                    }
                    .onTapGesture { withAnimation { model.notice = nil } }
            }
        }
        .animation(.default, value: model.notice)
        .tint(Color("AccentColor"))
        // links inside messages (messageboard://asset/…) open in the app, in the current tab
        .environment(\.openURL, OpenURLAction { url in
            guard let route = AppModel.route(for: url) else { return .systemAction }
            model.open(route)
            return .handled
        })
    }
}

struct MainTabs: View {
    @Environment(AppModel.self) private var model
    @Environment(\.scenePhase) private var phase
    @State private var showSettings = false

    var body: some View {
        @Bindable var model = model
        TabView(selection: $model.tab) {
            stack(.board) { BoardView() }
                .tabItem { Label("Board", systemImage: "bubble.left.and.bubble.right.fill") }
                .badge(model.boardBadge)
                .tag(Tab.board)
            stack(.inbox) { InboxView() }
                .tabItem { Label("Inbox", systemImage: "tray.fill") }
                .badge(model.inboxUnread)
                .tag(Tab.inbox)
            stack(.dailies) { FeedView() }
                .tabItem { Label("Dailies", systemImage: "film.stack.fill") }
                .badge(model.newCount)
                .tag(Tab.dailies)
            stack(.mac) { MacView() }
                .tabItem { Label("Mac", systemImage: "desktopcomputer") }
                .tag(Tab.mac)
        }
        .task {
            // keep the board, the Mac's status and the badges fresh while the app is open: a long poll
            // that answers the moment something changes, or plain polling against an older server
            await model.preferFallback()
            async let board: Void = model.refreshBoard()
            async let status: Void = model.refreshStatus()
            _ = await (board, status)
            var tick = 0
            while !Task.isCancelled {
                if await model.followChanges() { continue }
                try? await Task.sleep(for: .seconds(model.liveUpdates ? 3 : 10))
                await model.refreshBoard()
                if tick % 3 == 0 {
                    await model.refreshStatus()
                    await refreshNewCount()
                }
                tick += 1
            }
        }
        .onChange(of: phase) { _, new in
            if new == .active { Task { await model.refreshBoard() } }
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
        guard model.tab != .dailies, let api = model.api, let page = try? await api.feed(limit: 50) else { return }
        model.newCount = page.items.filter { $0.version.createdAt > model.lastSeenFeedAt }.count
    }
}

struct RouteView: View {
    let route: Route
    var body: some View {
        switch route {
        case .asset(let id, let seek, let version): AssetDetailView(assetId: id, initialSeek: seek, initialVersion: version)
        case .project(let project): ProjectDetailView(project: project)
        case .assetFolder(let project, let folder): ProjectDetailView(project: project, folder: folder)
        case .folder(let path): FileBrowserView(path: path)
        case .requests: RequestsView()
        case .channel(let id, let focus): ChannelView(channelId: id, focus: focus)
        case .thread(let id): ThreadView(messageId: id)
        case .message(let id): MessageAttachmentsView(messageId: id)
        case .projects: ProjectsView()
        case .notes: NotesView()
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
