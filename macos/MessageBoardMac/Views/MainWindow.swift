import SwiftUI

struct MainWindow: View {
    @Environment(AppModel.self) private var model
    @Environment(Navigator.self) private var nav
    @State private var pairing: PairingRequest?

    var body: some View {
        Group {
            if model.isPaired {
                BoardSplitView()
                    .id(model.reloads)                    // made again by Force Reload: every screen loads as at a launch
            } else {
                PairingView()
            }
        }
        .vignetteWindow((model.config ?? AppConfig()).vignette)   // the background fading to black at the edges
        .onOpenURL { url in
            if let link = AppModel.parsePairing(url.absoluteString) {
                pairing = link
            } else {
                _ = nav.handle(url, links: (model.config ?? AppConfig()).linksOpen)
            }
        }
        .onAppear {                                       // a terminal's link: that terminal, where this app has it
            nav.terminalLink = { [weak model, weak nav] id in if let model { nav?.show(terminal: id, in: model) } }
        }
        .sheet(item: $pairing) { request in ConfirmPairingView(request: request) }
        .sheet(item: Binding(get: { model.letInAsked }, set: { model.letInAsked = $0 })) {
            LetInSheet(id: $0.id).frame(minWidth: 420, minHeight: 260)
        }
        .overlay(alignment: .top) {
            if let notice = model.notice {
                Text(notice).font(.callout.weight(.medium))
                    .padding(.horizontal, 14).padding(.vertical, 8)
                    .background(.regularMaterial, in: Capsule())
                    .padding(.top, 8)
                    .transition(.move(edge: .top).combined(with: .opacity))
                    .task {
                        try? await Task.sleep(for: .seconds(5))
                        withAnimation { if model.notice == notice { model.notice = nil } }
                    }
                    .clickable()
                    .onTapGesture { withAnimation { model.notice = nil } }
            }
        }
        .animation(.default, value: model.notice)
        // links inside posts (messageboard://asset/…) open here rather than in another app
        .environment(\.openURL, OpenURLAction { url in
            nav.handle(url, links: (model.config ?? AppConfig()).linksOpen) ? .handled : .systemAction
        })
    }
}

/// Sidebar (inbox, channels, DMs) · a channel's threads or the inbox · the open thread.
struct BoardSplitView: View {
    @Environment(AppModel.self) private var model
    @Environment(Navigator.self) private var nav
    @Environment(\.openWindow) private var openWindow
    @Environment(\.controlActiveState) private var active
    /// the window's zoom (View › Zoom Out; AppZoom)
    @Environment(\.appZoom) private var zoom
    @State private var newThread = false
    @State private var newChannel = false
    @State private var newDM = false
    @State private var jumping = false
    @State private var keyMap = false
    @FocusState private var searchFocused: Bool
    @State private var columns = NavigationSplitViewVisibility.all
    @State private var fold = SidebarFold()
    /// the window's room (in its zoom's points), for a sheet that would be wider than the window (Keyboard Shortcuts)
    @State private var room = CGSize(width: 1240, height: 860)
    /// the columns showing before a page filled the window, to go back to
    @State private var columnsBeforePage: NavigationSplitViewVisibility?

    var body: some View {
        @Bindable var nav = nav
        split
        .animation(.snappy(duration: 0.25), value: model.terminalShown)
        // the toolbar over the panes' sky (MB-214): with no buttons of its own in the middle column
        // (Today, Telemetry), macOS 26 joins the middle and right toolbars into one with an opaque grey
        // backing, windowed and in full screen; a transparent title bar draws none, as with a channel open
        .background(WindowProbe { window in
            if let window, !window.titlebarAppearsTransparent { window.titlebarAppearsTransparent = true }
            if let window { FullScreenToolbar.watch(window) }
        })
        .onGeometryChange(for: CGSize.self) { $0.size } action: { room = $0 }
        .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { width in
            if let show = fold.resized(to: width, showing: columns == .all) {
                withAnimation(.snappy(duration: 0.25)) { columns = show ? .all : .doubleColumn }
            }
        }
        .onChange(of: columns) { _, now in if now == .all { fold.folded = false } }   // you opened it yourself
        .onChange(of: nav.pageFills) { _, fills in                 // a page filling the window, and back
            withAnimation(.snappy(duration: 0.25)) {
                if fills {
                    columnsBeforePage = columns
                    columns = .detailOnly
                } else {
                    columns = columnsBeforePage ?? .all
                    columnsBeforePage = nil
                }
            }
        }
        .searchable(text: $nav.search, placement: .sidebar, prompt: "Search the board")
        .searchFocused($searchFocused)
        .onReceive(NotificationCenter.default.publisher(for: .focusSearch)) { _ in searchFocused = true }
        .onReceive(NotificationCenter.default.publisher(for: .keyAction)) { note in
            if let id = note.object as? String { keyAction(id) }
        }
        .task { await live() }
        .task { await model.followEvents() }        // others' posts the moment they're written
        .task { await model.registerDevice() }      // MB-271: this device's key, for signed terminals
        .task { await nav.layoutSync(model).start() }           // MB-342: the tiles as your layout in core
        // panes after the Mac sleeps: core has closed them by then, so they open again (shipwright, 5179 [5451])
        .onReceive(NSWorkspace.shared.notificationCenter.publisher(for: NSWorkspace.willSleepNotification)) { _ in
            model.paneHubFor?.hub.wentAway()
            model.wentAway()                        // its events stop until it wakes
            model.terminals.forEach { $0.wentAway() }
        }
        .onReceive(NSWorkspace.shared.notificationCenter.publisher(for: NSWorkspace.didWakeNotification)) { _ in
            model.cameBack()                        // a new connection to core after a sleep it outlasted, and events again
            model.terminals.forEach { $0.cameBack() }   // each asked at once if its link outlasted the sleep
            Task { await model.paneHubFor?.hub.cameBack() }
        }
        // a visit's time on screen stops while another app is in front, the screen locked too (Support/Engagements.swift)
        .onAppear { model.engagements.pause(!NSApp.isActive) }
        .onReceive(NotificationCenter.default.publisher(for: NSApplication.didResignActiveNotification)) { _ in
            model.engagements.pause(true)
        }
        .onReceive(NotificationCenter.default.publisher(for: NSApplication.didBecomeActiveNotification)) { _ in
            model.engagements.pause(false)
        }
        // what you're looking at goes to every pane, and with each open
        .onChange(of: nav.thread, initial: true) { _, thread in
            model.paneHubFor?.hub.context(PaneContext(thread: thread.map { "thr_\($0)" }, item: nav.item))
        }
        .onChange(of: nav.item) { _, item in
            model.paneHubFor?.hub.context(PaneContext(thread: nav.thread.map { "thr_\($0)" }, item: item))
        }
        .onChange(of: model.paneLayout) { _, l in if let l { nav.layoutSync(model).follow(l) } }
        .overlay(alignment: .bottom) { ArrangedToast(sync: nav.layoutSync(model)).animation(.smooth, value: nav.layoutSync(model).arranged?.by) }
        .machineKeyCheck(model)                     // MB-274: a machine key checked before sealing to it
        .task { await Notifier.requestPermission() }
        .onChange(of: model.inboxUnread) { old, new in
            Notifier.badge(new)
            if new > old, let api = model.api { Task { await Notifier.check(api, openThread: nav.thread) } }
        }
        // back in front: with live events the counts are current, so this goes with the others (MB-311)
        .onChange(of: active) { _, now in
            if now == .key, !model.liveUpdates { Task { await model.refreshBoard() } }       // events carry the badges
        }
        .onReceive(NotificationCenter.default.publisher(for: .newThread)) { _ in newThread = true }
        .onReceive(NotificationCenter.default.publisher(for: .newChannel)) { _ in newChannel = true }
        .onReceive(NotificationCenter.default.publisher(for: .newDM)) { _ in newDM = true }
        .sheet(isPresented: $newThread) { NewThreadSheet(channelId: currentChannel) }
        .sheet(isPresented: $newChannel) { NewChannelSheet() }
        .sheet(isPresented: $newDM) { NewDMSheet() }
        .onReceive(NotificationCenter.default.publisher(for: .jump)) { _ in jumping = true }
        .onReceive(NotificationCenter.default.publisher(for: .keyMap)) { _ in keyMap = true }
        .sheet(isPresented: $jumping) { JumpSheet() }
        .modifier(LetAgentHost())
        .sheet(isPresented: $keyMap) { KeyMapSheet(room: CGSize(width: room.width - 40, height: room.height - 60)) }
    }

    /// A project's board fills the window, with no column waiting for a card (James, thread 2295
    /// [2298]); the card opens in an inspector on the right while one is picked, and Esc or the
    /// toolbar's button puts it away.
    @ViewBuilder private var split: some View {
        if onBoard && nav.search.trimmingCharacters(in: .whitespaces).isEmpty {
            projectSplit
        } else {
            threeColumns
        }
    }

    private var projectSplit: some View {
        @Bindable var nav = nav
        return NavigationSplitView(columnVisibility: $columns) {
            Sidebar(showsNew: columns != .detailOnly)
                .navigationSplitViewColumnWidth(min: sidebarMin, ideal: 220 / unzoomed, max: 280 / unzoomed)
        } detail: {
            NavigationStack(path: $nav.detailPath) {
                Group {
                    if case .project(let key)? = nav.sidebar {
                        ProjectScreen(key: key, open: { id in withAnimation(.snappy(duration: 0.25)) { nav.item = id } }).id(key)
                    } else if nav.sidebar == .roadmap {
                        ProjectBoardView(roadmap: { id in withAnimation(.snappy(duration: 0.25)) { nav.item = id } })
                    }
                }
                .inspector(isPresented: Binding(get: { nav.item != nil },
                                                set: { open in if !open { nav.item = nil } })) {
                    Group {
                        if let item = nav.item { ProjectItemView(id: item).id(item) }   // its card, then its thread as the comments
                    }
                    .paneBackdrop(.sky)
                    // its edge: on the same sky as the board, the columns it covers ended mid-word ("In revie") with
                    // nothing to show where the card began
                    .overlay(alignment: .leading) { Rectangle().fill(.separator).frame(width: 1).ignoresSafeArea() }
                    .inspectorColumnWidth(min: 380, ideal: 500, max: 800)
                }
                .toolbar {
                    if nav.item != nil {
                        ToolbarItem(placement: .primaryAction) {
                            Button { withAnimation(.snappy(duration: 0.25)) { nav.item = nil } } label: {
                                Label("Hide card", systemImage: "sidebar.trailing")
                            }
                            .keyboardShortcut(.escape, modifiers: [])
                            .help("Hide the card (Esc)")
                        }
                    }
                }
                .navigationDestination(for: Route.self) { route in RouteView(route: route) }
                .modifier(TerminalBannerInset(always: true, inPanel: false))
            }
        }
    }

    // the thread is what you're here for: as the window narrows the sidebar folds away first
    // (SidebarFold), the split view takes the rest from the thread, but never below 400 pt
    private var threeColumns: some View {
        @Bindable var nav = nav
        return NavigationSplitView(columnVisibility: $columns) {
            Sidebar(showsNew: columns == .all)
                .navigationSplitViewColumnWidth(min: sidebarMin, ideal: 220 / unzoomed, max: 280 / unzoomed)
        } content: {
            Group {
                if !nav.search.trimmingCharacters(in: .whitespaces).isEmpty {
                    SearchResultsView(query: nav.search)
                } else {
                    switch nav.sidebar {
                    case .today: TodayView(open: { nav.open($0) }, go: { nav.sidebar = $0 == .needsYou ? .needsYou : .machines })
                    case .channel(let id): ThreadListView(channelId: id).id(id)
                    case .usage: TelemetryView()
                    case .needsYou: NeedsYouListView()
                    case .machines: MachinesListView()
                    case .project, .roadmap, .inbox, nil: InboxListView()   // a project has its own layout (projectSplit)
                    }
                }
            }
            // the whole column: at its own size (Telemetry while it loads), the sky behind it was a strip
            // between grey (MB-215), as the empty thread pane was (2805a88)
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .paneBackdrop()                           // MB-76: the theme's scene with Background on, else its sky
            .overlay { if panelsReachTop { HeaderDrag() } }   // the title's room over the list still moves the window
            .navigationSplitViewColumnWidth(min: 260, ideal: 320, max: 420)
        } detail: {
            NavigationStack(path: $nav.detailPath) {
                PanelsView()                          // the thread, or several panels (Tiles, 649 [4106])
                .modifier(DetailToolbarSection())
                .navigationDestination(for: Route.self) { route in RouteView(route: route) }
                .terminalPane(model, inPanel: nav.panels.hasTerminal)   // MB-265: a terminal on the thread's right, unless a panel has it
                .modifier(TerminalBannerInset(always: false, inPanel: nav.panels.hasTerminal))
            }
            .paneBackdrop(.sky)                       // MB-178: the thread on the theme's sky, as on the iPhone
            .environment(\.panelsReachTop, panelsReachTop)
            .navigationSplitViewColumnWidth(min: 400, ideal: 640)
        }
        // the window's title spans the header, over the panels too, and takes its clicks: it gives way while
        // they're up there (each panel has its own title, and the list's buttons move over the list)
        .toolbar(removing: panelsReachTop ? .title : nil)
    }

    /// Several panels go up into the window's header, 52 pt of sky over them (James, 5827 [6509]), when the
    /// sidebar or the list is beside them with the traffic lights and the window's buttons, and no terminal
    /// banner is under the header. Not in full screen: there the toolbar is a window of its own over the content,
    /// and the grey AppKit put behind it at times covered the panels' tops (James, 1018 [9764]).
    private var panelsReachTop: Bool {
        nav.panels.count > 1 && nav.detailPath.isEmpty && columns != .detailOnly && !FullScreenState.shared.on
            && !(model.terminal != nil && !model.terminalShown && !nav.panels.hasTerminal)
    }

    /// Zoomed out, the sidebar keeps its width on the screen, at least its usual one: the toolbar's part over it,
    /// which doesn't zoom, has room for its buttons.
    private var unzoomed: CGFloat { min(zoom, 1) }
    private var sidebarMin: CGFloat { zoom < 1 ? 220 / zoom : 180 }

    /// a project's board is open, so it gets the window
    private var onBoard: Bool {
        if case .project? = nav.sidebar { return true }
        return nav.sidebar == .roadmap
    }

    /// whether the sidebar shows: a project's board has two columns, the rest three
    private var sidebarShown: Bool { onBoard ? columns != .detailOnly : columns == .all }

    /// the middle column is a list of threads (a channel's, the inbox, Needs you), which can take the keys
    private var middleList: Bool {
        guard !onBoard, nav.search.trimmingCharacters(in: .whitespaces).isEmpty else { return false }
        switch nav.sidebar {
        case .channel?, .inbox?, .needsYou?, nil: return true
        default: return false
        }
    }

    /// The keys for the window's parts (MacActions posts them, keys.toml's): the sidebar shown or hidden,
    /// the focus in it or in the thread list, and the channel next to the open one. The next and previous
    /// thread are the list's (ListKeys).
    private func keyAction(_ id: String) {
        let snappy = Animation.snappy(duration: 0.25)
        switch id {
        case "view.sidebar":
            let show = !sidebarShown
            withAnimation(snappy) { columns = show ? .all : (onBoard ? .detailOnly : .doubleColumn) }
            fold.folded = false                    // yours: widening the window doesn't bring it back
        case "focus.sidebar":
            if sidebarShown { nav.sidebarFocus = true; return }
            withAnimation(snappy) { columns = .all }
            Task { try? await Task.sleep(for: .milliseconds(300)); nav.sidebarFocus = true }   // once it's there
        case "focus.threads":
            guard middleList else { return }
            if nav.pageFills {                     // a page has the window: the columns come back first
                nav.pageFull = false
                Task { try? await Task.sleep(for: .milliseconds(300)); nav.listFocus = true }
            } else {
                nav.listFocus = true
            }
        case "go.next_channel": stepChannel(1)
        case "go.previous_channel": stepChannel(-1)
        case "panels.focus_left": focusAcross(.left)
        case "panels.focus_right": focusAcross(.right)
        default: break
        }
    }

    /// ⌥⌘← → and ctrl+w h/l, as Neovim's windows: the sidebar, the thread list, then the panels, left to
    /// right. Across the panels while one has the keys, and past the leftmost to the list (or the sidebar
    /// where there's no list).
    private func focusAcross(_ d: PanelDirection) {
        switch (nav.keysIn, d) {
        case (.sidebar?, .left): break
        case (.sidebar?, _): if middleList { keyAction("focus.threads") } else { nav.enterPanel() }
        case (.list?, .left): keyAction("focus.sidebar")
        case (.list?, _): nav.enterPanel()
        case (nil, _):
            let typing = Navigator.typing
            if nav.panels.moveFocus(d) { nav.enterPanel(typing: typing); return }
            if d == .left { keyAction(middleList ? "focus.threads" : "focus.sidebar") }
        }
    }

    /// The channel below (1) or above (-1) the open one in the sidebar, channels then direct messages;
    /// from anything else there, the first (or the last).
    private func stepChannel(_ by: Int) {
        let order = model.channels.filter { !$0.isDM } + model.channels.filter(\.isDM)
        var here: Int?
        if case .channel(let id)? = nav.sidebar { here = order.firstIndex { $0.id == id } }
        let next = here.map { $0 + by } ?? (by > 0 ? 0 : order.count - 1)
        if order.indices.contains(next) { nav.sidebar = .channel(order[next].id) }
    }

    private var currentChannel: Int? {
        if case .channel(let id) = nav.sidebar { return id }
        return model.channels.first { !$0.isDM }?.id
    }

    /// Keep the board, the badges and the Mac's status fresh while the app runs: a long poll that
    /// answers the moment something changes, or plain polling against an older server.
    private func live() async {
        await model.preferFallback()
        async let board: Void = model.refreshBoard()
        async let status: Void = model.refreshStatus()
        _ = await (board, status)
        Notifier.badge(model.inboxUnread)
        if let api = model.api { await Notifier.check(api, openThread: nil) }
        // core's events reload what changed the moment it does (followEvents); this catches up now
        // and then, or every 10 s while events can't be followed
        var tick = 0
        while !Task.isCancelled {
            try? await Task.sleep(for: .seconds(model.liveUpdates ? 60 : 10))
            await model.refreshBoard()
            if tick % 3 == 0 { await model.refreshStatus() }
            tick += 1
        }
    }
}

/// Full screen keeps the toolbar, with New and the sidebar's toggle (James, 1018 [6745]), on the theme rather
/// than grey (5827 [6510]). There AppKit moves the title bar into a window of its own over the top of the
/// screen, which draws a backdrop of its own; its backgrounds go, so the panes' sky under it shows, as it
/// does windowed. Its views are named in the log (MARK FULLSCREEN), to see what a macOS draws there.
///
/// AppKit showed that backdrop again a while later, grey over the top of the screen until full screen was left
/// and entered again (James, 1018 [9764]): they're kept hidden now, each one AppKit shows again hidden at once,
/// and the bar looked over again for new ones as it moves or resizes (the menu bar coming down), as its toolbar
/// changes, and as the window or the app comes back to the front.
@MainActor
enum FullScreenToolbar {
    private static var watching = Set<ObjectIdentifier>()
    /// the bar being kept clear while its window's in full screen
    private static var keeper: Keeper?

    private final class Keeper {
        weak var bar: NSWindow?
        /// the backdrops hidden, each watched for AppKit showing it again
        var hidden: [ObjectIdentifier: NSKeyValueObservation] = [:]
        var observers: [NSObjectProtocol] = []
        var soon = false

        init(bar: NSWindow) { self.bar = bar }
    }

    static func watch(_ window: NSWindow) {
        guard watching.insert(ObjectIdentifier(window)).inserted else { return }
        FullScreenState.shared.on = window.styleMask.contains(.fullScreen)
        let center = NotificationCenter.default
        center.addObserver(forName: NSWindow.willEnterFullScreenNotification, object: window, queue: .main) { _ in
            MainActor.assumeIsolated { FullScreenState.shared.on = true }
        }
        center.addObserver(forName: NSWindow.willExitFullScreenNotification, object: window, queue: .main) { _ in
            MainActor.assumeIsolated {
                FullScreenState.shared.on = false
                stopKeeping()
            }
        }
        center.addObserver(forName: NSWindow.didEnterFullScreenNotification, object: window, queue: .main) { [weak window] _ in
            MainActor.assumeIsolated {
                guard let window else { return }
                keep(window)
                DispatchQueue.main.asyncAfter(deadline: .now() + 0.5) {                    // its views can come a moment later
                    MainActor.assumeIsolated { keep(window) }
                }
            }
        }
        if window.styleMask.contains(.fullScreen) { keep(window) }
    }

    /// The window holding this window's toolbar in full screen, kept clear.
    static func keep(_ window: NSWindow) {
        guard let bar = window.toolbar?.items.compactMap({ $0.view?.window }).first(where: { $0 !== window }) else {
            Perf.mark("FULLSCREEN no toolbar window")
            return
        }
        keepClear(bar, of: window)
    }

    /// `bar`'s backgrounds hidden and kept so, until `stopKeeping`.
    static func keepClear(_ bar: NSWindow, of window: NSWindow) {
        if keeper?.bar !== bar {
            stopKeeping()
            let kept = Keeper(bar: bar)
            keeper = kept
            let again: @Sendable (Notification) -> Void = { _ in
                MainActor.assumeIsolated {
                    guard let kept = keeper, !kept.soon else { return }
                    kept.soon = true
                    DispatchQueue.main.async {
                        MainActor.assumeIsolated {
                            kept.soon = false
                            if let bar = kept.bar, keeper === kept { clear(bar) }
                        }
                    }
                }
            }
            let center = NotificationCenter.default
            let changes: [(Notification.Name, AnyObject?)] = [
                (NSWindow.didResizeNotification, bar), (NSWindow.didMoveNotification, bar),
                (NSWindow.didChangeOcclusionStateNotification, bar),
                (NSWindow.didBecomeKeyNotification, window), (NSWindow.didResignKeyNotification, window),
                (NSWindow.didChangeScreenNotification, window),
                (NSToolbar.willAddItemNotification, window.toolbar), (NSToolbar.didRemoveItemNotification, window.toolbar),
                (NSApplication.didBecomeActiveNotification, NSApp),
            ]
            for (name, object) in changes {
                kept.observers.append(center.addObserver(forName: name, object: object, queue: .main, using: again))
            }
        }
        clear(bar)
    }

    static func stopKeeping() {
        guard let kept = keeper else { return }
        kept.observers.forEach(NotificationCenter.default.removeObserver)
        kept.hidden.values.forEach { $0.invalidate() }
        keeper = nil
    }

    /// The bar's backgrounds hidden, its own cleared; the ones that weren't hidden yet named in the log.
    private static func clear(_ bar: NSWindow) {
        bar.backgroundColor = .clear
        bar.isOpaque = false
        var hidden: [String] = []
        func walk(_ view: NSView, _ depth: Int, _ tree: inout [String]) {
            let name = String(describing: type(of: view))
            tree.append(String(repeating: " ", count: depth) + name)
            if backdrop(view) {
                if !view.isHidden {
                    view.isHidden = true
                    hidden.append(name)
                }
                if let kept = keeper, kept.hidden[ObjectIdentifier(view)] == nil {
                    kept.hidden[ObjectIdentifier(view)] = view.observe(\.isHidden, options: [.new]) { shown, _ in
                        guard !shown.isHidden else { return }
                        DispatchQueue.main.async {                       // after AppKit's own change, not within it
                            MainActor.assumeIsolated {
                                guard keeper === kept, !shown.isHidden else { return }
                                shown.isHidden = true
                                Perf.mark("FULLSCREEN \(type(of: shown)) shown again: hidden")
                            }
                        }
                    }
                }
                return
            }
            if name.contains("ToolbarView") { return }      // the items and their own glass stay as they are
            for sub in view.subviews { walk(sub, depth + 1, &tree) }
        }
        var tree: [String] = []
        if let root = bar.contentView?.superview ?? bar.contentView { walk(root, 0, &tree) }
        if !hidden.isEmpty {
            Perf.mark("FULLSCREEN \(type(of: bar)) hid \(hidden.joined(separator: ", ")) in \(tree.prefix(40).joined(separator: " / "))")
        }
    }

    /// A view that only paints behind the toolbar: a material or a background, holding none of its items.
    private static func backdrop(_ view: NSView) -> Bool {
        let name = String(describing: type(of: view))
        guard view is NSVisualEffectView || name.contains("Background") || name.contains("Backdrop") else { return false }
        func holdsItems(_ v: NSView) -> Bool {
            v.subviews.contains { String(describing: type(of: $0)).contains("Toolbar") || holdsItems($0) }
        }
        return !holdsItems(view)
    }
}

/// Whether the main window is in full screen, from when it starts to go in until it starts to come out
/// (FullScreenToolbar): panels stay under the toolbar there (BoardSplitView).
@MainActor @Observable
final class FullScreenState {
    static let shared = FullScreenState()
    var on = false
}

/// The window's header over a column, as something to drag the window by: with the title gone from the
/// header (several panels up in it) its empty room is the column's, which doesn't move the window. The
/// header's buttons are over this, so they still take their clicks.
private struct HeaderDrag: View {
    var body: some View {
        GeometryReader { g in
            Color.clear
                .frame(height: g.safeAreaInsets.top)
                .contentShape(Rectangle())
                .gesture(WindowDragGesture())
                .allowsWindowActivationEvents(true)
                .offset(y: -g.safeAreaInsets.top)
        }
        .accessibilityHidden(true)
    }
}

struct RouteView: View {
    @Environment(AppModel.self) private var model
    @Environment(Navigator.self) private var nav
    let route: Route

    var body: some View {
        // a page pushed in a column covers the column's sky with the window's own grey, which showed in
        // full screen with the top bar over it (James, 1018 [3722]): each page draws its own
        page
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .paneBackdrop(.sky)
            // Back at the page's own column, first: SwiftUI's sat over the middle column's list, beside its title
            .navigationBarBackButtonHidden(true)
            .toolbar {
                ToolbarItem {
                    Button { if !nav.detailPath.isEmpty { nav.detailPath.removeLast() } } label: { Label("Back", systemImage: "chevron.left") }
                        .help("Back")          // no ⌘[ of its own: that's Previous Panel (keys.toml)
                }
            }
    }

    @ViewBuilder private var page: some View {
        switch route {
        case .asset(let id, let seek, let version, let thread):
            if let thread {
                AssetPager(threadId: thread, assetId: id, version: version, seek: seek,
                           known: model.threadMedia[thread] ?? [])
            } else {
                AssetDetailView(assetId: id, initialSeek: seek, initialVersion: version)
            }
        case .message(let id): MessageAttachmentsView(messageId: id)
        case .thread(let id, let focus): ThreadView(threadId: id, focus: focus)
        case .profile(let handle): ProfileView(handle: handle)
        case .doc(let url): DocPageView(url: url)
        case .project(let key): ProjectScreen(key: key, open: { nav.detailPath.append(.item($0)) })
        case .roadmap: ProjectBoardView(roadmap: { nav.detailPath.append(.item($0)) })
        case .item(let id): ProjectItemView(id: id)
        case .channel, .folder, .requests, .myWork: Color.clear      // not pushed here: the sky alone
        }
    }
}

/// A terminal that's open with its pane hidden (or a project's board has the window): its live banner, at the top of
/// the column it's for, which makes room for it. Over the whole split view, where it was, the columns (each hosted on
/// its own) never took its inset, so it sat across the list and the thread, over the thread's title.
struct TerminalBannerInset: ViewModifier {
    let always: Bool
    let inPanel: Bool

    func body(content: Content) -> some View {
        // above the column's content in its own place, not as a safe-area inset (the thread's title bar kept its place
        // under that, and the banner sat on it)
        VStack(spacing: 0) {
            MacTerminalBanner(always: always, inPanel: inPanel)
            content
        }
    }
}

/// The right column's own part of the toolbar, with nothing in it. With no item of its own there (no thread open,
/// or panels), macOS 26 ran the middle column's part to the window's edge, so the list's New Thread and Mark All Read
/// (and Telemetry's Add Panel) jumped from over the list to the far right each time a thread closed.
struct DetailToolbarSection: ViewModifier {
    func body(content: Content) -> some View {
        if #available(macOS 26.0, *) {
            content.toolbar { ToolbarSpacer(.flexible) }
        } else {
            content
        }
    }
}

// MARK: - sidebar

struct Sidebar: View {
    @Environment(AppModel.self) private var model
    @Environment(Navigator.self) private var nav
    @Environment(\.appearsActive) private var inFront
    @FocusState private var focused: Bool
    /// New (+) over the sidebar, while it shows: folded away, its item went into the toolbar's overflow, a lone »
    /// at the window's right edge (⌘N, ⌥⌘N and ⇧⌘N, and the list's own New Thread, stay)
    var showsNew = true

    private var channels: [Channel] { model.channels.filter { !$0.isDM } }
    private var dms: [Channel] { model.channels.filter(\.isDM) }

    /// what it lists, top to bottom
    private var items: [SidebarItem] {
        var out: [SidebarItem] = [.today, .needsYou, .inbox, .usage, .machines]
        if !model.projects.projects.isEmpty { out += [.roadmap] + model.projects.projects.map { .project($0.ref ?? $0.id) } }
        return out + (channels + dms).map { .channel($0.id) }
    }

    var body: some View {
        @Bindable var nav = nav
        List(selection: $nav.sidebar) {
            Label("Today", systemImage: "sun.horizon")
                .themedRow(SidebarItem.today, selection: nav.sidebar)
            HStack {                              // red: it's waiting on you
                Label("Needs you", systemImage: "hand.point.up.left")
                Spacer(minLength: 4)
                if model.needsYou > 0 { CountBadge(text: "\(model.needsYou)", tone: Tone.needsYou, label: "\(model.needsYou) waiting on you") }
            }
            .themedRow(SidebarItem.needsYou, selection: nav.sidebar)
            HStack {
                Label("Inbox", systemImage: "tray")
                Spacer(minLength: 4)
                if model.inboxUnread > 0 { CountBadge(text: "\(model.inboxUnread)") }
            }
            .themedRow(SidebarItem.inbox, selection: nav.sidebar)
            Label("Telemetry", systemImage: "chart.bar.xaxis")
                .themedRow(SidebarItem.usage, selection: nav.sidebar)
            HStack {                              // red while something's wrong with a machine
                Label("Machines", systemImage: "desktopcomputer")
                Spacer(minLength: 4)
                if model.machinesBadge > 0 {
                    CountBadge(text: "\(model.machinesBadge)", tone: Tone.needsYou,
                               label: "\(model.machinesBadge) problem\(model.machinesBadge == 1 ? "" : "s")")
                }
            }
            .themedRow(SidebarItem.machines, selection: nav.sidebar)
            if !model.projects.projects.isEmpty {
                Section("Projects") {
                    Label("Roadmap", systemImage: "chart.bar.doc.horizontal")     // every project's plan (MB-81)
                        .themedRow(SidebarItem.roadmap, selection: nav.sidebar)
                    ForEach(model.projects.projects, id: \.id) { p in
                        Label { Text(p.title) } icon: { ProjectKey(key: p.ref ?? "?", size: 18) }
                            .themedRow(SidebarItem.project(p.ref ?? p.id), selection: nav.sidebar)
                    }
                }
            }
            Section("Channels") {
                if channels.isEmpty, let error = model.boardError {     // a row here: over the list, it hid Inbox and the rest
                    LoadFailedRow(failure: error) { await model.refreshBoard() }
                }
                ForEach(channels) { c in
                    SidebarChannelRow(channel: c).themedRow(SidebarItem.channel(c.id), selection: nav.sidebar)
                }
            }
            Section("Direct messages") {
                ForEach(dms) { c in
                    SidebarChannelRow(channel: c).themedRow(SidebarItem.channel(c.id), selection: nav.sidebar)
                }
            }
        }
        .listStyle(.sidebar)
        .inFrontLook(inFront)
        .focused($focused)
        .environment(\.listHasKeys, focused)
        .onChange(of: nav.sidebarFocus, initial: true) { _, now in   // ⌥⌘1: ↑↓ open what they move to
            guard now else { return }
            nav.sidebarFocus = false
            focused = true
        }
        .onChange(of: focused) { _, now in nav.keys(in: .sidebar, now) }
        .onKeyPress(phases: [.down, .repeat]) { sidebarKey($0) }
        .onChange(of: nav.sidebar) { _, _ in nav.search = "" }
        .task {
            guard let api = model.api, let ws = try? await model.workspaceID(BoardV1(api)) else { return }
            await model.projects.loadProjects(api, ws: ws)
        }
        .safeAreaInset(edge: .bottom) { MacStatusFooter().inFrontLook(inFront, backdrop: false) }
        .toolbar {
            if showsNew { ToolbarItem {
                Menu {
                    Button("New Thread") { NotificationCenter.default.post(name: .newThread, object: nil) }
                    Button("New Channel…") { NotificationCenter.default.post(name: .newChannel, object: nil) }
                    Button("New Direct Message…") { NotificationCenter.default.post(name: .newDM, object: nil) }
                } label: { Label("New", systemImage: "plus") }      // the pen is New Thread's (MB-195)
                .tint(.primary)                       // as the other toolbar buttons, not the theme's accent
                .help("New thread, channel or direct message")
            } }
        }
    }
}

extension Sidebar {
    /// Its own keys while it has the focus (keys.toml's sidebar.*, yours over them): J/K and gg/G select,
    /// which opens; L, → or Return goes on to the list (focus.threads), where there is one; / searches.
    /// ↑↓ stay the list's own. Held down, only J/K go on.
    private func sidebarKey(_ press: KeyPress) -> KeyPress.Result {
        let outcome = Keys.shared.pressed(in: "sidebar")
        guard case .act(let id) = outcome else {
            guard case .pass = outcome, press.key == .return, press.phase == .down else { return outcome.unacted }
            open()
            return .handled
        }
        if press.phase == .repeat, id != "sidebar.next", id != "sidebar.previous" { return .handled }
        let here = items.firstIndex { $0 == nav.sidebar }
        switch id {
        case "sidebar.next": pick(.next, from: here)
        case "sidebar.previous": pick(.previous, from: here)
        case "sidebar.first": pick(.first, from: here)
        case "sidebar.last": pick(.last, from: here)
        case "sidebar.open": open()
        case "sidebar.search": NotificationCenter.default.post(name: .focusSearch, object: nil)
        default: return .ignored
        }
        return .handled
    }

    private func pick(_ m: ListKeys.Move, from here: Int?) {
        if let i = m.index(from: here, count: items.count) { nav.sidebar = items[i] }
    }

    private func open() { NotificationCenter.default.post(name: .keyAction, object: "focus.threads") }
}

struct SidebarChannelRow: View {
    @Environment(AppModel.self) private var model
    let channel: Channel

    var body: some View {
        HStack(spacing: 8) {
            if channel.isDM {
                let other = channel.members?.first { $0.id != model.me?.id } ?? channel.members?.first
                Avatar(member: other, size: 18)
            } else {
                Image(systemName: "number").foregroundStyle(.secondary).frame(width: 18)
            }
            Text(channel.isDM ? channel.title : (channel.name ?? channel.title))
                .fontWeight(channel.unread > 0 ? .semibold : .regular)
                .lineLimit(1)
            Spacer(minLength: 4)
            CountBadge(unread: channel.unread, mentions: channel.mentions)
        }
        .help(channel.topic ?? channel.title)
    }
}

/// Whether the Mac agent (proxies, Resolve, waking agents) is online, and live updates.
struct MacStatusFooter: View {
    @Environment(AppModel.self) private var model

    var body: some View {
        HStack(spacing: 6) {
            StatusDot(online: model.macOnline)
            Text(model.macOnline ? "Mac online" : "Mac offline").font(.caption).foregroundStyle(.secondary)
            Spacer()
            if !model.liveUpdates {
                Image(systemName: "bolt.slash").font(.caption).foregroundStyle(.secondary)
                    .help("Live updates unavailable: refreshing every few seconds")
            }
            if let me = model.me {
                Avatar(member: me, size: 18).help("Signed in as \(me.name) (@\(me.handle))")
            }
        }
        .padding(.horizontal, 12).padding(.vertical, 8)
        // the channels scrolled under it showed through (James, 1018 [9170]): the foot of the sky, as under a thread
        .skyEdgeBackground(top: false)
        .overlay(alignment: .top) { Divider() }
    }
}

/// The sidebar folds away when the main window gets narrow, so the thread keeps its room (Mail
/// does the same), and comes back once there's space again. Only a fold it made itself comes
/// back: if you hid the sidebar, it stays hidden; if you open it while narrow, it stays open.
struct SidebarFold: Equatable {
    /// the sidebar (220) and the list (320) leave the thread under about 560 pt; the split view
    /// takes width from the thread before the list, so the sidebar goes first
    static let foldBelow: CGFloat = 1100
    static let unfoldFrom: CGFloat = 1160
    /// folded by this, not by you
    var folded = false
    var lastWidth: CGFloat?

    /// The window is `width` wide now: fold the sidebar (false), bring it back (true), or leave it (nil).
    mutating func resized(to width: CGFloat, showing: Bool) -> Bool? {
        defer { lastWidth = width }
        let narrowed = width < Self.foldBelow && (lastWidth.map { $0 >= Self.foldBelow } ?? true)
        if narrowed && showing {
            folded = true
            return false
        }
        if folded && width >= Self.unfoldFrom {
            folded = false
            return true
        }
        return nil
    }
}
