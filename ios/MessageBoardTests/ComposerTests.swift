import SwiftUI
import XCTest
@testable import MessageBoard

/// The reply box's suggestions (Support/Commands.swift).
@MainActor
final class ComposerTests: XCTestCase {
    private func height(_ view: some View) -> CGFloat {
        UIHostingController(rootView: view).sizeThatFits(in: CGSize(width: 390, height: 2000)).height
    }

    /// The list of commands is as tall as its rows up to a few, then scrolls: above the keyboard every
    /// command was taller than the room, so the list ran up under the bars and pushed the reply box below
    /// the keyboard (iobugs, channel 7376).
    func testTheCommandListIsAsTallAsItsRowsUpToACap() {
        func list(_ rows: Int) -> some View {
            UpTo(most: 260) { ScrollView { VStack(spacing: 0) { ForEach(0..<rows, id: \.self) { _ in Color.red.frame(height: 50) } } } }
        }
        XCTAssertEqual(height(list(2)), 100, accuracy: 1, "two rows: their own height")
        XCTAssertEqual(height(list(20)), 260, accuracy: 1, "twenty: the cap, then it scrolls")
    }

    /// On a short screen the list fits between the title bar and header (`keep`) and the keyboard, less the reply
    /// box's room, and the keyboard's top is taken in the list's window (MB-1175).
    func testTheCommandListFitsAboveTheKeyboard() {
        // a full-height iPhone (keyboard top 538): the usual cap
        XCTAssertEqual(CommandSuggestions.cap(260, bottom: 530, keyboardTop: 538), 260)
        // the iPhone Duo closed (keyboard top 374): 374 - 56 - 180
        XCTAssertEqual(CommandSuggestions.cap(260, bottom: 460, keyboardTop: 374), 138)
        // drawn higher than the keyboard allows: where it's drawn
        XCTAssertEqual(CommandSuggestions.cap(260, bottom: 300, keyboardTop: 374), 120)
        // never under a row and a half; no keyboard: where it's drawn
        XCTAssertEqual(CommandSuggestions.cap(260, bottom: 900, keyboardTop: 200), 88)
        XCTAssertEqual(CommandSuggestions.cap(260, bottom: 400), 220)
        // a window 100 pt down the screen (an iPad's): the keyboard at 700 on the screen is at 600 in it
        let top = KeyboardEdge.top(CGRect(x: 0, y: 700, width: 800, height: 300), windowAt: CGPoint(x: 50, y: 100))
        XCTAssertEqual(top, 600)
        XCTAssertEqual(CommandSuggestions.cap(260, bottom: 700, keyboardTop: top), 260)
        // a window 300 pt down: the keyboard at 700 on the screen is at 400 in it, so the list gets 400 - 56 - 180
        let lower = KeyboardEdge.top(CGRect(x: 0, y: 700, width: 800, height: 300), windowAt: CGPoint(x: 0, y: 300))
        XCTAssertEqual(CommandSuggestions.cap(260, bottom: 700, keyboardTop: lower), 164)
    }
}
