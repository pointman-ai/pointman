import AuthenticationServices
import SafariServices
import SwiftUI

struct RootView: View {
    @Environment(AppModel.self) private var model
    @Environment(TouchTiles.self) private var tiles
    @State private var pairing: PairingRequest?
    @Environment(\.webAuthenticationSession) private var webSession
    @State private var reading: ReadingLink?
    /// a link an extension's pane opens, in a sheet (Panes/LinkPanes.swift)
    @State private var linkPane: LinkPane?

    var body: some View {
        Group {
            if !model.keychainLoaded {
                KeychainWait()                            // the Keychain is read off the main thread first (MB-739)
            } else if let host = model.keyChanged, model.isPaired {
                KeyChangedView(host: host)                // never trusted again quietly (MB-1012)
            } else if model.isPaired {
                MainTabs()
            } else {
                PairingView()
            }
        }
        .vignetteWindow((model.config ?? AppConfig()).vignette)   // the background fading to black at the edges
        .onOpenURL { url in
            if SettingsNav.shared.open(url) { return }   // pointman://settings/<page>[#<item>]
            if let id = AppModel.terminalID(in: url) { showTerminal(id); return }   // pointman://terminal/term_42
            if let link = Marketplace.Link(url) { openExtensions(link); return }    // pointman://extensions[/<publisher>/<id>]
            if PinnedLink.matches(url) { model.go(.pinned); return }                // pointman://pinned (MB-624)
            if FinishSignInLink.matches(url) { model.signInRefusal = FinishSignInLink.notFromPointman; return }   // MB-820
            if let link = model.handle(url: url) { pairing = link }
        }
        .sheet(item: $pairing) { request in
            ConfirmPairingView(request: request)
        }
        .alert(model.signInRefusal ?? "", isPresented: Binding(get: { model.signInRefusal != nil },
                                                              set: { if !$0 { model.signInRefusal = nil } })) {
            Button("Close", role: .cancel) {}
        }
        .switchesWorkspaceFromLinks()                 // pointman://workspace/<name>, once signed in
        .onAppear {                                   // a call started or joined here: its tile, or the stack's pane
            model.calls.opener = { [tiles] call in withAnimation(.snappy(duration: 0.2)) { tiles.openCall(call) } }
        }
        .onChange(of: model.calls.failure) { _, failure in   // a call that didn't go through says so (VOICE-16)
            guard let failure else { return }
            withAnimation { model.notice = failure }
            model.calls.failure = nil                     // said: the same failure again says so again
        }
        .overlay(alignment: .top) {
            if let notice = model.notice {
                Text(notice).font(.footnote.weight(.medium)).multilineTextAlignment(.center)
                    .lineLimit(3)                         // short words (LoadFailure), and never a wall of them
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
        .saveProgress()                               // a file being saved to the phone, and how it went (MB-915)
        .lookScheme()                                 // inside the app's tint: a theme's own shade wins
        .tint(Color("AccentColor"))
        // links inside messages (messageboard://asset/…) open in the app, in the current tab; web links too
        // unless they open in your browser (app.links.open; James, channel 5404 [7152])
        .environment(\.openURL, OpenURLAction { url in
            if SignInWindow.isSignIn(url, board: model.api?.baseURL) {   // a sign-in page: the system's sign-in window (MB-820)
                Task { await SignInWindow.open(url, session: webSession, model: model) }
                return .handled
            }
            if FinishSignInLink.matches(url) {            // one written in a post: not this app's sign-in
                model.notice = FinishSignInLink.notFromPointman
                return .handled
            }
            let scheme = url.scheme?.lowercased()
            if scheme == "http" || scheme == "https", (model.config ?? AppConfig()).linksOpen == .browser { return .systemAction }
            if AccountsConfig.browserOnly(url) { return .systemAction }  // the console: in Safari, where its sign-in is
            if SettingsNav.shared.open(url) { return .handled }     // pointman://settings/<page>[#<item>]
            if let id = AppModel.terminalID(in: url) {    // pointman://terminal/term_42: a Needs you record's button
                showTerminal(id)
                return .handled
            }
            if let link = WorkspaceLink(url) {            // pointman://workspace/<name>: signed in to it
                model.openWorkspace(link)
                return .handled
            }
            if let link = Marketplace.Link(url) {         // pointman://extensions[/<publisher>/<id>]: the manager
                openExtensions(link)
                return .handled
            }
            if PinnedLink.matches(url) {                  // pointman://pinned: your pins (Today's All pinned; MB-624)
                model.go(.pinned)
                return .handled
            }
            if let written = LocalTimes.written(url) {      // a post's UTC time drawn in yours: as it was written (MB-690)
                model.notice = written
                return .handled
            }
            if let page = Docs.page(for: url) {           // our docs, rendered in the app
                read(page)
                return .handled
            }
            if let request = ExtensionPanes.request(for: url) {     // a link an extension's pane opens
                linkPane = LinkPane(request: request, url: url)
                return .handled
            }
            guard let route = AppModel.route(for: url) else {
                guard scheme == "https" else { return .systemAction }
                read(url)                                 // any other page
                return .handled
            }
            model.openLink(route)
            return .handled
        })
        .fullScreenCover(item: $reading) { SafariView(url: $0.url).ignoresSafeArea() }
        // a sign-in's page goes once its value is stored (James, Rota channel 8028)
        .onReceive(NotificationCenter.default.publisher(for: .signInDone)) { note in
            guard let link = note.object as? String else { return }
            if reading?.url.absoluteString == link { reading = nil }
            withAnimation(.snappy(duration: 0.2)) { tiles.closePages(showing: link) }
        }
        .sheet(item: $linkPane) { LinkPaneSheet(request: $0.request, url: $0.url) }
        .sheet(item: Binding(get: { model.letInAsked }, set: { model.letInAsked = $0 })) { LetInSheet(id: $0.id) }
        .sheet(item: Binding(get: { model.approvalAsked }, set: { model.approvalAsked = $0 })) { ApprovalSheet(asked: $0) }
        .modifier(ArchiveConfirm())                       // "Archive MB?", from Projects' long-press (MB-537)
        .modifier(LinkTaskAsks())                         // Link to Task…'s picker on a post (MB-536)
        .modifier(TaskCloseAsks())                        // Duplicate of…'s picker, "Delete MB-12?" (MB-576)
        .modifier(CallStartSheet())                       // Start a Call… from a channel row's menu (VOICE-16)
    }

    /// A web page in the app: in a page tile beside the channel on the iPad, over everything on the iPhone.
    private func read(_ url: URL) {
        if model.columns { withAnimation(.snappy(duration: 0.2)) { tiles.openPage(url) } } else { reading = ReadingLink(url: url) }
    }

    /// A terminal's link: the terminal where this app opened it, in the tile or pane that holds it (not the sheet over
    /// it), else in the sheet; anywhere else, why it can't.
    private func showTerminal(_ id: String) {
        model.showTerminal(id) { tiles.show(terminal: $0.id.uuidString) }
    }

    /// The extensions manager, on a link's page: a tile on the iPad, the panes' stack on the iPhone.
    private func openExtensions(_ link: Marketplace.Link) {
        withAnimation(.snappy(duration: 0.2)) { tiles.openExtensions(link.page) }
    }
}

struct MainTabs: View {
    @Environment(AppModel.self) private var model
    @Environment(TouchTiles.self) private var tiles
    @Environment(\.scenePhase) private var phase
    @Environment(\.horizontalSizeClass) private var sizeClass
    @Environment(\.verticalSizeClass) private var heightClass
    /// the panes' pages moving (PaneStackView.swift)
    @State private var cards = PaneCards()

    @Environment(\.dynamicTypeSize) private var typeSize
    /// what More shows: its list or a tab, and the tab it showed last
    @State private var moreNav = MoreNav()

    /// One column, the iPhone's tabs and panes: a compact window, or accessibility text sizes, where a 240–340 pt
    /// sidebar can't hold the text (GTM-27). Else the iPad's three columns, with the selected channel kept.
    static func usesStack(sizeClass: UserInterfaceSizeClass?, typeSize: DynamicTypeSize) -> Bool {
        sizeClass != .regular || typeSize.isAccessibilitySize
    }

    /// The columns: an iPad's regular window, or any window regular both ways, such as iPhone Duo's inner screen
    /// opened flat (MB-1143). An iPhone turned sideways is regular across but compact tall, so it keeps its tabs.
    static func wantsColumns(pad: Bool, sizeClass: UserInterfaceSizeClass?, heightClass: UserInterfaceSizeClass?,
                             typeSize: DynamicTypeSize) -> Bool {
        (pad || heightClass == .regular) && !usesStack(sizeClass: sizeClass, typeSize: typeSize)
    }

    /// room for the call's pod (CallStrip); nil until the window's size is known
    @State private var duo: Bool?

    private var wantsColumns: Bool {
        Self.wantsColumns(pad: UIDevice.current.userInterfaceIdiom == .pad, sizeClass: sizeClass,
                          heightClass: heightClass, typeSize: typeSize)
    }

    var body: some View {
        Group {
            if model.columns {
                SplitView().safeAreaInset(edge: .top, spacing: 0) { TerminalBannerInset() }
                    .overlay(alignment: .bottomLeading) { HideKeyboardKey() }
            } else {
                let call = tiles.podCall(model)
                HStack(spacing: 0) {
                    VStack(spacing: 0) {
                        tabs.terminalAccessory(model, podded: call != nil)
                        if let call { CallCaptionBar(feed: call.feed) }
                    }
                    // iOS moves the bars of a screen that reaches its strip in there: a hairline off, they stay out of the pod's way
                    if call != nil { Color.primary.opacity(0.12).frame(width: 1).ignoresSafeArea() }
                }
                .overlay(alignment: .trailing) {
                    if let call {
                        CallStrip(panel: call.panel, pane: call.pane, feed: call.feed)
                            .offset(x: CallStrip.width).ignoresSafeArea(.keyboard)
                    }
                }
            }
        }
        .onChange(of: wantsColumns, initial: true) { old, on in
            model.unfolded = on && !old && !model.columns
            model.useColumns(on)
        }
        // the keyboard's room counted in, so the pod stays as you type
        .background { Color.clear.onGeometryChange(for: Bool.self) { CallStrip.fits($0.size) } action: { duo = $0 }.ignoresSafeArea() }
        .onChange(of: duo) { _, on in if let on { tiles.callPodded = on } }
        // panes (MB-290, MB-342): the iPad's tiles or the iPhone's stack, kept as your layout in core
        .onChange(of: model.columns, initial: true) { _, on in
            tiles.stacked = !on
            if on { tiles.stackShown = false }
        }
        .task {
            tiles.connect(model)
            tiles.callOn = { [weak model] in model?.calls.mayOpen($0) ?? false }
            // with no layout in core yet, only the iPad's tiles become it, and only with something in them
            await tiles.sync(model).start(seeding: model.columns && !(tiles.isSingle && tiles.focusedPanel?.content == nil))
        }
        .onChange(of: model.paneLayout) { _, l in if let l { tiles.sync(model).follow(l) } }
        .onChange(of: tiles.surfaced) { _, id in
            guard id != nil else { return }
            if tiles.stacked { tiles.stackShown = true }
            tiles.surfaced = nil
        }
        .overlay(alignment: .bottom) {
            VStack(spacing: 0) {
                NeedsUndoToast()                                     // "Dismissed · Undo" (MB-616)
                PinsUndoToast()                                      // "Pinned · Undo" (MB-624)
                ArrangedToast(sync: tiles.sync(model))
            }
            .padding(.bottom, model.columns ? 0 : 56)                // over the tab bar
            .animation(.smooth, value: tiles.sync(model).arranged?.by)
            .animation(.smooth, value: model.needsPending)
            .animation(.smooth, value: model.pins.undo)
        }
        .task {
            // the board, the machines and the badges at launch, in one request with the rest of the first
            // screen (launchAnswer); from then on core's events keep them current (followEvents): the
            // channels, members, nodes and Needs you too, so nothing is asked on a timer (it was the board
            // every 60 s and the machines every 3 minutes; ionet, channel 7376)
            await model.preferFallback()
            _ = await model.launchAnswer()
        }
        .task { await model.followEvents() }        // others' posts the moment they're written
        .followsThreads(model)                      // the threads you follow: the tab's count (MB-972)
        .task { await model.openTerminalFromLaunch() }
        .task { await model.registerDevice() }                // MB-271: this device's key, for signed terminals
        .onChange(of: phase) { _, new in
            // first: the events stop in the background, and back, a new connection and the events again,
            // which bring what happened meanwhile (or say there's a gap, and what shows loads again)
            if new == .background { model.wentAway() } else if new == .active, model.away { model.cameBack() }
            if new == .background { model.terminals.forEach { $0.wentAway() } } else if new == .active { model.terminals.forEach { $0.cameBack() } }
            // panes too: after a while away core has closed them, so they open again (shipwright, 5179 [5451])
            if new == .background { model.paneHubFor?.hub.wentAway() } else if new == .active {
                Task { await model.paneHubFor?.hub.cameBack() }
            }
        }
        // what you're looking at goes to every pane, and with each open
        .onChange(of: model.detailRoot?.channelID, initial: true) { _, channel in
            model.paneHubFor?.hub.context(PaneContext(channel: channel.map { "ch_\($0)" }))
        }
        // the panes beside the Board: the content moves to the card in front, and a swipe that made it taps
        .environment(cards)
        .onChange(of: tiles.front) { old, new in cards.follow(from: old, to: new, in: tiles.cards) }
        .sensoryFeedback(.impact(weight: .light), trigger: cards.moved)
        .environment(\.showSettings, {
            SettingsNav.shared.path = []
            SettingsNav.shared.shown = true
        })
        // a terminal (MB-265): its sheet; while the sheet is away, its live banner (over the tab bar, or the columns)
        .animation(.snappy(duration: 0.25), value: model.terminalShown)
        .frontSheets(model, on: model.listSheet == nil)        // else from the list's sheet, as a view shows one sheet
    }

    /// Your tabs (app.phone.tabs; MB-972), in your order: by default Home, Threads, Inbox and You. Past five, the first four and our own More with the rest (TabSlot): iOS's More put its navigation
    /// bar over each tab's own stack, two back buttons on every page under it (MB-743).
    private var tabs: some View {
        let more = TabSlot.inMore(model.tabs)
        return TabView(selection: slotPick) {
            ForEach(TabSlot.inBar(model.tabs)) { tab in
                stack(tab) { TabList(tab: tab) }
                    .tabItem { Label(tab.name, systemImage: tab.symbol) }
                    .badge(model.badge(tab))
                    .tag(TabSlot.tab(tab))
            }
            if !more.isEmpty {
                moreTab(more)
                    .tabItem { Label("More", systemImage: "ellipsis") }
                    .badge(more.map(model.badge).reduce(0, +))
                    .tag(TabSlot.more)
            }
        }
        .overlay(alignment: .top) { if tiles.hasPanes { PaneStrip() } }     // the panes' pills, over every page
        // a tab taken out while it's open (or one that isn't yours at launch): the first instead
        .onChange(of: model.tabs, initial: true) { _, now in
            if !now.contains(model.tab), let first = now.first { model.tab = first }
        }
        // More: the tab it showed last, and its list while it's left there; a link that opens something there
        // (another of its tabs, or a page on the one under the list) takes the list away
        .onChange(of: model.tab, initial: true) { _, tab in moreNav.shown(tab, more: more) }
        .onChange(of: moreNav.listOver.flatMap { model.paths[$0] } ?? []) { _, path in moreNav.opened(path) }
        // a list that isn't one of your tabs, opened by its ring, a link or a key: over the tabs, with its own stack
        .sheet(item: Bindable(model).listSheet) { list in
            NavigationStack(path: model.binding(for: list)) {
                TabList(tab: list)
                    .navigationDestination(for: Route.self) { RouteView(route: $0) }
                    .toolbar {
                        ToolbarItem(placement: .cancellationAction) {
                            Button("Done") { model.listSheet = nil }.accessibilityIdentifier("list-sheet-done")
                        }
                    }
            }
            .overlay(alignment: .bottom) {                           // over the tabs' own, which the sheet covers (MB-616)
                VStack(spacing: 0) {
                    NeedsUndoToast()
                    PinsUndoToast()
                }
            }
            .animation(.smooth, value: model.needsPending)
            .animation(.smooth, value: model.pins.undo)
            .frontSheets(model, on: true)
        }
    }

    /// The tab bar's pick: More for a tab past the fifth. More from another tab goes back to what it showed last, the
    /// tab or its list, as iOS's did.
    private var slotPick: Binding<TabSlot> {
        Binding(get: { TabSlot.of(model.tab, in: model.tabs) }, set: { slot in
            switch slot {
            case .tab(let tab):
                tabPick.wrappedValue = tab
            case .more:
                if let tab = moreNav.tapped(from: model.tab, more: TabSlot.inMore(model.tabs)) { tabPick.wrappedValue = tab }
            }
        })
    }

    /// More: your tabs past the fifth in a list, and the one picked in its own stack, a button at its root's leading
    /// edge back to the list; one navigation bar on every page.
    @ViewBuilder private func moreTab(_ more: [Tab]) -> some View {
        if moreNav.showsList(model.tab, more: more) {
            NavigationStack {
                List(more, id: \.self) { tab in
                    Button {
                        moreNav.picked()
                        tabPick.wrappedValue = tab
                    } label: {
                        HStack {
                            Label(tab.name, systemImage: tab.symbol)
                            Spacer()
                            if model.badge(tab) > 0 { Text("\(model.badge(tab))").foregroundStyle(.secondary) }
                            Image(systemName: "chevron.forward").font(.footnote.weight(.semibold)).foregroundStyle(.tertiary)
                        }
                        .contentShape(Rectangle())
                    }
                    .foregroundStyle(.primary)
                    .accessibilityIdentifier("more-\(tab.rawValue)")
                }
                .navigationTitle("More")
            }
        } else {
            stack(model.tab) {
                TabList(tab: model.tab)
                    .toolbar {
                        ToolbarItem(placement: .topBarLeading) {
                            Button { moreNav.back(from: model.tab) } label: { Label("More", systemImage: "chevron.backward") }
                                .accessibilityIdentifier("more-back")
                        }
                    }
            }
            .id(model.tab)
        }
    }

    /// A tab tapped while a pane is in front goes back to the Board, on that tab (straight there for another
    /// tab, sliding back for this one).
    private var tabPick: Binding<Tab> {
        Binding(get: { model.tab }, set: { tab in
            if tiles.stackShown {
                if tab != model.tab { cards.jump() }
                tiles.stackShown = false
            }
            model.tab = tab
        })
    }

    /// A tab's screens, with the panes beside them while it's the tab in front.
    private func stack<Content: View>(_ tab: Tab, @ViewBuilder _ content: () -> Content) -> some View {
        PaneDeck(tab: tab) {
            NavigationStack(path: model.binding(for: tab)) {
                content()
                    .navigationDestination(for: Route.self) { route in
                        RouteView(route: route)
                    }
            }
        }
    }

}

/// A place in the iPhone's tab bar: one of your tabs, or More, which holds those past the fifth (MB-743).
enum TabSlot: Hashable {
    case tab(Tab)
    case more

    /// the tabs in the bar: all of them up to five, else the first four, More the fifth
    static func inBar(_ tabs: [Tab]) -> [Tab] { tabs.count > 5 ? Array(tabs.prefix(4)) : tabs }
    /// those in More
    static func inMore(_ tabs: [Tab]) -> [Tab] { tabs.count > 5 ? Array(tabs.dropFirst(4)) : [] }
    static func of(_ tab: Tab, in tabs: [Tab]) -> TabSlot { inMore(tabs).contains(tab) ? .more : .tab(tab) }
}

/// What the iPhone's own More shows (MB-743): its list over one of its tabs, or the tab; and the tab it showed last,
/// which More tapped from another tab goes back to, as it was left.
struct MoreNav: Equatable {
    /// More's list, over this tab of those past the fifth (nil: the tab itself)
    var listOver: Tab?
    /// the tab past the fifth More showed last
    var lastMore: Tab?

    /// More shows its list, `tab` in front: over its tab, or while another tab's in front
    func showsList(_ tab: Tab, more: [Tab]) -> Bool { listOver == tab || !more.contains(tab) }

    /// More tapped from `tab`: the tab to go to, the one it showed last (its list too, if it was left there), or its
    /// list over the first the first time; nil when More's in front already.
    mutating func tapped(from tab: Tab, more: [Tab]) -> Tab? {
        guard !more.contains(tab), let to = lastMore.flatMap({ more.contains($0) ? $0 : nil }) ?? more.first else { return nil }
        if lastMore != to { listOver = to }          // never been: its list
        return to
    }

    /// A tab picked in More's list.
    mutating func picked() { listOver = nil }

    /// More's button at a tab's root: back to the list.
    mutating func back(from tab: Tab) { listOver = tab }

    /// `tab` is in front now. Another of More's, opened by a link, takes the list away; one in the bar leaves it, so
    /// More tapped again shows it.
    mutating func shown(_ tab: Tab, more: [Tab]) {
        guard more.contains(tab) else { return }
        lastMore = tab
        if tab != listOver { listOver = nil }
    }

    /// The path of the tab under the list now `path`: a page opened there (a link) takes the list away.
    mutating func opened(_ path: [Route]) { if !path.isEmpty { listOver = nil } }
}

/// A tab's list, in its tab or (when it isn't one of your tabs) in its sheet over them.
struct TabList: View {
    @Environment(AppModel.self) private var model
    let tab: Tab

    var body: some View {
        switch tab {
        case .today: TodayView(open: { model.open($0, in: .today) }, go: { model.go(to: $0) })
        case .needsYou: NeedsYouView()
        case .extensions:
            ExtensionsList()
                .toolbar { ToolbarItem(placement: .topBarTrailing) { SettingsButton() } }
        case .board: HomeView()
        case .inbox: InboxView()
        case .projects: ProjectsView()
        case .mac: MachinesView()
        case .workflows: WorkflowsPage()
        case .pinned: PinnedView()
        case .threads: ThreadsListView()
        case .you: YouView()
        }
    }
}

/// The extensions manager as a list of its own (James, channel 9921 [12920]): the iPhone's tab, or its sheet. On the iPad
/// it's a tile (TouchTiles.openExtensions).
struct ExtensionsList: View {
    var body: some View {
        ExtensionsManager()
            .background { SkyBackground() }
            .navigationTitle("Extensions")
            .navigationBarTitleDisplayMode(.inline)
    }
}

extension View {
    /// What comes up over everything (Settings, a terminal, a machine's key check), from what's in front: the tabs, or
    /// a list's sheet over them (`on` for the one in front).
    func frontSheets(_ model: AppModel, on: Bool) -> some View {
        sheet(isPresented: Binding(get: { on && SettingsNav.shared.shown }, set: { SettingsNav.shared.shown = $0 })) { SettingsView() }
            .terminalPresentation(model, on: on)
            .machineKeyCheck(model, on: on)
    }
}

struct RouteView: View {
    @Environment(AppModel.self) private var model
    let route: Route
    var body: some View {
        switch route {
        case .asset(let id, let seek, let version, let channel):
            if let channel {
                AssetPager(channelId: channel, assetId: id, version: version, seek: seek,
                           known: model.channelMedia[channel] ?? [])
            }
            else { AssetDetailView(assetId: id, initialSeek: seek, initialVersion: version) }
        case .folder(let path): FileBrowserView(path: path)
        case .requests: RequestsView()
        case .profile(let handle): ProfileView(handle: handle)
        case .channel(let id, let focus): ChannelView(channelId: id, focus: focus)
        case .thread(let channel, let root, _): ThreadView(channel: channel, root: root)
        case .message(let id): MessageAttachmentsView(messageId: id)
        case .list(let tab): TabList(tab: tab)
        case .doc(let url): SafariView(url: url).ignoresSafeArea()
        case .project(let key, _): ProjectScreen(key: key, open: { model.open(.item($0)) })
        case .item(let id): ProjectItemView(id: id)
        case .myWork: MyWorkView()
        case .roadmap: ProjectBoardView(roadmap: { model.open(.item($0)) })
        case .machine(let name): MachinePartsPage(machine: model.machine(ofNode: name))
        case .workflow(let workflow, let run): WorkflowLinkPage(workflow: workflow, run: run)
        // where these live opens instead (AppModel.open, follow): never pushed
        case .post, .run, .ext, .pane, .call, .job, .approval, .needs, .terminal, .secret: EmptyView()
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

/// A doc to read in the app.
struct ReadingLink: Identifiable {
    let url: URL
    var id: String { url.absoluteString }
}

/// Safari's in-app view: our docs on Spacesheep, rendered, with a sign-in that lasts (and Google's
/// sign-in allowed, which a plain web view isn't).
struct SafariView: UIViewControllerRepresentable {
    let url: URL
    /// false: its touches go to what's over it (a page tile without the focus: its cover, TilesView), which they
    /// otherwise never would, as Safari's own process takes them
    var touches = true

    func makeUIViewController(context: Context) -> SFSafariViewController {
        let safari = SFSafariViewController(url: url)
        safari.dismissButtonStyle = .close
        safari.preferredControlTintColor = UIColor(named: "AccentColor")
        safari.view.isUserInteractionEnabled = touches
        return safari
    }

    func updateUIViewController(_ controller: SFSafariViewController, context: Context) {
        if controller.view.isUserInteractionEnabled != touches { controller.view.isUserInteractionEnabled = touches }
    }
}

/// A board on your Wi-Fi answered with another key than the one this device paired with: nothing more is sent to it.
/// Pairing again (a new code from the Mac) is the only way to trust a new key. Laid out as the other pairing screens.
struct KeyChangedView: View {
    @Environment(AppModel.self) private var model
    let host: String

    var body: some View {
        VStack(spacing: Space.l) {
            Spacer()
            Image(systemName: "exclamationmark.lock").font(.system(size: 52)).foregroundStyle(Tone.needsYou)
            Text("Your board's key changed").font(.title2.bold())
            Text("\(host) answered with a key this iPhone didn't pair with, so nothing was sent. If Pointman was set up again on that Mac, run `sudo\u{00A0}pointman\u{00A0}pair` there and pair again. If not, something on this Wi\u{2011}Fi may be pretending to be it.")
                .foregroundStyle(.secondary).multilineTextAlignment(.center)
            Button("Pair again") { model.unpair() }.inkButton()
            Spacer()
        }
        .pairingScreen()
    }
}

/// A phone's keyboard across a wide window (iPhone Duo opened flat, MB-1148) has no key to put it away, as an
/// iPad's has: one just above it, on the list's side. Not for a terminal, whose key bar has its own, nor a reply box,
/// which has it in its row: over it, it covered the box's + (MB-1198).
struct HideKeyboardKey: View {
    /// the reply boxes with the cursor in them
    @MainActor @Observable final class Boxes {
        static let shared = Boxes()
        var typing: Set<UUID> = []
    }
    @State private var up = false

    var body: some View {
        Group {
            if up && Boxes.shared.typing.isEmpty && UIDevice.current.userInterfaceIdiom == .phone {
                Self.key.background(.bar, in: Circle()).padding(Space.s).transition(.opacity)
            }
        }
        .animation(.easeOut(duration: 0.15), value: up)
        .onReceive(NotificationCenter.default.publisher(for: UIResponder.keyboardWillShowNotification)) { _ in
            up = !(FirstResponder.current is KeyedTerminalView)
        }
        .onReceive(NotificationCenter.default.publisher(for: UIResponder.keyboardWillHideNotification)) { _ in up = false }
    }

    static var key: some View {
        Button {
            UIApplication.shared.sendAction(#selector(UIResponder.resignFirstResponder), to: nil, from: nil, for: nil)
        } label: {
            Image(systemName: "keyboard.chevron.compact.down")
                .font(.body.weight(.medium))
                .frame(width: 44, height: 44)
                .contentShape(Circle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel("Hide the keyboard")
        .accessibilityIdentifier("hide-keyboard")
    }
}

/// What has the keys now: the responder chain's first, found by sending it an action.
enum FirstResponder {
    fileprivate static weak var found: UIResponder?
    static var current: UIResponder? {
        found = nil
        UIApplication.shared.sendAction(#selector(UIResponder.mbFoundFirst(_:)), to: nil, from: nil, for: nil)
        return found
    }
}

extension UIResponder {
    @objc fileprivate func mbFoundFirst(_ sender: Any?) { FirstResponder.found = self }
}
