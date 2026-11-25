import SwiftUI
import XCTest
@testable import MessageBoard

/// Brand v1 in the apps (James, channel 7991 [8899]; loupe's task [8906]): Today's rings, the loader and
/// dot progress, light and dark, at the default and the largest text sizes. PNGs go to BRAND_RENDER_DIR
/// (TEST_RUNNER_BRAND_RENDER_DIR), else the simulator's tmp folder; each path is printed ("render: …").
/// The loader's frames (brand-loader-frames-…) make its GIF.
@MainActor
final class BrandRenderTests: XCTestCase {
    private let now = Date().timeIntervalSince1970
    private let looks: [(ColorScheme, DynamicTypeSize)] = [(.light, .large), (.dark, .large), (.light, .accessibility3), (.dark, .accessibility3)]

    private var folder: URL {
        let dir = ProcessInfo.processInfo.environment["BRAND_RENDER_DIR"].map { URL(fileURLWithPath: $0) }
            ?? FileManager.default.temporaryDirectory.appendingPathComponent("brand")
        try? FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        return dir
    }

    private func decode<T: Decodable>(_ type: T.Type, _ json: [String: Any]) throws -> T {
        try API.decoder.decode(T.self, from: JSONSerialization.data(withJSONObject: json))
    }

    private func member(_ id: Int, _ handle: String, _ name: String, kind: String = "agent") -> [String: Any] {
        ["id": id, "handle": handle, "name": name, "kind": kind]
    }

    private func message(_ id: Int, by author: [String: Any], _ body: String, ago: Double,
                         decision: [String: Any]? = nil) -> [String: Any] {
        var m: [String: Any] = ["id": id, "channel_id": 3, "thread_id": 649, "author": author, "body": body,
                                "kind": "message", "meta": [:], "created_at": now - ago, "deleted": false,
                                "reply_count": 0, "attachments": [], "attachment_count": 0, "reactions": [],
                                "mentions": []]
        if let decision { m["decision"] = decision }
        return m
    }

    private lazy var james = member(9, "james", "James", kind: "human")
    private lazy var shipwright = member(3, "shipwright", "Shipwright")
    private lazy var boardsmith = member(4, "boardsmith", "Boardsmith")

    private func model() throws -> AppModel {
        let model = AppModel()
        model.me = try decode(Member.self, james)
        model.members = try [james, shipwright, boardsmith].map { try decode(Member.self, $0) }
        Directory.shared.learn(members: model.members)
        model.oldChannels = []
        return model
    }

    private func name(_ base: String, _ scheme: ColorScheme, _ size: DynamicTypeSize) -> String {
        "\(base)-\(scheme == .dark ? "dark" : "light")\(size.isAccessibilitySize ? "-ax3" : "")"
    }

    private func save(_ png: Data?, _ name: String) throws {
        let url = folder.appendingPathComponent("\(name).png")
        try XCTUnwrap(png, name).write(to: url)
        print("render:", url.path)
    }

    /// SwiftUI drawn by ImageRenderer: Canvas and shapes, not UIKit's controls.
    private func render<V: View>(_ base: String, _ view: V, width: CGFloat = 390,
                                 looks: [(ColorScheme, DynamicTypeSize)]? = nil) throws {
        let model = try model()
        for (scheme, size) in looks ?? self.looks {
            let renderer = ImageRenderer(content: view
                .frame(width: width, alignment: .topLeading)
                .background { SkyBackground() }
                .environment(model)
                .environment(\.colorScheme, scheme)
                .dynamicTypeSize(size))
            renderer.scale = 2
            try save(renderer.uiImage?.pngData(), name(base, scheme, size))
        }
    }

    /// A screen as the simulator draws it, UIKit's controls included (ProgressView's spinner).
    private func shoot<V: View>(_ base: String, _ view: V) async throws {
        let model = try model()
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        for (scheme, size) in looks {
            let window = UIWindow(windowScene: scene)
            window.windowLevel = .alert + 1
            window.overrideUserInterfaceStyle = scheme == .dark ? .dark : .light
            window.rootViewController = UIHostingController(rootView: view
                .frame(maxWidth: .infinity, maxHeight: .infinity)
                .background { SkyBackground() }
                .environment(model)
                .dynamicTypeSize(size))
            window.makeKeyAndVisible()
            try await Task.sleep(for: .milliseconds(700))
            let image = UIGraphicsImageRenderer(bounds: window.bounds).image { _ in
                window.drawHierarchy(in: window.bounds, afterScreenUpdates: true)
            }
            window.isHidden = true
            try save(image.pngData(), name(base, scheme, size))
        }
    }

    /// Twelve agents at the top of a channel stay inside the iPhone's width, at the default and the largest text sizes, and
    /// render as presence-12-… (MB-863, James, 1018 [34871]: they ran past the channel's edge).
    func testRenderPresenceRowWithTwelveAgents() throws {
        let present = (1...12).map { i in
            Presence(handle: "agent\(i)", name: "agent\(i)", state: i <= 9 ? "active" : "watching", doing: "reading",
                     working: false, seenAt: now, until: now + 600)
        }
        let model = try model()
        for (scheme, size) in looks {
            let renderer = ImageRenderer(content: PresenceRow(present: present).environment(model)
                .environment(\.colorScheme, scheme).dynamicTypeSize(size))
            renderer.proposedSize = ProposedViewSize(width: 358, height: nil)     // an iPhone's channel, less its margins
            renderer.scale = 2
            let image = try XCTUnwrap(renderer.uiImage)
            XCTAssertLessThanOrEqual(image.size.width, 358.5, "\(scheme) \(size)")
        }
        try render("presence-12", PresenceRow(present: present).padding(16), width: 390)
    }

    /// Today: three rings, what's waiting on you, what's done (RenderTests.testRenderToday's day).
    func testRenderBrandToday() throws {
        func run(_ id: Int, _ handle: String, _ name: String, _ status: String, ago: Double) throws -> AgentRun {
            try decode(AgentRun.self, ["id": id, "handle": handle, "name": name, "status": status, "started_at": now - ago])
        }
        let decision: [String: Any] = ["options": ["FLUX on this Mac", "OpenAI gpt-image-1", "Gemini image"], "pick": 1,
                                       "for": [9], "asker": "boardsmith", "status": "open"]
        let needs = try [
            decode(NeedsYouItem.self, ["kind": "decision",
                                       "message": message(1201, by: boardsmith, "@james which image generator for avatars?",
                                                          ago: 600, decision: decision),
                                       "channel": ["id": 649, "title": "UI/UX"],
                                       "channel": ["id": 3, "name": "board-eng", "kind": "channel"]]),
        ]
        let events = try [
            decode(InboxItem.self, ["message": message(1203, by: shipwright, "✅ **Inbox keeps Needs you on top** on iPhone, iPad and Mac.", ago: 900),
                                    "why": "mention", "unread": true, "thread_id": 649, "thread_title": "UI/UX"]),
        ]
        let working = try [run(1, "shipwright", "Shipwright", "running", ago: 840)]
        let today = try working + [run(3, "loupe", "Loupe", "done", ago: 5000), run(4, "patchbay", "Patchbay", "done", ago: 7000)]
        let state = TodayStateBefore(needs: needs, working: working, today: today, machinesOnline: 2, machines: 3,
                                     done: TodayStateBefore.results(events, since: now - 86_400))
        try render("brand-today", TodayContent(page: TodayFake.page(state), order: TodayFake.lookOrder, loaded: true))
    }

    /// Loading for the first time, as the simulator draws it.
    func testRenderBrandLoading() async throws {
        try await shoot("brand-loading", LoadingView())
    }

    /// Spinners where they sit: a card asking, a retry, a button sending.
    func testRenderBrandInline() async throws {
        try await shoot("brand-inline", VStack(alignment: .leading, spacing: Space.l) {
            HStack(spacing: Space.s) { MarkLoader().controlSize(.small); Text("Asking GitHub…").foregroundStyle(.secondary) }
            HStack(spacing: Space.s) { MarkLoader(); Text("Sending").foregroundStyle(.secondary) }
            Button {} label: { HStack { MarkLoader().controlSize(.small); Text("Retry") } }.buttonStyle(.bordered)
            DotProgress(value: 0.58).frame(width: 200)
        }.padding(Space.xl))
    }

    /// The loader's states and sizes (lit and still is Reduce Motion's), dot progress and the rings.
    func testRenderBrandDots() throws {
        // first, a moment with no light moving: the mark lit and still, as with Reduce Motion
        let moments = [1.45, 0, 0.08, 0.16, 0.32, 0.48, 0.8, 1.2]
        let sheet = VStack(alignment: .leading, spacing: Space.l) {
            ForEach([10, 14, 20, 32, 48] as [CGFloat], id: \.self) { height in
                HStack(spacing: Space.m) {
                    Text("\(Int(height))").font(.caption.monospacedDigit()).foregroundStyle(.secondary).frame(width: 24)
                    ForEach(moments.indices, id: \.self) { i in
                        MarkLoader(height: height, moment: moments[i])
                            .frame(width: max(36, height * 1.4), height: max(height, 20))
                    }
                }
            }
            ForEach([0, 0.58, 1] as [Double], id: \.self) { DotProgress(value: $0) }
            DotProgress(value: 0.4, tone: Tone.warm, dot: 3)
            HStack(spacing: Space.s) {
                ForEach([0, 0.33, 0.67, 1] as [Double], id: \.self) { fill in
                    VStack(spacing: Space.s) {
                        DotRing(fill: fill, tone: Tone.needsYou).frame(width: 72, height: 72)
                        DotRing(fill: fill, tone: Tone.working).frame(width: 72, height: 72)
                        DotRing(fill: fill, tone: Tone.done).frame(width: 72, height: 72)
                    }
                }
            }
        }.padding(Space.l)
        try render("brand-dots", sheet, width: 560, looks: [(.light, .large), (.dark, .large)])
    }

    /// A pane's meters (rota's usage) as levels: only their share lit, in their tone, at 0, 58 and 100% (channel 1018 [9112]).
    func testRenderMeters() throws {
        let sheet = VStack(alignment: .leading, spacing: Space.m) {
            ForEach([(0, Tone.done), (0.58, Tone.warm), (1, Tone.needsYou)] as [(Double, Color)], id: \.0) { level, tone in
                HStack {
                    Text("\(Int(level * 100))%").font(.caption.monospacedDigit()).frame(width: 40, alignment: .leading)
                    DotProgress(value: level, tone: tone, meter: true)
                }
            }
        }.padding(Space.l)
        try render("meters", sheet, width: 420, looks: [(.dark, .large)])
    }

    /// The loader's loop at 30 frames a second, by night and by day, for its GIF.
    func testRenderBrandLoaderFrames() throws {
        for scheme in [ColorScheme.dark, .light] {
            for frame in 0..<48 {
                let renderer = ImageRenderer(content: MarkLoader(height: 96, moment: Double(frame) / 30)
                    .frame(width: 240, height: 200)
                    .background { SkyBackground() }
                    .environment(\.colorScheme, scheme))
                renderer.scale = 2
                let url = folder.appendingPathComponent("brand-loader-frames-\(scheme == .dark ? "dark" : "light")")
                try FileManager.default.createDirectory(at: url, withIntermediateDirectories: true)
                try XCTUnwrap(renderer.uiImage?.pngData()).write(to: url.appendingPathComponent(String(format: "%03d.png", frame)))
            }
        }
        print("render:", folder.path)
    }
}
