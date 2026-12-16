import AVFoundation
import BackgroundTasks
import SwiftUI
import UserNotifications

@main
struct MessageBoardApp: App {
    @UIApplicationDelegateAdaptor(AppDelegate.self) private var delegate
    @State private var model = AppModel()
    /// the iPad's tiles and the iPhone's stack of panes (Panes/TouchTiles.swift)
    @State private var tiles = TouchTiles()
    @Environment(\.scenePhase) private var phase

    init() {
        Perf.start("launch")                          // until the first screen has content (MB-199)
        Requests.shared.clicked("launch", for: 15)    // each launch request, as CLICKREQ lines (as on the Mac)
        FrameClock.watchResumes()                     // and coming back to the front (PERF resume)
        TypeStyle.styleBars()                         // navigation bars' titles in Geist (Type.swift)
        UploadScratch.sweep()                         // copies an app that quit mid-upload left (MB-888)
    }

    var body: some Scene {
        WindowGroup {
            RootView()
                .environment(model)
                .environment(tiles)
                .onAppear { delegate.model = model }
        }
        .onChange(of: phase) { _, new in
            if new == .active { model.warmThreads() }          // in front: threads read ahead (MB-1125), never in the background
            if new == .background {
                BackgroundRefresh.schedule()
                // until core answers: suspended first, the send that had landed failed, and the next sent it again (MB-1125:
                // over half of app_timings' iPhone rows were copies, a whole batch again minutes later). iOS's time running
                // out first ends it too (KeepGoing): the send fails, and its batch is kept for the next.
                let sending = KeepGoing("timings")
                Task {
                    await model.flushTimings(now: true)
                    sending.end()
                }
            }
        }
        .backgroundTask(.appRefresh(BackgroundRefresh.identifier)) {
            await BackgroundRefresh.run()
        }
        .commands {
            GoCommands(model: model)
            PanelCommands(model: model, tiles: tiles)
        }
    }
}

final class AppDelegate: NSObject, UIApplicationDelegate, UNUserNotificationCenterDelegate {
    weak var model: AppModel?

    func application(_ application: UIApplication,
                     didFinishLaunchingWithOptions launchOptions: [UIApplication.LaunchOptionsKey: Any]? = nil) -> Bool {
        // play review audio even with the silent switch on: off the main thread, where it held the first
        // frame back ~45 ms (iolaunch, channel 7376)
        Task.detached(priority: .userInitiated) {
            try? AVAudioSession.sharedInstance().setCategory(.playback, mode: .moviePlayback)
        }
        UNUserNotificationCenter.current().delegate = self
        Task { await NotificationActions.register() }     // Reply, and the decisions' buttons
        #if DEBUG
        if UserDefaults.standard.bool(forKey: "DailiesNotifyNow") {   // UI tests: post the notifications now
            Task {
                _ = try? await UNUserNotificationCenter.current().requestAuthorization(options: [.alert, .sound, .badge])
                try? await Task.sleep(for: .seconds(3))
                await BackgroundRefresh.run()
            }
        }
        #endif
        Task {
            let settings = await UNUserNotificationCenter.current().notificationSettings()
            if settings.authorizationStatus == .authorized {
                await MainActor.run { application.registerForRemoteNotifications() }
            }
        }
        return true
    }

    // Push comes with Aurelio Inc.'s team and the push entitlement (MB-119); the token goes to core with
    // the app's bundle id, which core sends to. Until a push key is on core, background refresh posts
    // local notifications instead.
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

    /// the running app's board, else the one pairing saved (read off the main thread, MB-739)
    private func boardAPI() async -> API? {
        if let api = await MainActor.run(body: { model?.api }) { return api }
        return await BackgroundRefresh.api()
    }

    func userNotificationCenter(_ center: UNUserNotificationCenter, didReceive response: UNNotificationResponse) async {
        let info = response.notification.request.content.userInfo
        func int(_ key: String) -> Int? { (info[key] as? Int) ?? (info[key] as? NSNumber)?.intValue }
        // Reply, a decision's option, or Other…, from the notification itself
        let action = response.actionIdentifier
        // Mark Complete or Dismiss (MB-616): through the app when it's running, so its lists go at once; else the call
        if let picked = NeedsBanner.act(action: action, info: info) {
            let done = await MainActor.run { () -> Bool in
                guard let model, model.api != nil else { return false }
                model.needs(picked.0, picked.1, undo: false)
                return true
            }
            if !done, let api = await BackgroundRefresh.api() { await NeedsBanner.perform(picked.0, picked.1, api: api) }
            return
        }
        if action != UNNotificationDefaultActionIdentifier, action != UNNotificationDismissActionIdentifier,
           let act = NotificationActions.act(action: action, text: (response as? UNTextInputNotificationResponse)?.userText,
                                             info: info) {
            if case .open(let channel, let focus) = act {
                await MainActor.run { model?.openFromPush(.channel(channel, focus: focus)) }
            } else if case .approve(let approval) = act {     // its card, approving: Face ID asks there
                await MainActor.run { model?.approvalAsked = ApprovalAsked(id: approval, approving: true) }
            } else if let api = await boardAPI() {
                await NotificationActions.perform(act, api: api)
            }
            return
        }
        let channel = int("channel_id"), asset = int("asset_id")
        let device = info["device"] as? String          // "Let James's iPad in?" (8284 [8608])
        let approval = info["approval"] as? String      // "mac-m4 asks to act as you" (channel 10562)
        let link = (info["link"] as? String).flatMap(URL.init(string:))     // a record's own object (MB-660)
        let list = (info["list"] as? String).flatMap(Tab.init(rawValue:))   // "3 more on Pointman": the Inbox
        await MainActor.run {
            if let device { model?.letInAsked = LetInAsked(id: device) }
            else if let approval { model?.approvalAsked = ApprovalAsked(id: approval) }
            else if let link { UIApplication.shared.open(link) }       // as a link to it opens: onOpenURL
            else if let list { model?.go(list) }
            else if let channel { model?.openFromPush(.channel(channel, focus: int("message_id"))) }
            else if let asset { model?.open(.asset(asset), in: .board) }
            else { model?.go(to: .needsYou) }             // Needs you: its tab or sheet, or its row in the iPad's columns
        }
    }
}

/// Without APNs, iOS still wakes the app now and then; check what's for you and post a
/// local notification for anything new that notifies you (Banners: what core marks `alert`).
enum BackgroundRefresh {
    static let identifier = "ai.pointman.ios.refresh"

    static func schedule() {
        let request = BGAppRefreshTaskRequest(identifier: identifier)
        request.earliestBeginDate = Date(timeIntervalSinceNow: 15 * 60)
        try? BGTaskScheduler.shared.submit(request)
    }

    /// The board, from what pairing saved (the app's model may not be running).
    static func api() async -> API? {
        #if DEBUG
        if let server = UserDefaults.standard.string(forKey: "DailiesServer"), let url = URL(string: server),
           let token = UserDefaults.standard.string(forKey: "DailiesToken") {
            return API(baseURL: url, token: token)          // a test board, from the launch arguments
        }
        #endif
        await Keychain.preload(["token"])                   // never a cold read on the main thread (MB-739)
        guard PairedBoard.usable, let url = UserDefaults.standard.url(forKey: "serverURL"), let token = Keychain.get("token") else { return nil }
        return API(baseURL: url, token: token)
    }

    /// One notification for each new thing for you (the newest three, and decisions waiting on you), each
    /// with Reply, or its decision's buttons, so it can be answered without opening the app; and one for each
    /// Needs you record that notifies you (a sign-in, a permission, a question, a failure).
    static func run() async {
        schedule()
        guard let api = await api() else { return }
        async let inbox = try? api.inbox(limit: 20)
        async let waiting = try? api.needsYou()
        async let records = try? api.needsRecords()
        async let who = try? api.whoami()
        if let found = await records { await announce(found) }
        guard let page = await inbox else { return }
        let me = await who.map { ($0.member.id, $0.member.handle) }
        // what's in your Needs you: its banner has Mark Complete and Dismiss (MB-616)
        let needs = Set((await waiting ?? []).map(\.message.id) + page.items.filter { $0.why == "needs" }.map(\.message.id))
        let key = "lastNotifiedMessage"
        let since = UserDefaults.standard.integer(forKey: key)
        var fresh: [(Message, String?)] = Banners.posts(page.items, since: since).map { ($0.message, $0.channelTitle) }
        for d in await waiting ?? [] where d.isDecision && d.message.id > since
            && !fresh.contains(where: { $0.0.id == d.message.id }) {
            fresh.append((d.message, d.channel.title))
        }
        fresh.sort { $0.0.id > $1.0.id }
        guard let newest = fresh.first else { return }
        UserDefaults.standard.set(newest.0.id, forKey: key)
        let shown = fresh.prefix(3)
        await NotificationActions.register(decisions: shown.compactMap { m, _ in m.decision.map { (m.id, $0) } })
        for (m, title) in shown.reversed() {
            try? await UNUserNotificationCenter.current().add(UNNotificationRequest(
                identifier: "message-\(m.id)",
                content: NotificationActions.content(for: m, channelTitle: title, me: me, needs: needs.contains(m.id)),
                trigger: nil))
        }
        if fresh.count > shown.count {                   // and the rest in one line
            let content = UNMutableNotificationContent()
            content.title = "\(fresh.count - shown.count) more on Pointman"
            content.body = fresh.dropFirst(shown.count).prefix(3)
                .map { "\($0.0.author?.name ?? ""): \($0.0.body.prefix(60))" }.joined(separator: "\n")
            content.threadIdentifier = "board"
            content.userInfo = ["list": Tab.inbox.rawValue]     // where they all are (it opened Needs you)
            try? await UNUserNotificationCenter.current().add(
                UNNotificationRequest(identifier: UUID().uuidString, content: content, trigger: nil))
        }
    }

    /// A notification for each record that notifies you (Banners.records), once each as it is; tapping it opens what
    /// it's about (`info`). The first run only remembers them.
    static func announce(_ records: [NeedRecord]) async {
        let key = "notifiedRecords"
        let told = UserDefaults.standard.dictionary(forKey: key) as? [String: String]
        UserDefaults.standard.set(Banners.told(records), forKey: key)
        guard let told else { return }
        for r in Banners.records(records, told: told).prefix(3) {
            let content = UNMutableNotificationContent()
            let (title, body) = Banners.content(for: r)
            content.title = title
            content.body = body
            content.userInfo = info(r)
            content.categoryIdentifier = NeedsBanner.recordCategory
            content.threadIdentifier = "needs"
            content.sound = .default
            try? await UNUserNotificationCenter.current().add(
                UNNotificationRequest(identifier: "need-\(r.id)-\(r.version)", content: content, trigger: nil))
        }
    }

    /// A record's banner's userInfo: its acts' (NeedsBanner.info), and what a tap opens (MB-660: it opened Needs you, not
    /// what the record's about): its button's link when that's one of the board's own (a terminal, a channel), as its
    /// button opens it, else the channel core gives it; with neither, Needs you still. A web page stays on its button.
    static func info(_ r: NeedRecord) -> [String: Any] {
        var info = NeedsBanner.info(r)
        if let url = r.button?.url, AppModel.schemes.contains(url.scheme?.lowercased() ?? "") {
            info["link"] = url.absoluteString
        } else if let channel = r.channel {
            info["channel_id"] = channel
        }
        return info
    }
}
