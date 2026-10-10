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
        PanelKeys.install { [weak self] in self?.nav }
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

struct BoardCommands: Commands {
    let model: AppModel
    let nav: Navigator

    var body: some Commands {
        CommandGroup(replacing: .newItem) {
            Button("New Thread") { NotificationCenter.default.post(name: .newThread, object: nil) }
                .keyboardShortcut("n")
                .disabled(!model.isPaired)
            Button("New Channel…") { NotificationCenter.default.post(name: .newChannel, object: nil) }
                .keyboardShortcut("n", modifiers: [.command, .option])
                .disabled(!model.isPaired)
            Button("New Direct Message…") { NotificationCenter.default.post(name: .newDM, object: nil) }
                .keyboardShortcut("n", modifiers: [.command, .shift])
                .disabled(!model.isPaired)
        }
        CommandMenu("Thread") {
            Button("Reply") { nav.replyFocus = true }
                .keyboardShortcut("r", modifiers: [.command, .shift])
                .disabled(nav.thread == nil)
            Button("Attach Files…") { NotificationCenter.default.post(name: .threadCommand, object: ThreadCommand.attach) }
                .keyboardShortcut("u")
                .disabled(nav.thread == nil)
            Button("Select a Post") { nav.postsFocus = true }
                .keyboardShortcut(.upArrow, modifiers: [.command, .option])
                .disabled(nav.thread == nil)
            Button("Edit Your Last Post…") { NotificationCenter.default.post(name: .threadCommand, object: ThreadCommand.editLast) }
                .disabled(nav.thread == nil)
            Button("Jump to Latest") { NotificationCenter.default.post(name: .threadCommand, object: ThreadCommand.jumpToLatest) }
                .keyboardShortcut("j")
                .disabled(nav.thread == nil)
            Divider()
            Button("Copy Link") { NotificationCenter.default.post(name: .threadCommand, object: ThreadCommand.copyLink) }
                .keyboardShortcut("c", modifiers: [.command, .shift])
                .disabled(nav.thread == nil)
            Button("Rename Thread…") { NotificationCenter.default.post(name: .threadCommand, object: ThreadCommand.rename) }
                .disabled(nav.thread == nil)
            Button("Stop the Agent Working Here") { NotificationCenter.default.post(name: .threadCommand, object: ThreadCommand.stopAgent) }
                .keyboardShortcut(".")
                .disabled(nav.thread == nil)
            Divider()
            Button("Mark Channel Read") { NotificationCenter.default.post(name: .threadCommand, object: ThreadCommand.markRead) }
                .disabled({ if case .channel = nav.sidebar { return false }; return true }())
        }
        CommandGroup(replacing: .help) {
            Button("Keyboard Shortcuts") { NotificationCenter.default.post(name: .keyMap, object: nil) }
                .keyboardShortcut("/")
        }
        CommandGroup(before: .toolbar) {
            Button("Refresh") {
                Task { await model.refreshBoard(); NotificationCenter.default.post(name: .refresh, object: nil) }
            }
            .keyboardShortcut("r")
            Button(model.terminalShown ? "Hide Terminal" : "Show Terminal") { model.terminalShown.toggle() }
                .keyboardShortcut("t", modifiers: [.command, .option])
                .disabled(model.terminal == nil)
            Divider()
        }
        CommandMenu("Go") {
            Button("Jump To…") { NotificationCenter.default.post(name: .jump, object: nil) }
                .keyboardShortcut("k")
                .disabled(!model.isPaired)
            Divider()
            Button("Inbox") { nav.sidebar = .inbox }.keyboardShortcut("0")
            let channels = model.channels.filter { !$0.isDM }
            ForEach(Array(channels.prefix(9).enumerated()), id: \.element.id) { i, c in
                Button(c.title) { nav.sidebar = .channel(c.id) }
                    .keyboardShortcut(KeyEquivalent(Character("\(i + 1)")))
            }
            Divider()
            // Slack's ⌥↓ / ⌥↑: the next or previous thread with something new, in the open channel
            Button("Next Unread Thread") { nextUnread(1) }
                .keyboardShortcut(.downArrow, modifiers: .option)
            Button("Previous Unread Thread") { nextUnread(-1) }
                .keyboardShortcut(.upArrow, modifiers: .option)
            Divider()
            Button("Search") { NotificationCenter.default.post(name: .focusSearch, object: nil) }
                .keyboardShortcut("f")
        }
    }

    /// In a channel, its thread list picks the thread (it has the order and the counts). Anywhere
    /// else, or with nothing new left there, the next channel with something new opens.
    private func nextUnread(_ step: Int) {
        if case .channel = nav.sidebar {
            NotificationCenter.default.post(name: .nextUnread, object: step)
        } else if let c = model.channels.first(where: { $0.unread > 0 }) {
            nav.sidebar = .channel(c.id)
        }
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
