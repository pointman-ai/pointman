import SwiftUI
import XCTest
@testable import Message_Board

/// Settings › Appearance's themes by keyboard (MB-380; James, 5179 [5994]; configurate's review, 5827 [6372];
/// the grid, settingsux's proposal, 649 [9171]): real key presses in a window, on settings of the test's own
/// (never the app's).
@MainActor
final class ThemeKeysTests: XCTestCase {
    func testArrowsAndReturnPickThemes() async throws {
        let name = "theme-keys-\(UUID().uuidString)"
        let defaults = try XCTUnwrap(UserDefaults(suiteName: name))
        defer { defaults.removePersistentDomain(forName: name) }
        let window = NSWindow(contentRect: NSRect(x: -6000, y: 0, width: 720, height: 1000), styleMask: [.titled],
                              backing: .buffered, defer: false)
        window.contentView = NSHostingView(rootView: Form { ThemeSettings(style: .grid) }.formStyle(.grouped)
            .environment(AppModel()).defaultAppStorage(defaults))
        window.makeKeyAndOrderFront(nil)
        defer { window.orderOut(nil) }
        try await Task.sleep(for: .milliseconds(600))

        func press(_ code: UInt16, _ characters: String) async throws {
            let arrow: NSEvent.ModifierFlags = (123...126).contains(code) ? [.function, .numericPad] : []
            for type in [NSEvent.EventType.keyDown, .keyUp] {
                let event = try XCTUnwrap(NSEvent.keyEvent(with: type, location: .zero, modifierFlags: arrow, timestamp: ProcessInfo.processInfo.systemUptime,
                                                           windowNumber: window.windowNumber, context: nil, characters: characters,
                                                           charactersIgnoringModifiers: characters, isARepeat: false, keyCode: code))
                window.sendEvent(event)
            }
            try await Task.sleep(for: .milliseconds(200))
        }
        let down = { try await press(125, "\u{F701}") }
        let up = { try await press(126, "\u{F700}") }
        let right = { try await press(124, "\u{F703}") }
        let enter = { try await press(36, "\r") }
        let grid = ThemeEntry.grid(ThemeRegistry.shared)

        // the keys start on the theme in use (Automatic: nothing picked yet); → is Pointman, which picks its first
        try await right()
        try await enter()
        XCTAssertEqual(defaults.string(forKey: Look.key), "night", "Pointman's first")
        try await down()                                   // a row down, the same column
        try await enter()
        XCTAssertEqual(defaults.string(forKey: Look.key), grid[9].id)
        try await up()
        try await right()                                  // Catppuccin
        try await enter()
        XCTAssertEqual(defaults.string(forKey: Look.key), "catppuccin-latte")
        try await up()                                     // off the top: its flavour
        try await right()
        XCTAssertEqual(defaults.string(forKey: Look.key), "catppuccin-frappe")
        try await down()                                   // back to the family picked, then past Dawn and Pulse and
        for _ in 0..<3 { try await right() }               // the locked Dusk, Aurora and Loft: Hackerman
        try await enter()
        XCTAssertEqual(defaults.string(forKey: Look.key), "hackerman")
    }
}
