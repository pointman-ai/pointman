import SwiftUI
import XCTest
@testable import MessageBoard

/// The spawn roster (MB-1151) in a channel, 6 and 24 agents, folded and unfolded, and an agent's thread root, Light and
/// Dark, at the default and the largest text. With SPAWN_RENDER_DIR (TEST_RUNNER_SPAWN_RENDER_DIR) set, each goes there
/// as iphone-spawn-<scene>-<look>.png.
@MainActor
final class SpawnRosterRenderTests: XCTestCase {
    private static let gtm = Member(id: 2, handle: "gtm", name: "gtm", kind: "agent", description: nil, lastSeen: nil, wake: nil)
    private static let james = Member(id: 9, handle: "james", name: "James", kind: "human", description: nil, lastSeen: nil, wake: nil)
    private static let names = ["content", "listings", "events", "market", "funnel", "comply", "seo", "ads", "social", "email", "press",
                                "partners", "pricing", "docs", "launch", "onboard", "retain", "refer", "teams", "edu", "regions",
                                "video", "survey", "community"]
    private static let lives: [(String, String?)] = [("ready", "working"), ("ready", "needs_you"), ("ready", "idle"), ("ready", "online"),
                                                     ("ready", "offline"), ("despawned", nil)]
    private static let t0 = Date().timeIntervalSince1970 - 3600

    private static func spawns(_ n: Int, task: Bool = false) -> [Message] {
        (0..<n).map { i in
            let (status, live) = lives[i % lives.count]
            let info = SpawnInfo(handle: "gtm" + names[i], type: "claude", label: "Claude Code", machine: "mac-m4", dir: "~/agents/sgtm-198",
                                 status: status, by: "gtm", task: "Read ~/agents/sgtm-198/BRIEF.md first and follow it. Your slug: \(names[i]), with sub-pages for each channel we use.",
                                 live: live)
            var m = Message(id: 100 + i, channelId: 649, author: gtm, body: "", kind: "spawn",
                            meta: ["spawn": try! JSONDecoder().decode(JSONValue.self, from: JSONEncoder().encode(info))],
                            createdAt: t0 + Double(i), editedAt: nil, deleted: false, attachments: [], attachmentCount: 0, reactions: [], mentions: [])
            let replies = [4, 1, 0, 7, 2, 3][i % 6]
            if replies > 0 { m.thread = ThreadInfo(count: replies, lastAt: nil, lastId: nil, people: [], unread: 0) }
            return m
        }
    }

    private static let ask = Message(id: 99, channelId: 649, author: james, body: "@gtm lets work on gathering our GTM planning for the next quarter please",
                                     kind: "message", meta: [:], createdAt: t0 - 120, editedAt: nil, deleted: false, attachments: [],
                                     attachmentCount: 0, reactions: [], mentions: ["gtm"])

    /// `ask`: James's post above it (left out at the largest text, where it fills the screen)
    private func channel(_ posts: [Message], page: Int?, ask: Bool = true) -> some View {
        let rows = PostEntry.rows((ask ? [Self.ask] : []) + posts, firstUnread: nil)
        return NavigationStack {
            ScrollView {
                VStack(alignment: .leading, spacing: 0) {
                    ForEach(rows) { row in
                        MessageRow(message: row.message, showHeader: row.showHeader, inChannel: true, roster: row.roster)
                    }
                }
            }
            .navigationTitle("# spacesheep-gtm").navigationBarTitleDisplayMode(.inline)
            .background { SkyBackground() }
        }
        .environment(\.spawnRosterPage, page)
    }

    private func threadRoot(_ m: Message) -> some View {
        let info = m.spawn!
        return NavigationStack {
            ScrollView {
                VStack(alignment: .leading, spacing: Space.s) {
                    HStack { Text("Live").font(.caption).foregroundStyle(.secondary); SpawnLiveBadge(look: info.look) }.padding(.horizontal, 16)
                    MessageRow(message: m, inChannel: true, threadRoot: true)
                }
            }
            .navigationTitle("@\(info.handle)").navigationBarTitleDisplayMode(.inline)
            .background { SkyBackground() }
        }
    }

    private func snapshot<V: View>(_ view: V, largest: AnyView? = nil, model: AppModel, dir: URL, name: String,
                                   window scene: UIWindowScene) async throws {
        let looks: [(String, UIUserInterfaceStyle, DynamicTypeSize)] =
            [("light", .light, .large), ("dark", .dark, .large), ("light-largest", .light, .accessibility5)]
        for (look, style, size) in looks {
            let shown = size.isAccessibilitySize ? (largest ?? AnyView(view)) : AnyView(view)
            let window = UIWindow(windowScene: scene)
            window.windowLevel = .alert + 1
            window.overrideUserInterfaceStyle = style
            window.rootViewController = UIHostingController(rootView: shown.environment(model).lookScheme().dynamicTypeSize(size))
            window.makeKeyAndVisible()
            try await Task.sleep(for: .seconds(1.2))
            let image = UIGraphicsImageRenderer(bounds: window.bounds).image { _ in
                window.drawHierarchy(in: window.bounds, afterScreenUpdates: true)
            }
            window.isHidden = true
            let url = dir.appendingPathComponent("iphone-spawn-\(name)-\(look).png")
            try XCTUnwrap(image.pngData()).write(to: url)
            print("render:", url.path)
        }
    }

    func testRenderSpawnRoster() async throws {
        guard let dir = ProcessInfo.processInfo.environment["SPAWN_RENDER_DIR"].map({ URL(fileURLWithPath: $0) }) else {
            throw XCTSkip("SPAWN_RENDER_DIR not set")
        }
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        let model = AppModel(api: API(baseURL: URL(string: "https://spawn.test")!, token: "mb_renders"))
        model.me = Self.james
        model.members = [Self.james, Self.gtm] + Self.spawns(24).compactMap(\.spawn).map {
            Member(id: 0, handle: $0.handle, name: $0.handle, kind: "agent", description: nil, lastSeen: nil, wake: nil)
        }
        try await snapshot(channel(Self.spawns(6), page: nil), largest: AnyView(channel(Self.spawns(6), page: nil, ask: false)), model: model, dir: dir, name: "6-folded", window: scene)
        try await snapshot(channel(Self.spawns(6), page: 0), largest: AnyView(channel(Self.spawns(6), page: 0, ask: false)), model: model, dir: dir, name: "6-open", window: scene)
        try await snapshot(channel(Self.spawns(24), page: nil), largest: AnyView(channel(Self.spawns(24), page: nil, ask: false)), model: model, dir: dir, name: "24-folded", window: scene)
        try await snapshot(channel(Self.spawns(24), page: 0), largest: AnyView(channel(Self.spawns(24), page: 0, ask: false)), model: model, dir: dir, name: "24-page1", window: scene)
        try await snapshot(channel(Self.spawns(24), page: 2), largest: AnyView(channel(Self.spawns(24), page: 2, ask: false)), model: model, dir: dir, name: "24-page3", window: scene)
        try await snapshot(threadRoot(Self.spawns(1)[0]), model: model, dir: dir, name: "thread-root", window: scene)
    }
}
