import AVFoundation
import BackgroundTasks
import SwiftUI
import UserNotifications

@main
struct DailiesApp: App {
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
        let assetId = (info["asset_id"] as? Int) ?? (info["asset_id"] as? NSNumber)?.intValue
        await MainActor.run {
            if let assetId { model?.open(.asset(assetId), in: .feed) }
            else { model?.tab = .feed }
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
        guard let page = try? await api.feed(limit: 20) else { return }
        let key = "lastNotifiedAt"
        let since = max(UserDefaults.standard.double(forKey: key), UserDefaults.standard.double(forKey: "lastSeenFeedAt"))
        let fresh = page.items.filter { $0.version.createdAt > since }
        guard let newest = fresh.first else { return }
        UserDefaults.standard.set(newest.version.createdAt, forKey: key)
        let content = UNMutableNotificationContent()
        if fresh.count == 1 {
            content.title = "\(newest.asset.project.name): \(newest.asset.title)"
            content.body = newest.version.caption ?? "New \(Kind.label(newest.asset.kind).lowercased())"
            content.userInfo = ["asset_id": newest.asset.id]
        } else {
            content.title = "\(fresh.count) new in Dailies"
            content.body = fresh.prefix(4).map(\.asset.title).joined(separator: ", ")
        }
        content.sound = .default
        content.threadIdentifier = "dailies"
        try? await UNUserNotificationCenter.current().add(
            UNNotificationRequest(identifier: UUID().uuidString, content: content, trigger: nil))
    }
}
