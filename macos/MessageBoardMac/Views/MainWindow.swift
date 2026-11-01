import SwiftUI

/// The window. Its link action is set here, in a view that reads nothing observed, so it's made once and never again
/// (MB-713): set in the body below, it was a new closure at each of that body's evaluations, and SwiftUI can't tell
/// closures apart, so the thread and every post drew again each time (about ten times as a thread opened).
struct MainWindow: View {
    @Environment(AppModel.self) private var model
    @Environment(Navigator.self) private var nav
    @State private var opener = LinkOpener()

    var body: some View {
        opener.model = model
        opener.nav = nav
        return MainWindowContent().environment(\.openURL, opener.action)
    }
}

@MainActor private final class LinkOpener {
    var model: AppModel?
    var nav: Navigator?
    // links inside posts (messageboard://asset/…) open here rather than in another app
    private(set) lazy var action = OpenURLAction { [weak self] url in
        guard let self, let nav = self.nav, let model = self.model else { return .systemAction }
        return nav.handle(url, links: (model.config ?? AppConfig()).linksOpen) ? .handled : .systemAction
    }
}

private struct MainWindowContent: View {
    @Environment(AppModel.self) private var model
    @Environment(Navigator.self) private var nav
    @State private var pairing: PairingRequest?

    var body: some View {
        Group {
            if !model.keychainLoaded {
                KeychainWait()                            // the Keychain is read off the main thread first (MB-739)
            } else if model.isPaired {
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
        .onReceive(NotificationCenter.default.publisher(for: .openBoardLink)) { note in   // one a terminal printed (MB-660)
            if let url = note.object as? URL { _ = nav.handle(url, links: (model.config ?? AppConfig()).linksOpen) }
        }
        .onAppear {                                       // a terminal's link: that terminal, where this app has it
            nav.terminalLink = { [weak model, weak nav] id in if let model { nav?.show(terminal: id, in: model) } }
        }
        .sheet(item: $pairing) { request in ConfirmPairingView(request: request) }
        .turnsOnTheNode()                                 // the download's node, on at launch (ThisMacSection)
        .offersUpdates()                                  // a newer download build, once it's quiet (MB-548)
        .switchesWorkspaceFromLinks()                     // pointman://workspace/<name>, once signed in
        .sheet(item: Binding(get: { model.letInAsked }, set: { model.letInAsked = $0 })) {
            LetInSheet(id: $0.id).frame(minWidth: 420, minHeight: 260)
        }
        .sheet(item: Binding(get: { model.approvalAsked }, set: { model.approvalAsked = $0 })) { ApprovalSheet(asked: $0) }
        .modifier(ArchiveConfirm())                       // "Archive MB?", from a project's menus or ⇧⌘A (MB-537)
        .modifier(TaskCloseAsks())                        // Duplicate of…'s picker, "Delete MB-12?" (MB-576)
        .sheet(item: Binding(get: { RefSelection.shared.asked }, set: { RefSelection.shared.asked = $0 })) {
            SelectionRefPicker(entry: $0)                 // Open a Reference… on what has the keys, ⌥⌘L (MB-660)
        }
        .modifier(CallStartSheet())                       // Start a Call… from a thread row's menu (VOICE-16)
        .onChange(of: model.calls.failure) { _, failure in   // a call that didn't go through says so (VOICE-16)
            guard let failure else { return }
            withAnimation { model.notice = failure }
            model.calls.failure = nil                     // said: the same failure again says so again
        }
        .overlay(alignment: .top) {
            if let notice = model.notice {
                Text(notice).font(.callout.weight(.medium))
                    .lineLimit(3)                         // short words (LoadFailure), and never a wall of them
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
        threeColumns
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
        .modifier(SplitWatchers(columns: $columns, columnsBeforePage: $columnsBeforePage))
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
        .overlay(alignment: .bottom) { SplitToasts() }
        .machineKeyCheck(model)                     // MB-274: a machine key checked before sealing to it
        .task { await Notifier.requestPermission() }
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

    // the thread is what you're here for: as the window narrows the sidebar folds away first
    // (SidebarFold), the split view takes the rest from the thread, but never below 400 pt
    private var threeColumns: some View {
        @Bindable var nav = nav
        return NavigationSplitView(columnVisibility: $columns) {
            Sidebar(showsNew: columns == .all)
                .callBarFoot()                        // the call you're in, as you browse (VOICE-16, CallCard.swift)
                .navigationSplitViewColumnWidth(min: sidebarMin, ideal: 220 / unzoomed, max: 280 / unzoomed)
        } content: {
            Group {
                if !nav.search.trimmingCharacters(in: .whitespaces).isEmpty {
                    SearchResultsView(query: nav.search)
                } else {
                    // Today or a channel's threads: Inbox, Needs you, Machines, Telemetry, projects, the Roadmap, Pinned
                    // and Workflows open as panels (James, threads 5179 [12954], 2141 [15646], [16126]; FLOW-6)
                    switch nav.sidebar {
                    case .channel(let id): ThreadListView(channelId: id).id(id)
                    case .today, nil:
                        TodayView(open: { nav.open($0) }, go: { nav.openList($0 == .needsYou ? .needsYou : .machines) })
                    }
                }
            }
            // the whole column: at its own size (Telemetry while it loads), the sky behind it was a strip
            // between grey (MB-215), as the empty thread pane was (2805a88)
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .paneBackdrop()                           // MB-76: the theme's scene with Background on, else its sky
            .overlay { if panelsReachTop { HeaderDrag() } }   // the title's room over the list still moves the window
            // the call you're in, as a pill in the toolbar while ⌘B hides the sidebar and its foot (VOICE-16; loupe, 21420 [21512])
            .toolbar { if !sidebarShown, CallBar.showing(model) { ToolbarItem { CallBar(place: .pill) } } }
            .navigationSplitViewColumnWidth(min: 260, ideal: 320, max: 420)
        } detail: {
            NavigationStack(path: $nav.detailPath) {
                PanelsView()                          // the thread, or several panels (Tiles, 649 [4106])
                .modifier(DetailToolbarSection())
                .navigationDestination(for: Route.self) { route in RouteView(route: route) }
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
    /// sidebar or the list is beside them with the traffic lights and the window's buttons. Not in full screen: there the toolbar is a window of its own over the content,
    /// and the grey AppKit put behind it at times covered the panels' tops (James, 1018 [9764]).
    private var panelsReachTop: Bool {
        nav.panels.count > 1 && nav.detailPath.isEmpty && columns != .detailOnly && !FullScreenState.shared.on
    }

    /// Zoomed out, the sidebar keeps its width on the screen, at least its usual one: the toolbar's part over it,
    /// which doesn't zoom, has room for its buttons.
    private var unzoomed: CGFloat { min(zoom, 1) }
    private var sidebarMin: CGFloat { zoom < 1 ? 220 / zoom : 180 }

    /// whether the sidebar shows
    private var sidebarShown: Bool { columns == .all }

    /// the middle column is a channel's list of threads or search's results, which can take the keys
    private var middleList: Bool {
        guard nav.search.trimmingCharacters(in: .whitespaces).isEmpty else { return true }
        if case .channel? = nav.sidebar { return true }
        return false
    }

    /// The keys for the window's parts (MacActions posts them, keys.toml's): the sidebar shown or hidden,
    /// the focus in it or in the thread list, and the channel next to the open one. The next and previous
    /// thread are the list's (ListKeys).
    private func keyAction(_ id: String) {
        let snappy = Animation.snappy(duration: 0.25)
        switch id {
        case "view.sidebar":
            let show = !sidebarShown
            withAnimation(snappy) { columns = show ? .all : .doubleColumn }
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

    /// The channel below (1) or above (-1) the open one in the sidebar, channels in its order (your groups first)
    /// then direct messages; from anything else there, the first (or the last).
    private func stepChannel(_ by: Int) {
        let order = model.sidebarChannels + model.channels.filter(\.isDM)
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

/// What the split view follows that changes as threads open, in a modifier of its own (VEL-2): its reads are its own
/// body's, not BoardSplitView's. Read in BoardSplitView's body, each open (the thread, the page's state, an unread count,
/// the layout core sent back) evaluated that body again, and SwiftUI gave each of the split view's columns its root view
/// again, so the thread's pane measured all it shows anew, its rows too (render-bench: ~25 ms an open of a 60-post thread).
private struct SplitWatchers: ViewModifier {
    @Environment(AppModel.self) private var model
    @Environment(Navigator.self) private var nav
    @Binding var columns: NavigationSplitViewVisibility
    @Binding var columnsBeforePage: NavigationSplitViewVisibility?

    func body(content: Content) -> some View {
        content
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
            // what you're looking at goes to every pane, and with each open
            .onChange(of: nav.thread, initial: true) { _, thread in
                model.paneHubFor?.hub.context(PaneContext(thread: thread.map { "thr_\($0)" }))
            }
            .onChange(of: model.paneLayout) { _, l in if let l { nav.layoutSync(model).follow(l) } }
            .onChange(of: model.inboxUnread) { old, new in
                Notifier.badge(new)
                if new > old, let api = model.api {
                    let needs = Set((model.needsYouCache ?? []).map(\.id))
                    Task { await Notifier.check(api, openThread: nav.thread, needs: needs) }
                }
            }
            .onChange(of: model.needsRecords) { _, records in Task { await Notifier.records(records) } }
    }
}

/// The undo toasts at the foot of the window, a view of their own for the same reason as SplitWatchers.
private struct SplitToasts: View {
    @Environment(AppModel.self) private var model
    @Environment(Navigator.self) private var nav

    var body: some View {
        VStack(spacing: 0) {
            NeedsUndoToast()                                     // "Dismissed · Undo" (MB-616)
            PinsUndoToast()                                      // "Pinned · Undo" (MB-624)
            ArrangedToast(sync: nav.layoutSync(model))
        }
        .animation(.smooth, value: nav.layoutSync(model).arranged?.by)
        .animation(.smooth, value: model.needsPending)
        .animation(.smooth, value: model.pins.undo)
    }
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
        case .side(let thread, let root): SideThreadView(thread: thread, root: root)
        case .profile(let handle): ProfileView(handle: handle)
        case .doc(let url): DocPageView(url: url)
        case .item(let id): ProjectItemView(id: id)
        case .channel, .project, .roadmap, .folder, .requests, .myWork, .machine, .workflow, .run, .ext, .pane, .call, .job, .approval,
             .needs, .terminal, .secret:
            Color.clear   // not pushed here (boards and lists are panels; the rest opens where it lives): the sky alone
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
    @Environment(AppModel.self) var model
    @Environment(Navigator.self) var nav
    @Environment(\.appearsActive) private var inFront
    @Environment(\.openURL) var openURL
    @FocusState private var focused: Bool
    /// New (+) over the sidebar, while it shows: folded away, its item went into the toolbar's overflow, a lone »
    /// at the window's right edge (⌘N, ⌥⌘N and ⇧⌘N, and the list's own New Thread, stay)
    var showsNew = true
    /// the heading the keys are on, when they're on one (SidebarArrange): what's open stays open
    @State var heading: SidebarHeading?
    /// the panel's row the keys are on (Needs you, Extensions…): J and K move onto it, L, Return or a click opens it
    @State var pointed: SidebarPanel?
    /// a group's or a channel's name being typed in place
    @State var renaming: SidebarRename?
    /// the channel Delete asks about
    @State var deleting: Channel?
    /// the channel Move to Group's picker is for
    @State var moving: Channel?
    @State var undo: SidebarUndo?
    /// the row a dragged channel is over
    @State var dropTarget: SidebarRow?
    /// Projects' Archived unfolded (MB-537): folded each time the app starts
    @State var archivedOpen = false

    var channels: [Channel] { model.channels.filter { !$0.isDM } }
    var dms: [Channel] { model.channels.filter(\.isDM) }

    var body: some View {
        List(selection: selection) {
            ForEach(layout.shown, id: \.self) { part($0) }      // app.sidebar.items, in your order
        }
        .listStyle(.sidebar)
        .refTargets(sidebarRefs.title, sidebarRefs.targets)         // what the row the keys are on names, for ⌥⌘L (MB-660)
        .environment(\.refScope, .sidebar)
        .animation(.snappy(duration: 0.2), value: model.sidebarLayout)    // a fold, a group, a move
        .inFrontLook(inFront)
        .focused($focused)
        .environment(\.listHasKeys, focused)
        .onChange(of: nav.sidebarFocus, initial: true) { _, now in   // ⌥⌘1: ↑↓ open what they move to
            guard now else { return }
            nav.sidebarFocus = false
            focused = true
        }
        .onChange(of: focused) { _, now in nav.keys(in: .sidebar, now) }
        .onChange(of: pointed, initial: true) { _, now in nav.sidebarProject = now?.project }   // the archive key's board
        .onChange(of: rows) { _, now in                       // the row the keys were on went (a board archived, restored)
            if let p = pointed, !now.contains(.panel(p)) { pointed = nil }
            if let h = heading, !now.contains(.heading(h)) { heading = nil }
        }
        .onKeyPress(phases: [.down, .repeat]) { sidebarKey($0) }
        .onChange(of: nav.sidebar) { _, _ in
            nav.search = ""
            heading = nil
            pointed = nil
        }
        .onChange(of: channels.map(\.id)) { was, now in             // the one open deleted (here, or by someone else)
            if case .channel(let id)? = nav.sidebar, was.contains(id), !now.contains(id) { nav.sidebar = .today }
        }
        .task {
            guard let api = model.api, let ws = try? await model.workspaceID(BoardV1(api)) else { return }
            await model.projects.loadProjects(api, ws: ws)
        }
        .safeAreaInset(edge: .bottom) {
            VStack(spacing: 0) {
                if let undo {
                    SidebarUndoNotice(undo: undo, run: { runUndo() }, close: { if self.undo?.id == undo.id { self.undo = nil } })
                }
                MacStatusFooter().inFrontLook(inFront, backdrop: false)
            }
            .animation(.snappy(duration: 0.2), value: undo?.id)
        }
        .alert(deleting.map { "Delete #\($0.name ?? $0.title)?" } ?? "", isPresented: Binding(get: { deleting != nil }, set: { if !$0 { deleting = nil } }),
               presenting: deleting) { c in
            Button("Delete", role: .destructive) { deleteChannel(c) }.keyboardShortcut(.defaultAction)
            Button("Cancel", role: .cancel) {}
        } message: { c in
            Text("It hides #\(c.name ?? c.title) and all its threads for everyone, from every list, the inbox and search. Core keeps them: Undo, or an admin, brings them back.")
        }
        .sheet(item: $moving) { c in
            MoveToGroupSheet(channel: c, layout: layout, move: { moveChannel(c.id, to: $0) }, newGroup: { newGroup(with: c.id) })
        }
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

    /// What the row the keys are on names, for Open a Reference… (⌥⌘L, MB-660): a channel and what its topic links, a
    /// direct message's people, a project's board, the machines with something wrong; and always you and this Mac, as
    /// the foot of the sidebar shows them.
    private var sidebarRefs: (title: String, targets: [RefTarget]) {
        var title = "The sidebar"
        var targets: [RefTarget] = []
        switch cursor {
        case .panel(.project(let key))?, .panel(.archived(let key))?:
            let name = model.connectedProjects.shown(key)?.name ?? key
            title = name
            targets.append(RefTarget(name, Ref.project(key), symbol: "folder"))
        case .panel(.list(.machines))?:
            title = "Machines"
            for name in Set(model.machineProblems.compactMap(\.machine)).sorted() {
                targets.append(RefTarget(model.look(machine: name), Ref.machine(name)))
            }
        case .item(.channel(let id))?:
            if let c = model.channels.first(where: { $0.id == id }) {
                title = c.isDM ? c.title : "#" + (c.name ?? c.title)
                targets.append(.channel(c.id, name: title))
                if c.isDM {
                    for m in c.members ?? [] where m.id != model.me?.id { targets.append(.member(m.handle, name: m.name)) }
                }
                if let topic = c.topic { targets += RefTargets.links(inPost: topic) }
            }
        default:
            break
        }
        if let me = model.me { targets.append(.member(me.handle, name: "You (@\(me.handle))")) }
        if let mac = MacStatusFooter.machine { targets.append(RefTarget(model.look(machine: mac), Ref.machine(mac))) }
        return (title, targets)
    }

    /// A panel's row (Needs you, Extensions…): a click anywhere on it opens its panel (RowClick: the list never has the
    /// click). The list's selection opened it only when it changed during the click's mouse-down, and SwiftUI can change it
    /// after, so a click only pointed at it (James, 649 [13580]); the keys still only point at it (`selection`, `pick`).
    private func panelRow(_ p: SidebarPanel, @ViewBuilder _ label: () -> some View) -> some View {
        HStack { label() }
            .frame(maxWidth: .infinity, alignment: .leading)
            .themedRow(SidebarRow.panel(p), selection: cursor, click: { openPanel(p) })
    }

    /// One of the sidebar's items (app.sidebar.items; James, thread 9921 [12920]): a row, or Projects and Board, a
    /// heading with what's under it. `rows` lists the same, for the keys.
    @ViewBuilder private func part(_ item: SidebarLayout.Item) -> some View {
        switch item {
        case .today:
            HStack {                                  // red while its Waiting on you has something (MB-575)
                Label("Today", systemImage: "sun.horizon")
                Spacer(minLength: 4)
                if model.todayWaiting > 0 { CountBadge(text: "\(model.todayWaiting)", tone: Tone.needsYou, label: "\(model.todayWaiting) waiting on you") }
            }
            .themedRow(SidebarRow.item(.today), selection: cursor)
        case .workflows:                              // its list and editor in a panel (FLOW-6)
            panelRow(.list(.workflows)) { Label(PanelList.workflows.title, systemImage: PanelList.workflows.symbol) }
        case .needsYou:
            panelRow(.list(.needsYou)) {          // red: it's waiting on you
                Label(PanelList.needsYou.title, systemImage: PanelList.needsYou.symbol)
                Spacer(minLength: 4)
                if model.needsYou > 0 { CountBadge(text: "\(model.needsYou)", tone: Tone.needsYou, label: "\(model.needsYou) waiting on you") }
            }
        case .inbox:
            panelRow(.list(.inbox)) {
                Label(PanelList.inbox.title, systemImage: PanelList.inbox.symbol)
                Spacer(minLength: 4)
                if model.inboxUnread > 0 { CountBadge(text: "\(model.inboxUnread)") }
            }
        case .extensions:
            panelRow(.extensions) { Label(PanelKind.extensions.title, systemImage: PanelKind.extensions.symbol) }
        case .usage:
            panelRow(.list(.usage)) { Label(PanelList.usage.title, systemImage: PanelList.usage.symbol) }
        case .pinned:                                 // your pinned posts and side threads (MB-624)
            panelRow(.list(.pinned)) { Label(PanelList.pinned.title, systemImage: PanelList.pinned.symbol) }
        case .machines:
            panelRow(.list(.machines)) {          // red while something's wrong with a machine
                Label(PanelList.machines.title, systemImage: PanelList.machines.symbol)
                Spacer(minLength: 4)
                if model.machinesBadge > 0 {
                    CountBadge(text: "\(model.machinesBadge)", tone: Tone.needsYou,
                               label: "\(model.machinesBadge) problem\(model.machinesBadge == 1 ? "" : "s")")
                }
            }
        case .projects:
            if hasProjects {
                headingRow(.projects, "Projects")
                if showsRoadmap {                     // every project's plan (MB-81), in a panel (2141 [16126])
                    panelRow(.roadmap) { Label("Roadmap", systemImage: "chart.bar.doc.horizontal") }
                }
                ForEach(shownProjects, id: \.id) { p in        // each opens its board in a panel (2141 [15646])
                    let key = p.ref ?? p.id
                    panelRow(.project(key)) { Label { Text(p.title) } icon: { ProjectKey(key: p.ref ?? "?", size: 18) } }
                        .contextMenu {
                            Button("Open") { openPanel(.project(key)) }
                            Divider()
                            Button("Archive Project…") { model.askArchive(key) }.disabled(!model.canArchive(key))
                        }
                }
                if !archivedProjects.isEmpty {        // the archived boards, folded (MB-537)
                    headingRow(.archived, "Archived", count: archivedProjects.count)
                    ForEach(shownArchived) { p in archivedRow(p) }
                }
            }
        case .board:
            // what was Channels: your groups, the channels, then direct messages, all folding with it
            headingRow(.board, "Board")
            if channels.isEmpty, let error = model.boardError {     // a row here: over the list, it hid Inbox and the rest
                LoadFailedRow(failure: error) { await model.refreshBoard() }
            }
            ForEach(channelBlocks) { block in
                if let g = block.group { headingRow(.group(g.name), g.name, channels: block.all) }
                ForEach(block.shown) { c in channelRow(c, inGroup: block.group != nil) }
            }
            if !shownDMs.isEmpty {
                if !layout.isFolded(.board) { SidebarSubheading(title: "Direct messages") }
                ForEach(shownDMs) { c in
                    SidebarChannelRow(channel: c).themedRow(SidebarRow.item(.channel(c.id)), selection: cursor)
                        .channelReadMenu(c)                               // while it has something unread (MB-623)
                }
            }
        }
    }

    /// An archived board (MB-537): when it went, quietly; Return or a click opens it read-only with Restore, the archive
    /// key (⇧⌘A) or its menu restores it.
    private func archivedRow(_ p: ConnectedProject) -> some View {
        panelRow(.archived(p.key)) {
            Label { Text(p.name).foregroundStyle(.secondary).lineLimit(1) } icon: { ProjectKey(key: p.key, size: 18).opacity(0.7) }
            Spacer(minLength: 4)
            Text(ProjectArchive.archived(p).replacingOccurrences(of: "Archived ", with: ""))
                .font(.caption).foregroundStyle(.tertiary).lineLimit(1)
        }
        .padding(.leading, 14)
        .help("\(ProjectArchive.archived(p)). \(Keys.shared.hint("Restore", "project.archive"))")
        .accessibilityLabel("\(p.name), \(ProjectArchive.archived(p))")
        .contextMenu {
            Button("Open") { openPanel(.archived(p.key)) }
            Divider()
            Button("Restore Project") { Task { await model.restoreProject(p.key) } }.disabled(!model.canRestore(p.key))
        }
    }

    /// A section's or group's heading: a row the keys select, F or a click folds it, and a channel dropped on a group's
    /// goes into it (on Board's, out of every group).
    @ViewBuilder private func headingRow(_ h: SidebarHeading, _ title: String, channels: [Channel] = [], count: Int? = nil) -> some View {
        let row = SidebarRow.heading(h)
        Group {
            if case .group(let name) = h, case .group(name)? = renaming?.target {
                SidebarRenameField(text: Binding(get: { renaming?.text ?? "" }, set: { renaming?.text = $0 }),
                                   keep: { keepRename() }, cancel: { cancelRename() })
            } else {
                SidebarHeadingRow(title: title, folded: isFolded(h), group: h.section == nil, channels: channels,
                                  symbol: h == .archived ? "archivebox" : nil, count: count, dropping: dropTarget == row) {
                    heading = h
                    toggle(h)
                }
            }
        }
        .themedRow(row, selection: cursor)
        .contextMenu { headingMenu(h) }
        .dropDestination(for: URL.self) { urls, _ in drop(urls, on: row) } isTargeted: { target(row, $0) }
    }

    @ViewBuilder private func headingMenu(_ h: SidebarHeading) -> some View {
        Button(isFolded(h) ? "Unfold" : "Fold") { heading = h; toggle(h) }
        if case .group(let name) = h {
            Button("Rename Group") { heading = h; startRename() }
            Button("Move Up") { heading = h; moveKey(-1) }
            Button("Move Down") { heading = h; moveKey(1) }
            Divider()
            Button("Delete Group") { deleteGroup(name) }
        }
        if h != .projects && h != .archived {
            Divider()
            Button("New Group") { newGroup() }
        }
    }

    /// A channel (not a DM): it opens when selected, its menu renames, deletes and moves it, and it drags into a group
    /// or along one, as its link.
    @ViewBuilder private func channelRow(_ c: Channel, inGroup: Bool) -> some View {
        let row = SidebarRow.item(.channel(c.id))
        Group {
            if case .channel(c.id)? = renaming?.target {
                HStack(spacing: 8) {
                    Image(systemName: "number").foregroundStyle(.secondary).frame(width: 18)
                    SidebarRenameField(text: Binding(get: { renaming?.text ?? "" }, set: { renaming?.text = $0 }),
                                       keep: { keepRename() }, cancel: { cancelRename() })
                }
            } else {
                SidebarChannelRow(channel: c)
            }
        }
        .padding(.leading, inGroup ? 14 : 0)
        .overlay(alignment: .top) {
            if dropTarget == row { Rectangle().fill(Tone.new).frame(height: 2).offset(y: -3) }   // it goes before this one
        }
        .themedRow(row, selection: cursor)
        .draggable(URL(string: "pointman://channel/\(c.id)")!)
        .dropDestination(for: URL.self) { urls, _ in drop(urls, on: row) } isTargeted: { target(row, $0) }
        .contextMenu {
            if c.unread > 0 || c.mentions > 0 {               // MB-623
                ChannelReadItem(channel: c)
                Divider()
            }
            Button("Rename Channel…") { heading = nil; nav.sidebar = .channel(c.id); startRename() }
            Button("Delete Channel…") { deleting = c }
            Divider()
            Menu("Move to Group") {
                ForEach(layout.groups, id: \.name) { g in
                    Button(g.name) { moveChannel(c.id, to: g.name) }.disabled(layout.group(of: c.id) == g.name)
                }
                if layout.group(of: c.id) != nil {
                    Divider()
                    Button("No Group") { moveChannel(c.id, to: nil) }
                }
                Divider()
                Button("New Group") { newGroup(with: c.id) }
            }
            Button("Move Up") { heading = nil; nav.sidebar = .channel(c.id); moveKey(-1) }
            Button("Move Down") { heading = nil; nav.sidebar = .channel(c.id); moveKey(1) }
        }
    }

    private func target(_ row: SidebarRow, _ over: Bool) {
        if over { dropTarget = row } else if dropTarget == row { dropTarget = nil }
    }

    func runUndo() {
        guard let u = undo else { return }
        undo = nil
        Task { await u.run() }
    }
}

extension Sidebar {
    /// Its own keys while it has the focus (keys.toml's sidebar.*, yours over them): J/K and gg/G select, which opens
    /// (a heading only takes the keys); L, → or Return goes on to the list (focus.threads), where there is one, and on a
    /// heading folds or unfolds it; / searches. F folds, N makes a group, R renames, DD deletes, ⇧J ⇧K move, M moves to
    /// a group, U undoes a delete. ↑↓ stay the list's own. Held down, only J/K and ⇧J ⇧K go on.
    private func sidebarKey(_ press: KeyPress) -> KeyPress.Result {
        guard renaming == nil else { return .ignored }              // the name's field has the keys
        let outcome = Keys.shared.pressed(in: "sidebar")
        guard case .act(let id) = outcome else {
            guard case .pass = outcome, press.key == .return, press.phase == .down else { return outcome.unacted }
            if let heading { toggle(heading) } else if let pointed { openPanel(pointed) } else { open() }
            return .handled
        }
        let held = ["sidebar.next", "sidebar.previous", "sidebar.move_up", "sidebar.move_down"]
        if press.phase == .repeat, !held.contains(id) { return .handled }
        let rows = self.rows
        let here = rows.firstIndex { $0 == cursor }
        switch id {
        case "sidebar.next": pick(.next, from: here, in: rows)
        case "sidebar.previous": pick(.previous, from: here, in: rows)
        case "sidebar.first": pick(.first, from: here, in: rows)
        case "sidebar.last": pick(.last, from: here, in: rows)
        case "sidebar.open":
            if let heading { if isFolded(heading) { toggle(heading) } } else if let pointed { openPanel(pointed) } else { open() }
        case "sidebar.search": NotificationCenter.default.post(name: .focusSearch, object: nil)
        case "sidebar.mention": mentionKey()
        case "sidebar.fold": foldKey()
        case "sidebar.new_group": newGroup(with: selectedChannel?.id)
        case "sidebar.rename": startRename()
        case "sidebar.delete": deleteKey()
        case "sidebar.move_up": moveKey(-1)
        case "sidebar.move_down": moveKey(1)
        case "sidebar.move_to": moving = selectedChannel
        case "sidebar.undo": runUndo()
        default: return .ignored
        }
        return .handled
    }

    /// J, K, gg, G: onto a row. One that opens in the middle column opens; a panel's (Needs you, Extensions) only takes
    /// the keys, so moving past it opens nothing, and L or Return opens it.
    private func pick(_ m: ListKeys.Move, from here: Int?, in rows: [SidebarRow]) {
        guard let i = m.index(from: here, count: rows.count) else { return }
        if case .panel(let p) = rows[i] {
            heading = nil
            pointed = p
        } else {
            selection.wrappedValue = rows[i]
        }
    }

    private func open() { NotificationCenter.default.post(name: .keyAction, object: "focus.threads") }

    /// @ on a channel's row: its next mention of you that you haven't seen, as its @N opens it (MB-610).
    private func mentionKey() {
        guard heading == nil, pointed == nil, case .channel(let id)? = nav.sidebar else { return }
        Task { if let url = await model.nextMention(in: id) { openURL(url) } }
    }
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
                .foregroundStyle(channel.unread > 0 ? .primary : .secondary)   // quiet while nothing's new (MB-715)
                .lineLimit(1)
            Spacer(minLength: 4)
            ChannelBadge(channel: channel)    // its @N opens the mentions (MB-610)
        }
        .help(channel.topic ?? channel.title)
    }
}

/// Whether the Mac agent (proxies, Resolve, waking agents) is online, and live updates.
struct MacStatusFooter: View {
    @Environment(AppModel.self) private var model

    /// this Mac's name among your machines, once its node is set up (agent.toml's), read once
    static let machine: String? = ThisMacNode.machineHere()

    private var status: some View {
        HStack(spacing: 6) {
            StatusDot(online: model.macOnline)
            Text(model.macOnline ? "Mac online" : "Mac offline").font(.caption).foregroundStyle(.secondary)
        }
    }

    var body: some View {
        HStack(spacing: 6) {
            // this Mac among your machines, and you: each opens (MB-660), as everything that names one does
            if let mac = Self.machine {
                RefLink(Ref.machine(mac)) { status }.help("\(mac) in Machines")
            } else {
                status
            }
            Spacer()
            if !model.liveUpdates {
                Image(systemName: "bolt.slash").font(.caption).foregroundStyle(.secondary)
                    .help("Live updates unavailable: refreshing every few seconds")
            }
            if let me = model.me {
                RefLink(Ref.member(me.handle)) { Avatar(member: me, size: 18) }
                    .help("Signed in as \(me.name) (@\(me.handle)): your profile")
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
