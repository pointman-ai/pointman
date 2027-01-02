import SwiftUI
import XCTest
@testable import MessageBoard

/// James's rule (channel 7945 [7955]): Today keeps its look now that it's made of sections of blocks. The same
/// day drawn as Today drew it before (TodayBefore.swift, main 01a9c587) and as it draws core's sections now
/// must match pixel for pixel: light and dark, an iPhone's width and an iPad's (on the Mac, its window's),
/// and the default and largest text sizes. Each pair is written as PNGs ("look: …" names the folder), with
/// one more of Today with todos, which it didn't have before. Shared with the Mac.
@MainActor
final class TodayLookTests: XCTestCase {
    private let now = Date().timeIntervalSince1970

    private func decode<T: Decodable>(_ type: T.Type, _ json: [String: Any]) throws -> T {
        try API.decoder.decode(T.self, from: JSONSerialization.data(withJSONObject: json))
    }

    private func member(_ id: Int, _ handle: String, _ name: String, kind: String = "agent") -> [String: Any] {
        ["id": id, "handle": handle, "name": name, "kind": kind]
    }

    private func message(_ id: Int, by author: [String: Any], _ body: String, ago: Double, channel: Int = 649,
                         decision: [String: Any]? = nil) -> [String: Any] {
        var m: [String: Any] = ["id": id, "channel_id": channel, "author": author, "body": body,
                                "kind": "message", "meta": [:], "created_at": now - ago, "deleted": false,
                                "attachments": [], "attachment_count": 0, "reactions": [],
                                "mentions": []]
        if let decision { m["decision"] = decision }
        return m
    }

    private lazy var james = member(9, "james", "James", kind: "human")
    private lazy var shipwright = member(3, "shipwright", "Shipwright")
    private lazy var boardsmith = member(4, "boardsmith", "Boardsmith")
    private lazy var loupe = member(5, "loupe", "Loupe")

    private func model() throws -> AppModel {
        let model = AppModel()
        model.me = try decode(Member.self, james)
        model.members = try [james, shipwright, boardsmith, loupe].map { try decode(Member.self, $0) }
        Directory.shared.learn(members: model.members)
        model.channels = []
        return model
    }

    /// A busy day: four things waiting on you (three show), two agents at work of five today, a machine of two
    /// online, and seven things done (five show, then "Show all 7").
    private func busy() throws -> TodayStateBefore {
        func run(_ id: Int, _ handle: String, _ status: String, ago: Double) throws -> AgentRun {
            try decode(AgentRun.self, ["id": id, "handle": handle, "name": handle.capitalized, "status": status, "started_at": now - ago])
        }
        func need(_ kind: String, _ id: Int, by: [String: Any], _ body: String, ago: Double, channel: (Int, String),
                  kind channelKind: String = "channel", decision: [String: Any]? = nil) throws -> NeedsYouItem {
            try decode(NeedsYouItem.self, ["kind": kind, "message": message(id, by: by, body, ago: ago, channel: channel.0, decision: decision),
                                           "channel": ["id": channel.0, "title": channel.1, "kind": channelKind]])
        }
        func task(_ ref: String, _ title: String, owner: String?, ago: Double) throws -> BoardV1.Item {
            BoardV1.Item(id: "item_\(ref)", level: "task", kind: "task", title: title, state: "Done", category: "done", ref: ref,
                         closedAt: Date(timeIntervalSince1970: now - ago), ownerRef: owner.map(ItemRef.init))
        }
        let decision: [String: Any] = ["options": ["FLUX on this Mac", "OpenAI gpt-image-1", "Gemini image"], "pick": 1,
                                       "for": [9], "asker": "boardsmith", "status": "open"]
        let needs = try [
            need("decision", 1201, by: boardsmith, "@james which image generator for avatars?", ago: 600, channel: (649, "UI/UX"), decision: decision),
            need("request", 1202, by: shipwright, "@james please restart the node on **mac-m4** when you can", ago: 1320, channel: (868, "Architecture")),
            need("question", 1203, by: loupe, "Should Today's todos carry over to tomorrow?", ago: 3000, channel: (7945, "Loupe"), kind: "dm"),
            need("question", 1204, by: shipwright, "@james one more thing", ago: 4000, channel: (868, "Architecture")),
        ]
        func result(_ id: Int, by: [String: Any], _ body: String, ago: Double) throws -> InboxItem {
            try decode(InboxItem.self, ["message": message(id, by: by, body, ago: ago), "why": "mention", "unread": true,
                                        "channel_title": "UI/UX"])
        }
        let results = try [
            result(1301, by: shipwright, "✅ **Inbox keeps Needs you on top** on iPhone, iPad and Mac.", ago: 900),
            result(1302, by: boardsmith, "@james ✅ The stream works in production.\nMore below.", ago: 3600),
            result(1303, by: loupe, "✅ `Today` keeps its look, made of blocks", ago: 5400),
            result(1304, by: shipwright, "**✅ Fixed:** the reply box keeps a draft per channel", ago: 7200),
        ]
        let closed = try [task("MB-410", "Needs you and delivery", owner: "shipwright", ago: 1800),
                          task("MB-399", "Agent profiles, the node's half", owner: "loupe", ago: 6000),
                          task("MB-12", "A task nobody owned", owner: nil, ago: 8000)]
        let working = try [run(1, "shipwright", "running", ago: 840), run(2, "boardsmith", "running", ago: 300)]
        let today = try working + [run(3, "loupe", "done", ago: 5000), run(4, "patchbay", "done", ago: 7000),
                                   run(5, "scene", "done", ago: 9000)]
        return TodayStateBefore(needs: needs, working: working, today: today, machinesOnline: 1, machines: 2,
                                done: TodayStateBefore.results(results, since: now - 86_400), closed: closed)
    }

    // MARK: drawing

    private struct Look {
        let name: String
        let scheme: ColorScheme
        let size: DynamicTypeSize
        let width: CGFloat
    }

    private var looks: [Look] {
        let widths: [(String, CGFloat)] = [("iphone", 402), ("ipad", 1032)]
        return widths.flatMap { device, width in
            [(ColorScheme.light, DynamicTypeSize.large), (.dark, .large), (.light, .accessibility5), (.dark, .accessibility5)].map { scheme, size in
                Look(name: "\(device)-\(scheme == .dark ? "dark" : "light")\(size == .large ? "" : "-largest")", scheme: scheme, size: size, width: width)
            }
        }
    }

    private func image<V: View>(_ view: V, _ look: Look, _ model: AppModel) throws -> CGImage {
        let content = view
            .frame(width: look.width, alignment: .topLeading)
            .background(look.scheme == .dark ? Color.black : Color.white)
            .environment(model)
            .environment(\.colorScheme, look.scheme)
            .dynamicTypeSize(look.size)
        let renderer = ImageRenderer(content: content)
        renderer.scale = 2
        return try XCTUnwrap(renderer.cgImage, "drew nothing")
    }

    private static let folder: URL = {
        let dir = URL(fileURLWithPath: ProcessInfo.processInfo.environment["TODAY_LOOK_DIR"] ?? NSTemporaryDirectory())
            .appending(path: "today-look")
        try? FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        print("look:", dir.path)
        return dir
    }()

    private func write(_ image: CGImage, _ name: String) throws {
        let url = Self.folder.appending(path: "\(name).png")
        try XCTUnwrap(UIImage(cgImage: image).pngData()).write(to: url)
    }

    /// Each pixel, as RGBA bytes.
    private func pixels(_ image: CGImage) -> [UInt8] {
        var bytes = [UInt8](repeating: 0, count: image.width * image.height * 4)
        let context = CGContext(data: &bytes, width: image.width, height: image.height, bitsPerComponent: 8,
                                bytesPerRow: image.width * 4, space: CGColorSpaceCreateDeviceRGB(),
                                bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)
        context?.draw(image, in: CGRect(x: 0, y: 0, width: image.width, height: image.height))
        return bytes
    }

    /// Where two pictures of the same size differ: the box around every pixel that does.
    private func box(_ a: [UInt8], _ b: [UInt8], width: Int) -> String {
        var lo = (x: Int.max, y: Int.max), hi = (x: -1, y: -1)
        for p in 0..<(a.count / 4) where a[p * 4..<p * 4 + 4] != b[p * 4..<p * 4 + 4] {
            let x = p % width, y = p / width
            lo = (min(lo.x, x), min(lo.y, y))
            hi = (max(hi.x, x), max(hi.y, y))
        }
        return "x \(lo.x)–\(hi.x), y \(lo.y)–\(hi.y) from the top left, \(width) px wide"
    }

    /// The same day, before and after, in every look: the same size, and the same in every pixel.
    private func same(_ state: TodayStateBefore, _ name: String) throws {
        let model = try model()
        // Both drawn once and thrown away first (MB-725): on a busy Mac the class's first picture took 27 s, not 1.5, and
        // the busy day's first look then differed in 22-24 bytes, passing on the retry with nothing changed.
        if let first = looks.first {
            _ = try image(TodayContentBefore(state: state, loaded: true, open: { _ in }), first, model)
            _ = try image(TodayContent(page: TodayFake.page(state), order: TodayFake.lookOrder, loaded: true), first, model)
        }
        for look in looks {
            let before = try image(TodayContentBefore(state: state, loaded: true, open: { _ in }), look, model)
            let after = try image(TodayContent(page: TodayFake.page(state), order: TodayFake.lookOrder, loaded: true), look, model)
            try write(before, "\(name)-\(look.name)-before")
            try write(after, "\(name)-\(look.name)-after")
            XCTAssertEqual(after.width, before.width, "\(name) \(look.name): width")
            XCTAssertEqual(after.height, before.height, "\(name) \(look.name): height")
            guard after.width == before.width, after.height == before.height else { continue }
            let a = pixels(after), b = pixels(before)
            guard a != b else { continue }
            let differing = zip(a, b).reduce(0) { $0 + ($1.0 == $1.1 ? 0 : 1) }
            try write(before, "\(name)-\(look.name)-before-differs")      // kept: a retry's pictures replace the others
            try write(after, "\(name)-\(look.name)-after-differs")
            XCTFail("\(name) \(look.name): \(differing) bytes differ, in \(box(a, b, width: after.width))")
        }
    }

    func testABusyDayLooksAsItDid() throws {
        try same(try busy(), "busy")
    }

    func testAQuietDayLooksAsItDid() throws {
        try same(TodayStateBefore(machinesOnline: 2, machines: 2), "quiet")
    }

    func testTodayBeforeAnythingsKnownLooksAsItDid() throws {
        let model = try model()
        for look in looks {
            let before = try image(TodayContentBefore(state: TodayStateBefore(), loaded: false, open: { _ in }), look, model)
            let after = try image(TodayContent(page: .waiting, order: TodayPage.defaultOrder, loaded: false), look, model)
            XCTAssertEqual(pixels(after), pixels(before), "waiting \(look.name)")
        }
    }

    /// Today as the screen draws it, in a window (ImageRenderer can't draw the todos' add field): its title,
    /// its menu, the page read from a core, light and dark, on the simulator it runs on. For the channel.
    func testTodayOnScreen() async throws {
        let model = try model()
        let todos = [TodayFake.todo(1, "Reply to Patchbay about the GitHub pane"), TodayFake.todo(2, "Book the dentist"),
                     TodayFake.todo(3, "Read today.md", done: true)]
        let core = FakeTodayCore(page: TodayFake.page(try busy(), todos: todos))
        model.todayStore.core = { _ in core }
        let device = UIDevice.current.userInterfaceIdiom == .pad ? "ipad" : "iphone"
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        do {
            for style in [UIUserInterfaceStyle.light, .dark] {
                let window = UIWindow(windowScene: scene)
                window.windowLevel = .alert + 1
                window.overrideUserInterfaceStyle = style
                window.rootViewController = UIHostingController(rootView: NavigationStack {
                    TodayView(open: { _ in }, go: { _ in })
                }.environment(model).lookScheme())
                window.makeKeyAndVisible()
                try await Task.sleep(for: .seconds(1.5))
                let image = UIGraphicsImageRenderer(bounds: window.bounds).image { _ in
                    window.drawHierarchy(in: window.bounds, afterScreenUpdates: true)
                }
                window.isHidden = true
                let url = Self.folder.appending(path: "screen-\(device)-\(style == .dark ? "dark" : "light").png")
                try XCTUnwrap(image.pngData()).write(to: url)
            }
        }
        XCTAssertFalse(core.reads.isEmpty, "Today read its page from core")
    }

    /// Today with todos (new, so there's no before): drawn for the channel.
    func testTodayWithTodos() throws {
        let model = try model()
        let todos = [TodayFake.todo(1, "Reply to Patchbay about the GitHub pane"), TodayFake.todo(2, "Book the dentist"),
                     TodayFake.todo(3, "Read today.md", done: true)]
        let page = TodayFake.page(try busy(), todos: todos)
        for look in looks {
            try write(try image(TodayContent(page: page, order: TodayPage.defaultOrder, loaded: true), look, model), "todos-\(look.name)")
        }
    }

    /// The Todos pane (MB-1252), with todos and with none: drawn for the channel.
    func testTheTodosPane() throws {
        let model = try model()
        let todos = [TodayFake.todo(1, "Record the decision doc demo"), TodayFake.todo(2, "Reply to Patchbay about the GitHub pane"),
                     TodayFake.todo(3, "Book the dentist"), TodayFake.todo(4, "Read today.md", done: true)]
        for (name, list) in [("todos-pane", todos), ("todos-pane-none", [])] {
            let page = TodayFake.page(try busy(), todos: list)
            for look in looks { try write(try image(TodosContent(page: page, loaded: true), look, model), "\(name)-\(look.name)") }
        }
    }
}
