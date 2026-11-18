import AppKit
import SwiftUI

// Brand v2's chrome on the Mac (MB-803; loupe, thread 31543 [31754]): the app-wide tint is a theme's `chrome`, which is
// its accent unless it says. Night and Day say: their highlight, white by night and black by day, so toolbar icons, the
// selected row, switches and plain buttons carry no colour, and blue is left to links, unread and working. Another theme
// (Dusk) keeps its accent there. `KEYS_SMOKE_ONLY=chrome` runs just these; with KEYS_SMOKE_SHOTS set, the main window
// with a thread open and Settings' General and Appearance, by night, by day and in Dusk, as chrome-<screen>-<look>.png.

/// A colour as #RRGGBB in sRGB, or "none".
private func hex(_ color: Color?) -> String {
    guard let color, let c = NSColor(color).usingColorSpace(.sRGB) else { return "none" }
    func byte(_ v: CGFloat) -> Int { Int((v * 255).rounded()) }
    return String(format: "#%02X%02X%02X", byte(c.redComponent), byte(c.greenComponent), byte(c.blueComponent))
}

/// The themes' chrome, and with `main` (the main window) and KEYS_SMOKE_SHOTS set, the shots.
@MainActor func chromeChecks(model: AppModel, main: NSWindow?) async {
    let themes = ThemeRegistry.shared
    let night = themes.theme("night"), day = themes.theme("day"), dusk = themes.theme("dusk")
    check("Night's chrome is its highlight, white", hex(night?.hues.chrome) == "#FFFFFF" && hex(night?.hues.highlight) == "#FFFFFF",
          "chrome \(hex(night?.hues.chrome)), highlight \(hex(night?.hues.highlight))")
    check("Day's chrome is its highlight, black", hex(day?.hues.chrome) == "#000000" && hex(day?.hues.highlight) == "#000000",
          "chrome \(hex(day?.hues.chrome)), highlight \(hex(day?.hues.highlight))")
    check("Dusk says no chrome, so its tint stays its accent", dusk != nil && dusk?.hues.chrome == nil,
          "chrome \(hex(dusk?.hues.chrome)), accent \(hex(dusk?.hues.accent))")

    guard let main, ProcessInfo.processInfo.environment["KEYS_SMOKE_SHOTS"] != nil else { return }
    await chromeShoot("main", main)

    let settingsNav = SettingsNav.shared
    let page = settingsNav.page
    let window = SmokeWindow(contentRect: NSRect(x: -9000, y: 100, width: 880, height: 720),
                             styleMask: [.titled, .closable, .fullSizeContentView], backing: .buffered, defer: false)
    window.identifier = NSUserInterfaceItemIdentifier("chrome-settings")      // not "main": PanelKeys leaves it alone
    window.isReleasedWhenClosed = false
    window.contentView = NSHostingView(rootView: SettingsView().environment(model).lookScheme())
    window.orderFrontRegardless()
    window.makeKey()
    for (name, shown) in [("settings-general", SettingsPage.general), ("settings-appearance", .appearance)] {
        settingsNav.page = shown
        await settle(1.2)
        await chromeShoot(name, window)
    }
    settingsNav.page = page
    window.orderOut(nil)
    window.contentView = nil
    main.makeKey()
    await settle(0.4)
}

/// A window by night, by day and in Dusk, into KEYS_SMOKE_SHOTS as `chrome-<name>-<look>.png`.
@MainActor private func chromeShoot(_ name: String, _ window: NSWindow) async {
    guard let shots = ProcessInfo.processInfo.environment["KEYS_SMOKE_SHOTS"] else { return }
    let theme = UserDefaults.standard.string(forKey: Look.key), appearance = window.appearance
    for (look, named) in [("night", NSAppearance.Name.darkAqua), ("day", .aqua), ("dusk", .darkAqua)] {
        UserDefaults.standard.set(look, forKey: Look.key)
        ActiveLook.shared.reload()
        window.appearance = NSAppearance(named: named)
        await settle(0.9)
        let url = URL(fileURLWithPath: shots).appendingPathComponent("chrome-\(name)-\(look).png")
        var written = false
        if let image = capture(window), let dest = CGImageDestinationCreateWithURL(url as CFURL, "public.png" as CFString, 1, nil) {
            CGImageDestinationAddImage(dest, image, nil)
            written = CGImageDestinationFinalize(dest)
        }
        check("chrome: \(name) by \(look) is shot", written, url.lastPathComponent)
    }
    UserDefaults.standard.set(theme, forKey: Look.key)
    ActiveLook.shared.reload()
    window.appearance = appearance
    await settle(0.4)
}
