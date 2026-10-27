import SwiftUI
import XCTest
@testable import MessageBoard

/// Settings' pages (thread 649 [9176]): every setting on one page, found by search, opened by a link, and on the
/// Mac each row a stop in the order it's drawn.
@MainActor
final class SettingsPagesTests: XCTestCase {
    func testPagesAreTheAccountThenTheGroups() {
        XCTAssertEqual(SettingsPage.all.first, .account)
        XCTAssertEqual(Set(SettingsPage.all), Set(SettingsPage.allCases.filter(\.shown)))
        // Keys needs a keyboard's keys: the iPad shows it, the iPhone doesn't
        XCTAssertEqual(SettingsPage.keys.shown, UIDevice.current.userInterfaceIdiom == .pad)
        XCTAssertEqual(SettingsPage.groups.flatMap { $0 }.count + 1, SettingsPage.allCases.count, "every page in a group")
    }

    func testEveryItemIsOnItsPageOnce() {
        let ids = SettingsItem.all.map(\.id)
        XCTAssertEqual(ids.count, Set(ids).count, "an id twice")
        for item in SettingsItem.all {
            XCTAssertTrue(item.id.hasPrefix(item.page.rawValue + "."), "\(item.id) isn't named for \(item.page)")
        }
        for page in SettingsPage.allCases {
            XCTAssertFalse(SettingsItem.all.filter { $0.page == page }.isEmpty, "\(page) has nothing to find")
        }
    }

    func testSearchFindsByTitleWordsAndKey() {
        XCTAssertEqual(SettingsItem.search("vig").first, .vignette)
        XCTAssertEqual(SettingsItem.search("app.links.open").first, .links)
        XCTAssertEqual(SettingsItem.search("browser").first, .links)
        XCTAssertEqual(SettingsItem.search("Pair").first, .pair)
        XCTAssertEqual(SettingsItem.search("qr").first, .pair)
        XCTAssertEqual(SettingsItem.search("machine keys").first, .machineKeys)
        XCTAssertTrue(SettingsItem.search("dark").contains(.theme))
        XCTAssertTrue(SettingsItem.search("terminal opacity").contains(.terminalOpacity))
        XCTAssertTrue(SettingsItem.search("zzzz").isEmpty)
        XCTAssertTrue(SettingsItem.search("  ").isEmpty)
        // what this device doesn't show isn't found: the Mac's zoom and terminal app on an iPhone
        XCTAssertFalse(SettingsItem.search("zoom").contains(.zoom))
        XCTAssertFalse(SettingsItem.search("ghostty").contains(.terminalApp))
    }

    func testLinksOpenAPageAndARow() throws {
        func open(_ s: String) -> (SettingsPage, String?)? { SettingsNav.link(URL(string: s)!) }
        let vignette = try XCTUnwrap(open("pointman://settings/appearance#appearance.vignette"))
        XCTAssertEqual(vignette.0, .appearance)
        XCTAssertEqual(vignette.1, "appearance.vignette")
        XCTAssertEqual(open("messageboard://settings")?.0, .general)
        XCTAssertEqual(open("pointman://settings/machines")?.0, .security)
        XCTAssertEqual(open("pointman://settings/devices")?.0, .account)
        XCTAssertNil(open("pointman://settings/nowhere"))
        XCTAssertNil(open("https://james.pointman.network/settings/appearance"))
        XCTAssertNil(open("pointman://thread/649"))
        let back = try XCTUnwrap(SettingsNav.link(SettingsNav.link(.security, item: "security.vault")))
        XCTAssertEqual(back.0, .security)
        XCTAssertEqual(back.1, "security.vault")
    }

    func testStopsGoInTheOrderTheyreDrawn() {
        let order = SettingStopOrder()
        order.set("c", CGPoint(x: 20, y: 300))
        order.set("a", CGPoint(x: 20, y: 100))
        order.set("b2", CGPoint(x: 200, y: 200))
        order.set("b1", CGPoint(x: 20, y: 201))      // the same row, a point lower: left to right
        XCTAssertEqual(order.ids, ["a", "b1", "b2", "c"])
        XCTAssertEqual(order.next(after: nil, by: 1), "a")
        XCTAssertEqual(order.next(after: nil, by: -1), "c")
        XCTAssertEqual(order.next(after: "b1", by: 1), "b2")
        XCTAssertNil(order.next(after: "c", by: 1), "the page's end")
        order.set("b2", nil)
        XCTAssertEqual(order.next(after: "b1", by: 1), "c", "a stop that went away isn't one")
    }

    func testVignetteStepsByFivePercent() {
        XCTAssertEqual(VignetteRow.stepped(0, by: 1), 0.05)
        XCTAssertEqual(VignetteRow.stepped(0, by: -1), 0)
        XCTAssertEqual(VignetteRow.stepped(0.98, by: 1), 1)
        XCTAssertEqual(VignetteRow.stepped(0.333, by: 0), 0.33)
    }

    /// Settings' list and each page, as PNGs in SETTINGS_PROOF_DIR (TEST_RUNNER_SETTINGS_PROOF_DIR), light and dark.
    /// Skipped without it.
    func testRenderSettings() async throws {
        guard let dir = ProcessInfo.processInfo.environment["SETTINGS_PROOF_DIR"].map({ URL(fileURLWithPath: $0) }) else {
            throw XCTSkip("SETTINGS_PROOF_DIR not set")
        }
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        // a board that isn't there (.invalid never resolves): its pages show as when you're signed in, loading
        let model = AppModel(api: API(baseURL: URL(string: "https://board.invalid")!, token: ""))
        model.me = try API.decoder.decode(Member.self, from: JSONSerialization.data(withJSONObject:
            ["id": 9, "handle": "james", "name": "James Briggs", "kind": "human"]))
        model.config = AppConfig(version: 3, values: [AppConfig.opacityKey: .number(0.9), AppConfig.vignetteKey: .number(0.2)],
                                 device: "iphone", from: [AppConfig.opacityKey: "app.mobile.toml"])
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        let window = UIWindow(windowScene: scene)
        window.windowLevel = .alert + 1
        window.makeKeyAndVisible()
        defer { window.isHidden = true }
        let nav = SettingsNav.shared
        for style in [UIUserInterfaceStyle.light, .dark] {
            window.overrideUserInterfaceStyle = style
            let name = style == .dark ? "dark" : "light"
            for page in [nil] + SettingsPage.all.map(Optional.some) {
                nav.path = page.map { [$0] } ?? []
                window.rootViewController = UIHostingController(rootView: SettingsView().environment(model))
                try await Task.sleep(for: .seconds(1.2))
                let image = UIGraphicsImageRenderer(bounds: window.bounds).image { _ in
                    window.drawHierarchy(in: window.bounds, afterScreenUpdates: true)
                }
                let url = dir.appendingPathComponent("settings-\(page?.rawValue ?? "root")-\(name).png")
                try XCTUnwrap(image.pngData()).write(to: url)
                print("render:", url.path)
            }
        }
        nav.path = []
    }

    // MARK: Traces kept for (MB-680)

    /// The choices as words, a number core holds that isn't one among them, ← and → round the list, and who changes it.
    func testTracesKeptForChoicesAndWho() {
        XCTAssertEqual(TraceKeep.choices.map(TraceKeep.words), ["30 days", "90 days", "1 year", "Forever"])
        XCTAssertEqual(TraceKeep.words(45), "45 days")
        XCTAssertEqual(TraceKeep.choices(with: 90), [30, 90, 365, 0])
        XCTAssertEqual(TraceKeep.choices(with: nil), [30, 90, 365, 0])
        XCTAssertEqual(TraceKeep.choices(with: 45), [30, 45, 90, 365, 0], "another number shows as itself, in its place")
        XCTAssertEqual(TraceKeep.choices(with: 730), [30, 90, 365, 730, 0], "Forever stays last")
        XCTAssertEqual(TraceKeep.stepped(90, by: 1), 365)
        XCTAssertEqual(TraceKeep.stepped(365, by: 1), 0)
        XCTAssertEqual(TraceKeep.stepped(0, by: 1), 0, "→ at Forever stays put: no wrap into the shortest (loupe [23644])")
        XCTAssertEqual(TraceKeep.stepped(30, by: -1), 30, "← at the shortest stays put")
        XCTAssertEqual(TraceKeep.stepped(45, by: 1), 90)
        XCTAssertEqual(TraceKeep.stepped(45, by: -1), 30)
        XCTAssertTrue(TraceKeep.shortens(from: 90, to: 30))
        XCTAssertTrue(TraceKeep.shortens(from: 0, to: 365), "Forever to any number deletes")
        XCTAssertFalse(TraceKeep.shortens(from: 30, to: 90))
        XCTAssertFalse(TraceKeep.shortens(from: 365, to: 0))
        XCTAssertFalse(TraceKeep.shortens(from: 90, to: 90))
        XCTAssertEqual(TraceKeep.ask(30), "Delete agents' run words older than 30 days?")
        XCTAssertEqual(TraceKeep.ask(365), "Delete agents' run words older than 1 year?")
        XCTAssertEqual(["owner", "admin", "member", "guest", "agent", nil].map(TraceKeep.canChange), [true, true, false, false, false, false])
        XCTAssertTrue(TraceKeep.footer(canChange: false).hasSuffix(" The workspace's owners and admins change it."))
        XCTAssertFalse(TraceKeep.footer(canChange: true).contains("owners and admins"))
        XCTAssertEqual(TraceKeep.privacy.absoluteString, "https://pointman.ai/privacy#agents-run-records")
        XCTAssertEqual(SettingsItem.search("traces").first, .traces)
        XCTAssertTrue(SettingsItem.search("retention").contains(.traces))
        XCTAssertEqual(SettingsItem.traces.page, .security)
    }

    /// Core's side: GetWorkspace's traceDays and role, and UpdateWorkspace with traceDays given, 0 (Forever) as itself.
    func testTracesKeptForReadsAndChangesCore() async throws {
        let api = API(baseURL: URL(string: "https://board.invalid")!, token: "mb_tracekeep")
        let sent = Locked<[String]>([])
        let days = Locked<Int>(90)
        BoardV1.answer(api, with: Recorder { method, path, body in
            guard path == Typed.v1("/workspaces/ws_1") else { return (404, #"{"error": {"code": "not_found", "message": "Not Found"}}"#) }
            if method == "PATCH" {
                sent.withLock { $0.append(body) }
                let given = (try? JSONSerialization.jsonObject(with: Data(body.utf8))) as? [String: Any]
                days.withLock { $0 = (given?["changes"] as? [String: Any])?["traceDays"] as? Int ?? $0 }
            }
            let now = days.withLock { $0 }
            return (200, #"{"workspace": {"id": {"value": "ws_1"}, "slug": "aurelio", "name": "Aurelio", "role": "ROLE_ADMIN", "traceDays": \#(now)}}"#)
        })
        let v1 = BoardV1(api)
        let read = try await v1.workspaceSettings("ws_1")
        XCTAssertEqual(read.traceDays, 90)
        XCTAssertEqual(BoardV1.word(read.role, "ROLE_"), "admin")
        let forever = try await v1.setTraceDays(0, in: "ws_1")
        XCTAssertEqual(forever.traceDays, 0)
        let year = try await v1.setTraceDays(365, in: "ws_1")
        XCTAssertEqual(year.traceDays, 365)
        XCTAssertEqual(sent.withLock { $0 }, [#"{"changes":{"traceDays":0}}"#, #"{"changes":{"traceDays":365}}"#])
    }

    /// A shorter time deletes words for good (loupe, thread 23172 [23644]): it asks first and sends nothing until it's
    /// confirmed; Cancel sends nothing; a longer one goes at once.
    func testTracesKeptForAsksBeforeShortening() async throws {
        let api = API(baseURL: URL(string: "https://board.invalid")!, token: "mb_tracekeep_ask")
        let sent = Locked<[String]>([])
        let days = Locked<Int>(90)
        BoardV1.answer(api, with: Recorder { method, path, body in
            if method == "GET", path == Typed.mePath { return (200, String(decoding: Typed.json(Typed.me(9, role: "owner", ws: 1)), as: UTF8.self)) }
            guard path == Typed.v1("/workspaces/ws_1") else { return (404, #"{"error": {"code": "not_found", "message": "Not Found"}}"#) }
            if method == "PATCH" {
                sent.withLock { $0.append(body) }
                let given = (try? JSONSerialization.jsonObject(with: Data(body.utf8))) as? [String: Any]
                days.withLock { $0 = (given?["changes"] as? [String: Any])?["traceDays"] as? Int ?? $0 }
            }
            let now = days.withLock { $0 }
            return (200, #"{"workspace": {"id": {"value": "ws_1"}, "slug": "aurelio", "name": "Aurelio", "role": "ROLE_OWNER", "traceDays": \#(now)}}"#)
        })
        let model = AppModel(api: api)
        let keep = TraceKeepState()
        await keep.load(api, model: model)
        XCTAssertEqual(keep.days, 90)
        await keep.pick(30, api: api, model: model)
        XCTAssertEqual(keep.asking, 30, "shorter: it asks")
        XCTAssertEqual(sent.withLock { $0 }, [], "and sends nothing yet")
        keep.asking = nil                                               // Cancel
        XCTAssertEqual(sent.withLock { $0 }, [])
        XCTAssertEqual(keep.days, 90)
        await keep.pick(30, api: api, model: model)
        keep.asking = nil                                               // the alert closing, before its task runs
        await keep.confirm(30, api: api, model: model)
        XCTAssertEqual(sent.withLock { $0 }, [#"{"changes":{"traceDays":30}}"#], "confirmed: sent, though closing cleared asking")
        XCTAssertEqual(keep.days, 30)
        XCTAssertNil(keep.asking)
        await keep.pick(0, api: api, model: model)
        XCTAssertNil(keep.asking, "longer: no question")
        XCTAssertEqual(sent.withLock { $0 }.last, #"{"changes":{"traceDays":0}}"#)
    }

    /// Privacy & Security › Traces kept for, as an owner (the picker) and a member (read-only, saying who changes it),
    /// by day and by night: PNGs in SETTINGS_PROOF_DIR (TEST_RUNNER_SETTINGS_PROOF_DIR). Skipped without it.
    func testRenderTracesKeptFor() async throws {
        guard let dir = ProcessInfo.processInfo.environment["SETTINGS_PROOF_DIR"].map({ URL(fileURLWithPath: $0) }) else {
            throw XCTSkip("SETTINGS_PROOF_DIR not set")
        }
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        let model = AppModel()                                         // no board: the section shows what it's given
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        let window = UIWindow(windowScene: scene)
        window.windowLevel = .alert + 1
        window.makeKeyAndVisible()
        defer { window.isHidden = true }
        for (who, role, days) in [("owner", "ROLE_OWNER", 90), ("member", "ROLE_MEMBER", 0)] {
            let ws = Components.Schemas.Workspace(id: .init(value: "ws_1"), name: "Aurelio", role: role, slug: "aurelio", traceDays: Int32(days))
            for style in [UIUserInterfaceStyle.light, .dark] {
                window.overrideUserInterfaceStyle = style
                window.rootViewController = UIHostingController(rootView: NavigationStack {
                    Form { TraceKeepSection(workspace: ws) }.navigationTitle("Privacy & Security")
                }.environment(model))
                try await Task.sleep(for: .seconds(1))
                let image = UIGraphicsImageRenderer(bounds: window.bounds).image { _ in
                    window.drawHierarchy(in: window.bounds, afterScreenUpdates: true)
                }
                let url = dir.appendingPathComponent("traces-kept-\(who)-\(style == .dark ? "night" : "day").png")
                try XCTUnwrap(image.pngData()).write(to: url)
                print("render:", url.path)
            }
        }
    }
}
