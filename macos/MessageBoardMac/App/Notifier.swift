import AppKit
import UserNotifications

/// Banners for what needs you (mentions, DMs, replies in your threads) and the Dock badge.
/// Closing the window leaves the app running, so these keep coming.
@MainActor
enum Notifier {
    private static let key = "lastNotifiedMessage"
    static var enabled: Bool {
        get { UserDefaults.standard.object(forKey: "notify") as? Bool ?? true }
        set { UserDefaults.standard.set(newValue, forKey: "notify") }
    }

    static func requestPermission() async {
        // only Pointman itself asks: an app built from its sources under another bundle id (an off-screen
        // harness) would put the system's prompt on the screen of whoever's working
        guard Bundle.main.bundleIdentifier == "ai.aurelio.messageboard.mac" else { return }
        _ = try? await UNUserNotificationCenter.current().requestAuthorization(options: [.alert, .sound, .badge])
    }

    static func badge(_ count: Int) {
        NSApp.dockTile.badgeLabel = count > 0 ? String(count) : nil
    }

    /// Post a banner for each unread inbox item newer than the last one notified. The first run
    /// only remembers where the inbox is, so launching doesn't replay old mentions.
    static func check(_ api: API, openThread: Int?) async {
        guard let page = try? await api.inbox(limit: 20) else { return }
        let since = UserDefaults.standard.integer(forKey: key)
        let newest = page.items.map(\.message.id).max() ?? since
        UserDefaults.standard.set(max(newest, since), forKey: key)
        guard since > 0, enabled else { return }
        let fresh = page.items.filter { $0.unread && $0.message.id > since }
        for item in fresh.prefix(3).reversed() {
            let m = item.message
            let thread = item.threadId ?? m.threadId ?? m.id
            if NSApp.isActive && thread == openThread { continue }   // already looking at it
            let content = UNMutableNotificationContent()
            content.title = m.author?.name ?? "Pointman"
            content.subtitle = item.threadTitle ?? ""
            content.body = m.body.isEmpty ? "Shared \(m.attachmentCount) file\(m.attachmentCount == 1 ? "" : "s")" : m.body
            content.userInfo = ["thread_id": thread, "message_id": m.id, "channel_id": m.channelId]
            content.threadIdentifier = "thread-\(thread)"
            content.sound = .default
            try? await UNUserNotificationCenter.current().add(
                UNNotificationRequest(identifier: "message-\(m.id)", content: content, trigger: nil))
        }
    }
}
