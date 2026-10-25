import SwiftUI
#if os(macOS)
import AppKit
#endif

/// Where Settings is: the Mac window's page (kept, so ⌘, opens on it again), the iPhone's and iPad's pages
/// pushed, and a setting to land on once its page shows (a search's pick, a link's `#item`). Links open it:
/// `pointman://settings/<page>[#<item>]`, as Keyboard Shortcuts' Change Keys… and Machines' "waiting for
/// approval" do.
@MainActor @Observable
final class SettingsNav {
    static let shared = SettingsNav()
    /// the Mac's page, kept between launches (ios/settings.toml). The tests run inside the app, with its settings:
    /// they keep theirs under a key of their own, and never open on the page you left
    static let pageKey = NSClassFromString("XCTestCase") == nil ? "settingsPage" : "settingsPage.tests"

    var page: SettingsPage {
        didSet {
            guard page != oldValue else { return }
            UserDefaults.standard.set(page.rawValue, forKey: Self.pageKey)
            form = false                                 // a page's form goes with it
            typing = false
            formKeys = nil
        }
    }
    /// the item to land on once its page shows, then nil
    var target: String?
    /// iOS: Settings is showing (the sheet from the gear)
    var shown = false
    /// iOS: the pages pushed over the list
    var path: [SettingsPage] = []
    /// The Mac: where the keys are, "search", "pages" or a row's stop (nil: nowhere of Settings'), for the hints
    /// and keys-smoke
    var keysAt: String?
    /// The Mac: a field on the page has the keys (MCP servers' form), so the hints say how to leave it
    var typing = false
    /// The Mac: a form is open on the page (MCP servers' Add or Edit), where Esc cancels and ⌘Return saves
    var form = false
    /// The Mac: that form's own keys (Esc cancels, ⌘Return saves), which the window asks first
    @ObservationIgnored var formKeys: ((KeyPress) -> KeyPress.Result)?

    init() {
        page = UserDefaults.standard.string(forKey: Self.pageKey).flatMap(SettingsPage.init(rawValue:)) ?? .general
    }

    /// Opens Settings on `page`, at `item` if given.
    func open(_ page: SettingsPage, item: String? = nil) {
        let page = page.shown ? page : .general
        self.page = page
        target = item
        #if os(macOS)
        NSApp.sendAction(Selector(("showSettingsWindow:")), to: nil, from: nil)
        NSApp.activate()
        #else
        path = [page]
        shown = true
        #endif
    }

    /// Opens a settings link, true if it was one.
    @discardableResult
    func open(_ url: URL) -> Bool {
        guard let (page, item) = Self.link(url) else { return false }
        open(page, item: item)
        return true
    }

    /// `pointman://settings/appearance#appearance.vignette`: the page (General for none) and the item, or nil
    /// for a link that isn't Settings'.
    nonisolated static func link(_ url: URL) -> (SettingsPage, String?)? {
        guard AppModel.schemes.contains(url.scheme?.lowercased() ?? ""), url.host?.lowercased() == "settings" else { return nil }
        let name = url.pathComponents.first { $0 != "/" } ?? ""
        guard let page = name.isEmpty ? .general : SettingsPage(path: name) else { return nil }
        let item = url.fragment.flatMap { $0.isEmpty ? nil : $0 }
        return (page, item)
    }

    /// The link that opens `page` (at `item`).
    nonisolated static func link(_ page: SettingsPage, item: String? = nil) -> URL {
        URL(string: "pointman://settings/\(page.rawValue)" + (item.map { "#\($0)" } ?? ""))!
    }
}
