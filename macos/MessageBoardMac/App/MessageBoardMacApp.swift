import AppKit
import SwiftUI
import UserNotifications

@main
struct MessageBoardMacApp: App {
    @NSApplicationDelegateAdaptor(AppDelegate.self) private var delegate
    @State private var model = AppModel()
    @State private var nav = Navigator()

    init() {
        Perf.start("launch")                          // until the first screen has content (MB-199)
        Requests.shared.clicked("launch", for: 15)    // each launch request, with core's time (thread 2800 [5063])
        if NSClassFromString("XCTestCase") == nil { MainStalls.start() }   // the main thread held up, in the log (STALL)
    }

    var body: some Scene {
        Window("Pointman", id: "main") {
            MainWindow()
                .environment(model)
                .environment(nav)
                .lookScheme()
                .onAppear {
                    delegate.model = model
                    delegate.nav = nav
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
            if let ref { ChartWindowView(ref: ref).environment(model).lookScheme() }
        }
        .defaultSize(width: 860, height: 720)

        Settings {
            SettingsView().environment(model).lookScheme()
        }
    }
}

final class AppDelegate: NSObject, NSApplicationDelegate, UNUserNotificationCenterDelegate {
    weak var model: AppModel?
    weak var nav: Navigator?

    func applicationDidFinishLaunching(_ notification: Notification) {
        UNUserNotificationCenter.current().delegate = self
        WrappingFields.install()
        PostTextMenus.install()
        PanelKeys.install { [weak self] in self?.model } nav: { [weak self] in self?.nav }
        #if DEBUG
        DebugSnapshot.install()
        #endif
    }

    func userNotificationCenter(_ center: UNUserNotificationCenter, willPresent notification: UNNotification) async
        -> UNNotificationPresentationOptions { [.banner, .sound] }

    func userNotificationCenter(_ center: UNUserNotificationCenter, didReceive response: UNNotificationResponse) async {
        let info = response.notification.request.content.userInfo
        func int(_ key: String) -> Int? { (info[key] as? Int) ?? (info[key] as? NSNumber)?.intValue }
        let thread = int("thread_id"), message = int("message_id")
        await MainActor.run {
            NSApp.activate()
            if let thread { nav?.open(.thread(thread, focus: message)) } else { nav?.sidebar = .inbox }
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
        CommandGroup(replacing: .newItem) {
            item("New Thread", "new.thread", act)
            item("New Channel…", "new.channel", act)
            item("New Direct Message…", "new.dm", act)
        }
        CommandMenu("Thread") {
            item("Reply", "thread.reply", act)
            item("Attach Files…", "thread.attach", act)
            item("Select a Post", "thread.select_post", act)
            item("Edit Your Last Post…", "thread.edit_last", act)
            item("Jump to Latest", "thread.jump_latest", act)
            Divider()
            item("Copy Link", "thread.copy_link", act)
            item("Rename Thread…", "thread.rename", act)
            item("Stop the Agent Working Here", "thread.stop_agent", act)
            Divider()
            item("Mark Channel Read", "thread.mark_channel_read", act)
        }
        CommandGroup(replacing: .help) {
            item("Keyboard Shortcuts", "view.shortcuts", act)
        }
        CommandGroup(before: .toolbar) {
            item("Refresh", "view.refresh", act)
            item(model.terminalShown ? "Hide Terminal" : "Show Terminal", "view.terminal", act)
            // the focused terminal handed to an agent, or taken back, by its keys (thread 7347)
            item("Let an Agent into the Terminal…", "terminal.let_agent", act)
            item("Take Back the Terminal", "terminal.take_back", act)
            item("Show or Hide Sidebar", "view.sidebar", act)
            Divider()
        }
        CommandMenu("Go") {
            item("Jump To…", "go.jump", act)
            Divider()
            item("Inbox", "go.inbox", act)
            let channels = model.channels.filter { !$0.isDM }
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
            item("Edit Today…", "today.edit", act)
            item("Todo History", "today.history", act)
        }
    }

    private func item(_ title: String, _ id: String, _ act: MacActions) -> some View {
        Button(title) { act.run(id) }.keys(id).disabled(!act.can(id))
    }
}

/// What the Thread menu asks of the open thread.
enum ThreadCommand {
    case attach, editLast, jumpToLatest, copyLink, rename, stopAgent, markRead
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
