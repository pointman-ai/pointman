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
}
