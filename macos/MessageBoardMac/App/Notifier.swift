import AppKit
import UserNotifications

/// Banners for what's for you (Banners: what core marks `alert`, as on the iPhone and iPad) and the Dock badge.
/// Closing the window leaves the app running, so these keep coming.
@MainActor
enum Notifier {
    private static let key = "lastNotifiedMessage"
    private static let recordsKey = "notifiedRecords"
    static var enabled: Bool {
        get { UserDefaults.standard.object(forKey: "notify") as? Bool ?? true }
        set { UserDefaults.standard.set(newValue, forKey: "notify") }
    }

    static func requestPermission() async {
        // only Pointman itself asks: an app built from its sources under another bundle id (an off-screen
        // harness) would put the system's prompt on the screen of whoever's working
        guard Bundle.main.bundleIdentifier == "ai.aurelio.messageboard.mac" else { return }
        _ = try? await UNUserNotificationCenter.current().requestAuthorization(options: [.alert, .sound, .badge])
        // Mark Complete and Dismiss under a Needs you banner's Options (MB-616)
        UNUserNotificationCenter.current().setNotificationCategories([NeedsBanner.postActions(), NeedsBanner.recordActions])
    }

    static func badge(_ count: Int) {
        NSApp.dockTile.badgeLabel = count > 0 ? String(count) : nil
    }

    /// Post a banner for each unread inbox item for you (Banners.posts) newer than the last one notified.
    /// The first run only remembers where the inbox is, so launching doesn't replay old mentions. One in your Needs
    /// you (`needs`, or core's `needs` why) has Mark Complete and Dismiss.
    static func check(_ api: API, openThread: Int?, needs: Set<Int> = []) async {
        guard let page = try? await api.inbox(limit: 20) else { return }
        let since = UserDefaults.standard.integer(forKey: key)
        let newest = page.items.map(\.message.id).max() ?? since
        UserDefaults.standard.set(max(newest, since), forKey: key)
        guard since > 0, enabled else { return }
        let fresh = Banners.posts(page.items, since: since)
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
            if item.why == "needs" || needs.contains(m.id) { content.categoryIdentifier = NeedsBanner.postCategory }
            content.sound = .default
            try? await UNUserNotificationCenter.current().add(
                UNNotificationRequest(identifier: "message-\(m.id)", content: content, trigger: nil))
        }
    }

    /// A banner for each Needs you record for you (Banners.records): a sign-in, a permission or a question an agent
    /// waits on, or a failure; once each, as it is. The first run only remembers them.
    static func records(_ records: [NeedRecord]) async {
        let told = UserDefaults.standard.dictionary(forKey: recordsKey) as? [String: String]
        UserDefaults.standard.set(Banners.told(records), forKey: recordsKey)
        guard let told, enabled else { return }
        for r in Banners.records(records, told: told).prefix(3) {
            let content = UNMutableNotificationContent()
            let (title, body) = Banners.content(for: r)
            content.title = title
            content.body = body
            content.userInfo = NeedsBanner.info(r)
            content.categoryIdentifier = NeedsBanner.recordCategory
            content.threadIdentifier = "needs"
            content.sound = .default
            try? await UNUserNotificationCenter.current().add(
                UNNotificationRequest(identifier: "need-\(r.id)-\(r.version)", content: content, trigger: nil))
        }
    }
}
