import AVFoundation
import BackgroundTasks
import SwiftUI
import UserNotifications

@main
struct MessageBoardApp: App {
    @UIApplicationDelegateAdaptor(AppDelegate.self) private var delegate
    @State private var model = AppModel()
    @Environment(\.scenePhase) private var phase

    var body: some Scene {
        WindowGroup {
            RootView()
                .environment(model)
                .onAppear { delegate.model = model }
        }
        .onChange(of: phase) { _, new in
            if new == .background { BackgroundRefresh.schedule() }
        }
        .backgroundTask(.appRefresh(BackgroundRefresh.identifier)) {
            await BackgroundRefresh.run()
        }
    }
}

final class AppDelegate: NSObject, UIApplicationDelegate, UNUserNotificationCenterDelegate {
    weak var model: AppModel?

    func application(_ application: UIApplication,
                     didFinishLaunchingWithOptions launchOptions: [UIApplication.LaunchOptionsKey: Any]? = nil) -> Bool {
        // play review audio even with the silent switch on
        try? AVAudioSession.sharedInstance().setCategory(.playback, mode: .moviePlayback)
        UNUserNotificationCenter.current().delegate = self
        Task {
            let settings = await UNUserNotificationCenter.current().notificationSettings()
            if settings.authorizationStatus == .authorized {
                await MainActor.run { application.registerForRemoteNotifications() }
            }
        }
        return true
    }

    // Push only works once the app is signed with a paid team and the Push
    // Notifications capability; until then this is never called and background
    // refresh posts local notifications instead.
    func application(_ application: UIApplication, didRegisterForRemoteNotificationsWithDeviceToken deviceToken: Data) {
        let token = deviceToken.map { String(format: "%02x", $0) }.joined()
        Task { @MainActor in
            guard let model = self.model, let api = model.api else { return }
            #if DEBUG
            let env = "development"
            #else
            let env = "production"
            #endif
            try? await api.registerPush(token: token, deviceName: model.deviceName, environment: env)
        }
    }

    func userNotificationCenter(_ center: UNUserNotificationCenter, willPresent notification: UNNotification) async
        -> UNNotificationPresentationOptions { [.banner, .sound] }

    func userNotificationCenter(_ center: UNUserNotificationCenter, didReceive response: UNNotificationResponse) async {
        let info = response.notification.request.content.userInfo
        func int(_ key: String) -> Int? { (info[key] as? Int) ?? (info[key] as? NSNumber)?.intValue }
        let thread = int("thread_id"), channel = int("channel_id"), asset = int("asset_id")
        await MainActor.run {
            if let thread { model?.open(.thread(thread), in: .board) }
            else if let channel { model?.open(.channel(channel, focus: int("message_id")), in: .board) }
            else if let asset { model?.open(.asset(asset), in: .dailies) }
            else { model?.tab = .inbox }
        }
    }
}

/// Without APNs, iOS still wakes the app now and then; check the feed and post a
/// local notification for anything new.
enum BackgroundRefresh {
    static let identifier = "ai.aurelio.dailies.refresh"

    static func schedule() {
        let request = BGAppRefreshTaskRequest(identifier: identifier)
        request.earliestBeginDate = Date(timeIntervalSinceNow: 15 * 60)
        try? BGTaskScheduler.shared.submit(request)
    }

    static func run() async {
        schedule()
        guard let url = UserDefaults.standard.url(forKey: "serverURL"), let token = Keychain.get("token") else { return }
        let api = API(baseURL: url, token: token)
        guard let page = try? await api.inbox(limit: 20) else { return }
        let key = "lastNotifiedMessage"
        let since = UserDefaults.standard.integer(forKey: key)
        let fresh = page.items.filter { $0.unread && $0.message.id > since }
        guard let newest = fresh.first else { return }
        UserDefaults.standard.set(newest.message.id, forKey: key)
        let content = UNMutableNotificationContent()
        let m = newest.message
        if fresh.count == 1 {
            content.title = m.author?.name ?? "Message Board"
            content.body = m.body.isEmpty ? "Shared \(m.attachmentCount) file\(m.attachmentCount == 1 ? "" : "s")" : m.body
            var info: [String: Any] = ["channel_id": m.channelId, "message_id": m.id]
            if let t = m.threadId { info["thread_id"] = t }
            content.userInfo = info
        } else {
            content.title = "\(fresh.count) new on the Message Board"
            content.body = fresh.prefix(3).map { "\($0.message.author?.name ?? ""): \($0.message.body.prefix(60))" }
                .joined(separator: "\n")
        }
        content.sound = .default
        content.threadIdentifier = "board"
        try? await UNUserNotificationCenter.current().add(
            UNNotificationRequest(identifier: UUID().uuidString, content: content, trigger: nil))
    }
}
