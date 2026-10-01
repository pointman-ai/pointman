import AppKit
import SwiftUI
import UserNotifications

@main
struct MessageBoardMacApp: App {
    @NSApplicationDelegateAdaptor(AppDelegate.self) private var delegate
    @State private var model = AppModel()
    @State private var nav = Navigator()

    var body: some Scene {
        Window("Message Board", id: "main") {
            MainWindow()
                .environment(model)
                .environment(nav)
                .onAppear {
                    delegate.model = model
                    delegate.nav = nav
                }
        }
        .defaultSize(width: 1280, height: 820)
        .commands { BoardCommands(model: model, nav: nav) }

        WindowGroup("File", id: "file", for: FileWindow.self) { $ref in
            if let ref {
                FileWindowView(ref: ref).environment(model).environment(nav)
            }
        }
        .defaultSize(width: 980, height: 760)

        WindowGroup("Chart", id: "chart", for: ChartWindowRef.self) { $ref in
            if let ref { ChartWindowView(ref: ref).environment(model) }
        }
        .defaultSize(width: 860, height: 720)

        Settings {
            SettingsView().environment(model)
        }
    }
}

final class AppDelegate: NSObject, NSApplicationDelegate, UNUserNotificationCenterDelegate {
    weak var model: AppModel?
    weak var nav: Navigator?

    func applicationDidFinishLaunching(_ notification: Notification) {
        UNUserNotificationCenter.current().delegate = self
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
        CommandGroup(replacing: .help) {
            Button("Keyboard Shortcuts") { NotificationCenter.default.post(name: .keyMap, object: nil) }
                .keyboardShortcut("/")
        }
        CommandGroup(before: .toolbar) {
            Button("Refresh") {
                Task { await model.refreshBoard(); NotificationCenter.default.post(name: .refresh, object: nil) }
            }
            .keyboardShortcut("r")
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

extension Notification.Name {
    static let newThread = Notification.Name("mb.newThread")
    static let newChannel = Notification.Name("mb.newChannel")
    static let newDM = Notification.Name("mb.newDM")
    static let refresh = Notification.Name("mb.refresh")
    static let focusSearch = Notification.Name("mb.focusSearch")
    /// object: 1 for the next unread thread, -1 for the previous one
    static let nextUnread = Notification.Name("mb.nextUnread")
    static let jump = Notification.Name("mb.jump")
    static let keyMap = Notification.Name("mb.keyMap")
}
