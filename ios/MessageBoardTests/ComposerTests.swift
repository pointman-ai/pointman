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
}
