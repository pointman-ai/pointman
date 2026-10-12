import SwiftUI
import XCTest
@testable import Message_Board

/// Settings › Theme by keyboard (MB-380; James, 5179 [5994]; configurate's review, 5827 [6372]): real key
/// presses in a window, on settings of the test's own (never the app's).
@MainActor
final class ThemeKeysTests: XCTestCase {
    func testArrowsAndReturnPickThemes() async throws {
        let name = "theme-keys-\(UUID().uuidString)"
        let defaults = try XCTUnwrap(UserDefaults(suiteName: name))
        defer { defaults.removePersistentDomain(forName: name) }
        let window = NSWindow(contentRect: NSRect(x: -6000, y: 0, width: 520, height: 900), styleMask: [.titled],
                              backing: .buffered, defer: false)
        window.contentView = NSHostingView(rootView: Form { ThemeSettings(title: "Theme") }.formStyle(.grouped)
            .environment(AppModel()).defaultAppStorage(defaults))
        window.makeKeyAndOrderFront(nil)
        defer { window.orderOut(nil) }
        try await Task.sleep(for: .milliseconds(600))

        func press(_ code: UInt16, _ characters: String) async throws {
            for type in [NSEvent.EventType.keyDown, .keyUp] {
                let event = try XCTUnwrap(NSEvent.keyEvent(with: type, location: .zero, modifierFlags: [], timestamp: ProcessInfo.processInfo.systemUptime,
                                                           windowNumber: window.windowNumber, context: nil, characters: characters,
                                                           charactersIgnoringModifiers: characters, isARepeat: false, keyCode: code))
                window.sendEvent(event)
            }
            try await Task.sleep(for: .milliseconds(200))
        }
        let down = { try await press(125, "\u{F701}") }
        let enter = { try await press(36, "\r") }

        // the keys start on the theme in use (Automatic: nothing picked yet), then go by day, by night, Pointman
        for _ in 0..<3 { try await down() }
        try await enter()
        XCTAssertEqual(defaults.string(forKey: Look.key), "night", "Pointman's first")
        try await down()                                   // Automatic's pickers have gone: Pointman's own, Day
        try await enter()
        XCTAssertEqual(defaults.string(forKey: Look.key), "day")
        try await down()                                   // Dawn
        try await enter()
        XCTAssertEqual(defaults.string(forKey: Look.key), "dawn")
        try await down()                                   // Pointman's picker has gone: Pulse
        try await enter()
        XCTAssertEqual(defaults.string(forKey: Look.key), "pulse")
        try await down()                                   // past Dusk, Aurora and Loft (locked): Hackerman
        try await enter()
        XCTAssertEqual(defaults.string(forKey: Look.key), "hackerman")
    }
}
