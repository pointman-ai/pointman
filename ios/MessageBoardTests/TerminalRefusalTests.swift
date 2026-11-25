import SwiftUI
import XCTest
@testable import MessageBoard

/// A shell core won't open shows why, in the iPad's terminal tile as in the phone's sheet (James, channel 1018 [10359]:
/// "it connects but then nothing in the terminal shows": core refused the iPad's open with a 403, an app not paired as
/// a device, and the tile showed only an empty terminal with its cursor).
@MainActor
final class TerminalRefusalTests: XCTestCase {
    static let refusal = "only an app paired as a device can open terminals: pair this one from a device that is (Settings › Apps), or mark it with `pointman core token device <name>` where core runs"

    private func refused() async throws -> TerminalSession {
        let session = TerminalSession(.shell(on: "mac-m4", in: nil), cipher: TermCipher(key: TerminalTests.key))
        session.resized(cols: 80, rows: 24)
        await session.start(socket: { FakeStream() }, open: { _ in
            throw BoardV1.Failure(status: 403, code: "forbidden", message: Self.refusal)
        }, sealedKey: try session.sealedKey(to: TerminalTests.pub))
        return session
    }

    /// Core's own words end the session, not an empty terminal.
    func testARefusedOpenEndsWithCoresWords() async throws {
        let session = try await refused()
        XCTAssertEqual(session.phase, .closed(Self.refusal))
        XCTAssertFalse(session.ended, "nothing ran, so the tile keeps it and shows why")
        XCTAssertEqual(TerminalClosedReason.commands(in: Self.refusal), ["pointman core token device <name>"])
    }

    #if os(iOS)
    /// The iPad's terminal tile, as the refusal leaves it: why, with Open again and Done over the terminal, as a PNG in
    /// TERMINAL_REFUSAL_DIR (TEST_RUNNER_TERMINAL_REFUSAL_DIR) for the channel. Skipped without it.
    func testTheIPadsTileShowsWhy() async throws {
        guard let dir = ProcessInfo.processInfo.environment["TERMINAL_REFUSAL_DIR"] else { throw XCTSkip("TERMINAL_REFUSAL_DIR not set") }
        let session = try await refused()
        let model = AppModel(api: API(baseURL: URL(string: "http://127.0.0.1:9")!, token: ""))
        model.terminals = [session]
        let kept = try XCTUnwrap(UserDefaults(suiteName: "terminal-refusal"))
        kept.removePersistentDomain(forName: "terminal-refusal")
        defer { kept.removePersistentDomain(forName: "terminal-refusal") }
        let tiles = TouchTiles(defaults: kept, key: "tiles")
        tiles.newPane(PanelContent(kind: .terminal, session: session.id.uuidString))
        let panel = try XCTUnwrap(tiles.tree.leaves.first)
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        let window = UIWindow(windowScene: scene)
        window.windowLevel = .alert + 1
        window.rootViewController = UIHostingController(rootView: NavigationStack {
            TerminalTile(panel: panel)
        }.environment(model).environment(tiles).lookScheme())
        window.makeKeyAndVisible()
        defer { window.isHidden = true }
        try await Task.sleep(for: .seconds(1.5))
        let image = UIGraphicsImageRenderer(bounds: window.bounds).image { _ in window.drawHierarchy(in: window.bounds, afterScreenUpdates: true) }
        let url = URL(fileURLWithPath: dir).appendingPathComponent("terminal-refused-ipad.png")
        try XCTUnwrap(image.pngData()).write(to: url)
        print("render:", url.path)
    }
    #endif
}
