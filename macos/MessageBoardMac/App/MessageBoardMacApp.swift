import AppKit
import SwiftUI
import UserNotifications

@main
struct MessageBoardMacApp: App {
    /// first, before anything here reads a setting: the ones the App Sandbox's container kept, carried over once
    private let carried = LeftTheSandbox.carryOver()
    @NSApplicationDelegateAdaptor(AppDelegate.self) private var delegate
    @State private var model = AppModel()
    @State private var nav = Navigator()

    init() {
        Perf.start("launch")                          // until the first screen has content (MB-199)
        Requests.shared.clicked("launch", for: 15)    // each launch request, with core's time (thread 2800 [5063])
        if NSClassFromString("XCTestCase") == nil { MainStalls.start() }   // the main thread held up, in the log (STALL)
        UploadScratch.sweep()                         // exports an app that quit mid-upload left (MB-888)
    }

    var body: some Scene {
        Window("Pointman", id: "main") {
            // at this Mac's zoom (View › Zoom In; AppZoom), the toolbar as it is
            Zoomed(minSize: CGSize(width: 900, height: 560)) {
                MainWindow()
                    .environment(model)
                    .environment(nav)
                    .lookScheme()
            }
            .lookScheme()                                 // the window's own light or dark, around the zoomed content
            .onAppear {
                delegate.model = model
                delegate.nav = nav
                nav.placeOf = { [weak model] in await model?.place(of: $0, thread: $1) }   // a link to a post finds where it is
                nav.workspaceLink = { [weak model] in model?.openWorkspace($0) }   // a workspace's signs in to it
                nav.engagements = model.engagements
                nav.model = model                                          // a run's, a call's… link finds where it lives
                attachToNode(model)
            }
        }
        .defaultSize(width: 1280, height: 820)
        // the Mac's tests run inside this app: its window stays shut there, as it opened on James's screen for
        // each run (and signed in, before PairedBoard.usable); the tests make the windows they need
        .defaultLaunchBehavior(NSClassFromString("XCTestCase") == nil ? .automatic : .suppressed)
        .commands {
            BoardCommands(model: model, nav: nav)
            PanelCommands(model: model, nav: nav)
        }

        WindowGroup("File", id: "file", for: FileWindow.self) { $ref in
            if let ref {
                FileWindowView(ref: ref).environment(model).environment(nav).lookScheme()
            }
        }
        .defaultSize(width: 980, height: 760)

        WindowGroup("Chart", id: "chart", for: ChartWindowRef.self) { $ref in
            if let ref { ChartWindowView(ref: ref).environment(model).environment(nav).lookScheme() }
        }
        .defaultSize(width: 860, height: 720)

        Settings {
            SettingsView().environment(model).environment(nav).lookScheme()   // its links open in the main window (MB-660)
        }
    }
}

final class AppDelegate: NSObject, NSApplicationDelegate, UNUserNotificationCenterDelegate {
    weak var model: AppModel?
    weak var nav: Navigator?

    func applicationWillFinishLaunching(_ notification: Notification) {
        // the View menu's Toggle Full Screen is ours (BoardCommands): AppKit's own Enter Full Screen stays out of it
        UserDefaults.standard.register(defaults: ["NSFullScreenMenuItemEverywhere": false])
    }

    func applicationDidFinishLaunching(_ notification: Notification) {
        UNUserNotificationCenter.current().delegate = self
        WrappingFields.install()
        PostTextMenus.install()
        PanelKeys.install { [weak self] in self?.model } nav: { [weak self] in self?.nav }
        // this Mac controlled from another device: a banner with Stop while it is (EXT-60)
        ControlledHere.shared.machine = { ThisMacNode.machineHere() }
        ControlledBanner.shared.start { [weak self] in self?.model }
        #if DEBUG
        DebugSnapshot.install()
        #endif
        // This Mac's node back by itself after a new build or when launchd won't run it (MB-557): with no window and
        // signed out too, as when the node opens a new app it put in place
        if Self.looksAtTheNode { Task { await ThisMacNode.shared.heal() } }
        if NSClassFromString("XCTestCase") == nil { MacUpdater.shared.start() }   // updates from the download (MB-548)
    }

    func applicationWillTerminate(_ notification: Notification) {
        MacUpdater.shared.installAtQuit()                // a build that's ready, after Later, goes in now
    }

    func applicationDidBecomeActive(_ notification: Notification) {
        if Self.looksAtTheNode { Task { await ThisMacNode.shared.healIfDue() } }
    }

    /// a build that carries the node, and not the tests' host
    private static let looksAtTheNode = ThisMacNode.inThisBuild && NSClassFromString("XCTestCase") == nil

    func userNotificationCenter(_ center: UNUserNotificationCenter, willPresent notification: UNNotification) async
        -> UNNotificationPresentationOptions { [.banner, .sound] }

    func userNotificationCenter(_ center: UNUserNotificationCenter, didReceive response: UNNotificationResponse) async {
        let info = response.notification.request.content.userInfo
        // Mark Complete or Dismiss under its Options (MB-616): done here, without opening anything
        if let picked = NeedsBanner.act(action: response.actionIdentifier, info: info) {
            await MainActor.run { model?.needs(picked.0, picked.1, undo: false) }
            return
        }
        func int(_ key: String) -> Int? { (info[key] as? Int) ?? (info[key] as? NSNumber)?.intValue }
        let thread = int("thread_id"), message = int("message_id")
        let device = info["device"] as? String          // "Let James's iPad in?" (8284 [8608])
        let approval = info["approval"] as? String      // "mac-m4 asks to act as you" (thread 10562)
        let need = info["need"] as? String              // a Needs you record's (MB-547)
        await MainActor.run {
            NSApp.activate()
            if let device { model?.letInAsked = LetInAsked(id: device) }
            else if let approval { model?.approvalAsked = ApprovalAsked(id: approval) }
            else if let thread {
                model?.engagements.note(.thread(thread), .push)
                guard let message, let board = model, let navigator = nav else { nav?.open(.thread(thread)); return }
                Task { @MainActor in                         // a jump to its post, which may be in a side thread
                    if let jump = await board.place(of: message, thread: thread) { navigator.go(jump) }
                    else { navigator.open(.thread(thread)) }
                }
            } else if let need {                            // what it's about: its button's link, else it in Needs you (MB-660)
                let url = model?.needsRecords.first { $0.id == need }?.button?.url ?? Ref.needs(need)
                if nav?.handle(url, links: (model?.config ?? AppConfig()).linksOpen) != true { nav?.openList(.needsYou) }
            }
            else { nav?.openList(.inbox) }                  // its panel (James, thread 5179 [12954])
        }
    }
}

// MARK: - menus

/// The menus: each item an action of keys.toml's, its key yours (Keys.swift), done by MacActions.
struct BoardCommands: Commands {
    let model: AppModel
    let nav: Navigator

    var body: some Commands {
        let act = MacActions(model: model, nav: nav)
        CommandGroup(after: .appInfo) {
            item("Check for Updates…", "app.check_updates", act)
        }
        CommandGroup(replacing: .newItem) {
            item("New Thread", "new.thread", act)
            item("New Channel…", "new.channel", act)
            item("New Direct Message…", "new.dm", act)
            Divider()
            item("Choose Voice…", "profile.choose_voice", act)     // the shown agent's, as Finder's Get Info is here (VOICE-8)
        }
        CommandMenu("Thread") {
            item("Reply", "thread.reply", act)
            item("Attach Files…", "thread.attach", act)
            item("Select a Post", "thread.select_post", act)
            item("Edit Your Last Post…", "thread.edit_last", act)
            item("Jump to Latest", "thread.jump_latest", act)
            item("Go to the Side Thread's Post", "thread.side_root", act)
            Divider()
            item("Copy Link", "thread.copy_link", act)
            item("Rename Thread…", "thread.rename", act)
            item("Stop the Agent Working Here", "thread.stop_agent", act)
            item("Show or Hide Agents at Work", "thread.status", act)
            Divider()
            // Start a Call…, or Join the Call while the thread has one, or Leave the Call you're in: ⇧⌘H (VOICE-16)
            item(CallToggle.title(thread: nav.thread, calls: model.callPlace), "thread.start_call", act)
            item(Self.archiveTitle(model, nav), "thread.archive", act)     // or Unarchive, on an archived one (MB-638)
            item("Mark Channel Read", "thread.mark_channel_read", act)
        }
        CommandGroup(replacing: .help) {
            item("Keyboard Shortcuts", "view.shortcuts", act)
        }
        // the View menu, a browser's first (James, thread 649 [8140]), then the terminal and the sidebar; SwiftUI's own
        // toolbar items, and AppKit's Enter Full Screen (AppDelegate), give way to them
        CommandGroup(replacing: .toolbar) {
            ForEach(Array(Self.viewMenu.enumerated()), id: \.offset) { i, part in
                if i > 0 { Divider() }
                ForEach(part, id: \.self) { id in
                    if id == "view.zoom_in" { zoomIn(act) } else { item(Self.title(id, model), id, act) }
                }
            }
        }
        CommandMenu("Go") {
            item("Jump To…", "go.jump", act)
            Divider()
            item("Inbox", "go.inbox", act)
            item("Extensions", "go.extensions", act)
            item("Workflows", "go.workflows", act)
            item("Open the Call", "go.call", act)                    // the call you're in, from anywhere (VOICE-16)
            let channels = model.sidebarChannels                      // ⌘1–9's: the sidebar's order, your groups first
            ForEach(Array(channels.prefix(9).enumerated()), id: \.element.id) { i, c in
                item(c.title, "go.channel_\(i + 1)", act)
            }
            Divider()
            // Slack's ⌥↓ / ⌥↑: the next or previous thread with something new, in the open channel
            item("Next Unread Thread", "go.next_unread", act)
            item("Previous Unread Thread", "go.previous_unread", act)
            item("Next Thread", "go.next_thread", act)
            item("Previous Thread", "go.previous_thread", act)
            item("Next Channel", "go.next_channel", act)
            item("Previous Channel", "go.previous_channel", act)
            Divider()
            item("Focus the Sidebar", "focus.sidebar", act)
            item("Focus the Thread List", "focus.threads", act)
            Divider()
            item("Search", "go.search", act)
        }
        CommandMenu("Today") {
            item("New Todo", "today.add_todo", act)
            item("Todo History", "today.history", act)
        }
    }

    private func item(_ title: String, _ id: String, _ act: MacActions) -> some View {
        Button(title) { act.run(id) }.keys(id).disabled(!act.can(id))
    }

    /// The View menu's items, each part between dividers.
    static let viewMenu = [["view.refresh", "view.force_reload"], ["view.full_screen"],
                           ["view.actual_size", "view.zoom_in", "view.zoom_out"],
                           ["view.terminal", "terminal.let_agent", "terminal.take_back", "screen.control", "view.sidebar"]]

    /// The Thread menu's Archive Thread, or Unarchive Thread on an archived one (MB-638).
    static func archiveTitle(_ model: AppModel, _ nav: Navigator) -> String {
        nav.thread.flatMap { model.archives.state(of: $0) } != nil ? "Unarchive Thread" : "Archive Thread"
    }

    /// Its title in the View menu.
    static func title(_ id: String, _ model: AppModel) -> String {
        switch id {
        case "view.terminal": "Show Terminal"
        // the focused terminal handed to an agent, or taken back, by its keys (thread 7347)
        case "terminal.let_agent": "Let an Agent into the Terminal…"
        case "terminal.take_back": "Take Back the Terminal"
        case "screen.control": "Control the Screen"                 // on, or the keys given back (EXT-60)
        case "view.sidebar": "Show or Hide Sidebar"
        default: Keys.shared.action(id)?.name ?? id
        }
    }

    /// Zoom In shows ⌘+ for its ⌘=, as every Mac app's does (the key monitor takes ⌘= and ⇧⌘= in the window).
    private func zoomIn(_ act: MacActions) -> some View {
        Button(Self.title("view.zoom_in", model)) { act.run("view.zoom_in") }
            .keyboardShortcut(Self.zoomInShortcut)
    }

    static var zoomInShortcut: KeyboardShortcut? {
        let key = Keys.shared.menuKey("view.zoom_in")
        return key == KeyStroke("cmd+=") ? KeyboardShortcut("+", modifiers: .command) : key?.shortcut
    }
}

/// What the Thread menu asks of the open thread.
enum ThreadCommand {
    case attach, editLast, jumpToLatest, copyLink, rename, stopAgent, markRead, status, archive, startCall, stopSync
}

extension Notification.Name {
    static let newThread = Notification.Name("mb.newThread")
    static let newChannel = Notification.Name("mb.newChannel")
    static let newDM = Notification.Name("mb.newDM")
    static let refresh = Notification.Name("mb.refresh")
    static let focusSearch = Notification.Name("mb.focusSearch")
    /// object: 1 for the next unread thread, -1 for the previous one
    static let nextUnread = Notification.Name("mb.nextUnread")
    static let jump = Notification.Name("mb.jump")
    /// object: a ThreadCommand, for the open thread (the Thread menu)
    static let threadCommand = Notification.Name("mb.threadCommand")
    static let keyMap = Notification.Name("mb.keyMap")
}

extension MessageBoardMacApp {
    /// This Mac's node over its local API, with no core in the path (MB-730): attached once the workspace is known, its
    /// state on This Mac's row at once. Not in the tests' host, and not in a build without the node.
    @MainActor func attachToNode(_ model: AppModel) {
        guard ThisMacNode.inThisBuild, NSClassFromString("XCTestCase") == nil else { return }
        LocalNode.shared.onChange = { [weak model] state in
            model?.localNode = state.map { LocalNodeFacts(machine: $0.machine, version: $0.version, coreUp: $0.coreUp) }
        }
        model.workspaceHeard = { LocalNode.shared.start(workspace: $0) }
        model.workspaceLeft = { LocalNode.shared.stop() }
        if let ws = model.heardWorkspace { LocalNode.shared.start(workspace: ws) }
    }
}
