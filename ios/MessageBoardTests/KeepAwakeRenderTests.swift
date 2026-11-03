import SwiftUI
import XCTest
@testable import MessageBoard

/// The Keep awake page in each state, Light and Dark, at the default and the largest text (MB-782). With
/// KEEPAWAKE_RENDER_DIR (TEST_RUNNER_KEEPAWAKE_RENDER_DIR) set, each goes there as <device>-awake-<state>-<look>.png, and
/// the machines list with its marks as <device>-awake-list-<look>.png.
@MainActor
final class KeepAwakeRenderTests: XCTestCase {
    private func model(_ scene: AwakeScene?) -> AppModel {
        let model = AppModel(api: API(baseURL: URL(string: "https://awake.test")!, token: "mb_renders"))
        model.me = Member(id: 9, handle: scene?.me ?? "james", name: "James", kind: "human", description: nil, lastSeen: nil, wake: nil)
        model.machineApprovers = [scene?.node.machine ?? "mac-m4": scene?.approvedBy ?? "james"]
        model.nodes = scene.map { [$0.node] } ?? AwakeFixtures.listNodes
        return model
    }

    /// The too-old machine with its node's update waiting in Upkeep (0.4.2 → 0.4.8), seen by an owner or by a member:
    /// seeded the way the other tests do, through a stand-in health answer
    private func tooOldModel(_ scene: AwakeScene, owner: Bool) async -> AppModel {
        let role = owner ? "ROLE_OWNER" : "ROLE_MEMBER"
        // one token per role: the workspace (and so the role) is cached by token, so a member must not reuse the owner's
        let api = API(baseURL: URL(string: "https://awake.test")!, token: "mb_renders_\(role)")
        BoardV1.answer(api, with: StubTransport { _, path, _ in
            if path.hasSuffix("/me") {
                return (200, Data(#"{"me": {"id": "mem_9", "handle": "james", "name": "James", "kind": "KIND_PERSON", "workspaces": [{"id": "ws_1", "slug": "aurelio", "name": "Aurelio", "role": "\#(role)"}]}}"#.utf8))
            }
            if path.contains("/health") {
                return (200, Data(#"{"health": [{"machine": {"name": "\#(scene.node.machine)"}, "reportedAt": "2026-11-01T16:00:00Z", "parts": [{"id": "node", "kind": "node", "version": "0.4.2", "latest": "0.4.8", "state": "STATE_FAILING", "needs": ["ACTION_UPDATE"]}], "summary": "node 0.4.2 needs an update"}]}"#.utf8))
            }
            return (404, Data(#"{"error": {"code": "not_found", "message": "Not Found"}}"#.utf8))
        })
        let m = AppModel(api: api)
        m.me = Member(id: 9, handle: scene.me, name: "James", kind: "human", description: nil, lastSeen: nil, wake: nil)
        m.machineApprovers = [scene.node.machine: scene.approvedBy]
        m.nodes = [scene.node]
        _ = try? await m.workspaceID(BoardV1(api))
        await m.upkeep.load(api, ws: "ws_1")
        return m
    }

    /// the states whose failure or hint sits under the fold: shown scrolled down to Battery and display
    private static let scrolled: Set<String> = ["failed", "hint", "waits-offline", "waits-online", "failed-other", "off"]
    /// the states also drawn at the largest text size (KEEPAWAKE_LARGEST set)
    private static let largest: Set<String> = ["list", "working", "too-old", "too-old-member"]

    private func scrollToBottom(_ root: UIView) {
        var queue = [root]
        while !queue.isEmpty {
            let v = queue.removeFirst()
            if let scroll = v as? UIScrollView, scroll.contentSize.height > scroll.bounds.height {
                scroll.setContentOffset(CGPoint(x: 0, y: scroll.contentSize.height - scroll.bounds.height + scroll.adjustedContentInset.bottom), animated: false)
                return
            }
            queue += v.subviews
        }
    }

    private func snapshot<V: View>(_ view: V, dir: URL, name: String, window scene: UIWindowScene) async throws {
        let looks: [(String, UIUserInterfaceStyle, DynamicTypeSize)] =
            [("light", .light, .large), ("dark", .dark, .large)] + (ProcessInfo.processInfo.environment["KEEPAWAKE_LARGEST"] != nil && Self.largest.contains(name)
                ? [("light-ax3", .light, .accessibility3), ("dark-ax3", .dark, .accessibility3)] : [])
        let device = UIDevice.current.userInterfaceIdiom == .pad ? "ipad" : "iphone"
        for (look, style, size) in looks {
            let window = UIWindow(windowScene: scene)
            window.windowLevel = .alert + 1
            window.overrideUserInterfaceStyle = style
            window.rootViewController = UIHostingController(rootView: view.dynamicTypeSize(size))
            window.makeKeyAndVisible()
            try await Task.sleep(for: .seconds(1.2))
            if Self.scrolled.contains(name) {
                scrollToBottom(window)
                try await Task.sleep(for: .seconds(0.5))
            }
            let image = UIGraphicsImageRenderer(bounds: window.bounds).image { _ in
                window.drawHierarchy(in: window.bounds, afterScreenUpdates: true)
            }
            window.isHidden = true
            let url = dir.appendingPathComponent("\(device)-awake-\(name)-\(look).png")
            try XCTUnwrap(image.pngData()).write(to: url)
            print("render:", url.path)
        }
    }

    func testRenderKeepAwake() async throws {
        guard let dir = ProcessInfo.processInfo.environment["KEEPAWAKE_RENDER_DIR"].map({ URL(fileURLWithPath: $0) }) else {
            throw XCTSkip("KEEPAWAKE_RENDER_DIR not set")
        }
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        let stub = AwakeBackend(write: { _, _, _, _ in .queued(job: nil) }, reload: { _ in nil }, job: { _ in nil })
        let only = ProcessInfo.processInfo.environment["KEEPAWAKE_SCENES"]?.split(separator: ",").map(String.init)
        let list = model(nil)
        if only?.contains("list") ?? true { try await snapshot(NavigationStack { List { MachineSettingsList() }.navigationTitle("Machines").lookSky() }
                            .environment(list).lookScheme(), dir: dir, name: "list", window: scene) }
        for s in AwakeFixtures.scenes where (only?.contains(s.name) ?? true) && s.name != "until-row" {
            for (name, owner) in s.name == "too-old" ? [("too-old", true), ("too-old-member", false)] : [(s.name, true)] {
            let m = s.name == "too-old" ? await tooOldModel(s, owner: owner) : model(s)
            let editor = AwakeEditor(node: s.node, backend: stub)
            editor.show(phase: s.phase, saving: s.savingPath)
            try await snapshot(NavigationStack { MachineSettingsPage(machine: s.node.machine) }
                                .environment(m).environment(\.awakeEditorSeed, editor).lookScheme(),
                               dir: dir, name: name, window: scene)
            }
        }
    }
}
