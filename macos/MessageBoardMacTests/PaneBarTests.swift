import XCTest
import SwiftUI
import CryptoKit
@testable import Message_Board

/// James, 4841 [5719]: a terminal panel is the terminal, with no live box, and the panels' bar follows
/// `app.panes.bar`. Drawn off screen, an Inbox panel beside a terminal one, with the bar always there
/// and on hover (the pointer elsewhere); the renders go to the log (logPNG).
@MainActor
final class PaneBarTests: XCTestCase {
    override func setUp() { UserDefaults.standard.removeObject(forKey: Panels.key) }
    override func tearDown() { UserDefaults.standard.removeObject(forKey: Panels.key) }

    private func render(_ bar: AppConfig.Bar) async throws {
        let model = AppModel()
        model.config = AppConfig(version: 1, values: [AppConfig.barKey: .string(bar.rawValue)])
        let session = TerminalSession(.shell(on: "nixos", in: nil), cipher: TermCipher(key: SymmetricKey(data: Data(0..<32))))
        model.terminals = [session]
        let nav = Navigator()
        nav.panels.set(nav.panels.tree.leaves[0].id, content: PanelContent(kind: .inbox))
        nav.panels.split(.h, content: PanelContent(kind: .terminal, session: session.id.uuidString))
        XCTAssertEqual(nav.panels.count, 2)

        let window = NSWindow(contentRect: NSRect(x: -6000, y: 0, width: 900, height: 480), styleMask: [.borderless],
                              backing: .buffered, defer: false)
        let host = NSHostingView(rootView: PanelsView().environment(model).environment(nav)
            .background(Color(nsColor: .windowBackgroundColor)).frame(width: 900, height: 480))
        window.contentView = host
        window.orderFront(nil)
        defer { window.orderOut(nil) }
        for _ in 0..<20 {
            try await Task.sleep(for: .milliseconds(50))
            host.layoutSubtreeIfNeeded()
        }
        if let rep = host.bitmapImageRepForCachingDisplay(in: host.bounds) {
            host.cacheDisplay(in: host.bounds, to: rep)
            if let jpg = rep.representation(using: .jpeg, properties: [.compressionFactor: 0.85]) { logPNG("panebar-\(bar.rawValue)", jpg) }
        }
    }

    func testTheBarAlwaysThere() async throws { try await render(.always) }

    func testTheBarOnHoverWithThePointerAway() async throws { try await render(.hover) }
}

/// What a press in a panel's top band is (MB-645; PanelPickup): held to pick the panel up, or the views' at once. Two
/// panels side by side, their frames as PanelsView reports them, presses posted nowhere: only read.
@MainActor
final class PanelPickupTests: XCTestCase {
    private var window: NSWindow!
    private var kept: [UUID: CGRect] = [:]

    override func setUp() {
        UserDefaults.standard.removeObject(forKey: Panels.key)
        window = NSWindow(contentRect: NSRect(x: -9000, y: 0, width: 812, height: 600), styleMask: [.borderless], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        kept = PanelKeys.frames
    }

    override func tearDown() {
        PanelKeys.frames = kept
        PanelPickup.controls = [:]
        window.close()
        UserDefaults.standard.removeObject(forKey: Panels.key)
    }

    /// Two panels, a thread's and Pinned beside it, at 0…400 and 406…812, from the window's top.
    private func two() -> (Panels, left: UUID, right: UUID) {
        let panels = Panels()
        panels.show(thread: 1)
        panels.split(.h, content: .list(.pinned))
        let left = panels.tree.leaves[0].id, right = panels.tree.leaves[1].id
        PanelKeys.frames = [left: CGRect(x: 0, y: 0, width: 400, height: 600), right: CGRect(x: 406, y: 0, width: 406, height: 600)]
        return (panels, left, right)
    }

    /// A press at a point from the window's top left.
    private func press(_ x: CGFloat, _ y: CGFloat, _ flags: NSEvent.ModifierFlags = [], _ type: NSEvent.EventType = .leftMouseDown) -> NSEvent {
        NSEvent.mouseEvent(with: type, location: NSPoint(x: x, y: 600 - y), modifierFlags: flags, timestamp: 0,
                           windowNumber: window.windowNumber, context: nil, eventNumber: 1, clickCount: 1, pressure: 1)!
    }

    func testAPlainPressInTheTopBandIsTheirs() {
        let (panels, left, right) = two()
        XCTAssertEqual(PanelPickup.pickable(press(100, 12), panels: panels), left)
        XCTAssertEqual(PanelPickup.pickable(press(600, 29), panels: panels), right)
        XCTAssertNil(PanelPickup.pickable(press(600, 31), panels: panels), "below the band: the content's")
        XCTAssertNil(PanelPickup.pickable(press(403, 12), panels: panels), "between them")
    }

    func testOnlyAPlainLeftPressIsHeld() {
        let (panels, _, _) = two()
        for flags: NSEvent.ModifierFlags in [.option, .command, .control, .shift] {
            XCTAssertNil(PanelPickup.pickable(press(100, 12, flags), panels: panels), "\(flags)")
        }
        XCTAssertNil(PanelPickup.pickable(press(100, 12, [], .rightMouseDown), panels: panels))
        XCTAssertNil(PanelPickup.pickable(press(100, 12, [], .otherMouseDown), panels: panels))
    }

    func testNothingIsHeldWhileNothingCanMove() {
        let (panels, left, _) = two()
        panels.focus(left)
        panels.toggleZoom()
        XCTAssertNil(PanelPickup.pickable(press(100, 12), panels: panels), "zoomed")
        panels.toggleZoom()
        XCTAssertNotNil(PanelPickup.pickable(press(100, 12), panels: panels))
        UserDefaults.standard.removeObject(forKey: Panels.key)             // the two above were saved
        let one = Panels()
        one.show(thread: 1)
        XCTAssertNil(PanelPickup.pickable(press(100, 12), panels: one), "one panel")
    }

    func testTheStripsButtonsAreTheirOwn() {
        let (panels, _, right) = two()
        PanelPickup.controls[right] = CGRect(x: 300, y: 3, width: 100, height: 24)     // from the panel's top left
        let kept = PanelPickup.bar
        defer { PanelPickup.bar = kept }
        PanelPickup.bar = .always
        XCTAssertNil(PanelPickup.pickable(press(406 + 350, 12), panels: panels))
        XCTAssertEqual(PanelPickup.pickable(press(406 + 250, 12), panels: panels), right)
        PanelPickup.bar = .hidden
        XCTAssertEqual(PanelPickup.pickable(press(406 + 350, 12), panels: panels), right, "no strip: its place is the band's")
    }

    func testWhatActsOnAPressIsntHeld() {
        let label = NSTextField(labelWithString: "Pins")
        label.isSelectable = true
        let reading = NSTextView(), typing = NSTextView()
        reading.isEditable = false
        let inButton = NSView(), button = NSButton(title: "Go", target: nil, action: nil)
        button.addSubview(inButton)
        for (view, takes) in [(NSPopUpButton(), true), (NSSegmentedControl(), true), (NSButton(), true), (NSSlider(), true),
                              (NSTextField(string: "a field"), true), (typing, true), (inButton, true),
                              (label, false), (reading, false), (NSTableView(), false), (NSView(), false)] as [(NSView, Bool)] {
            XCTAssertEqual(PanelPickup.takesPress(view), takes, "\(type(of: view))")
        }
        XCTAssertFalse(PanelPickup.takesPress(nil))
    }
}
