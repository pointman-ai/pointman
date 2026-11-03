import SwiftUI
import XCTest
#if os(macOS)
import AppKit
@testable import Message_Board
#else
import UIKit
@testable import MessageBoard
#endif

/// Remote control of a screen pane's Mac (EXT-60; Panes/PaneControl.swift, PaneControlView.swift; thread 649
/// [18195], [18207]): the grant's signed bytes, each input as it goes on the wire, where a point falls on the
/// picture, moves at most 30 a second, the switch following the node, the keys given back (⌃⌘R, Esc twice) with
/// what's held let go first, the iPad's taps and keys, the Mac's mouse and keys, and the banner's grants. Nothing
/// here reaches the board, the Keychain or another app: inputs go to a stand-in link, never to this Mac.
@MainActor
final class PaneControlTests: XCTestCase {
    final class Sent: PaneLink {
        var frames: [Frame] = []
        func send(_ frame: Frame) { frames.append(frame) }
        /// the input events sent, as sorted JSON
        var events: [String] { frames.compactMap(PaneFrames.eventText) }
    }

    override func tearDown() {
        PaneControl.answerWithin = .seconds(15)
        ControlledHere.shared.machine = { nil }
        for g in ControlledHere.shared.grants { ControlledHere.shared.end(g.pane) }
        super.tearDown()
    }

    /// a screen pane on air, live, its control held until `until` (nil: not controlled)
    func screen(_ link: Sent, ext: String = "screen", until: Double? = nil) -> PaneSession {
        let pane = PaneSession(PaneOpened(id: "pane_31", extension: ext, machine: "air", state: "opening",
                                          video: VideoKey(raw: Data(0..<32), machine: "air")), link: link)
        pane.receive(PaneFrames.opened("pane_31", "video", ["title": "Screen"]))
        if let until { pane.receive(Self.controlled(until: until)) }
        return pane
    }

    /// `controlled` from the node: held until `until` (seconds since 1970) by James's iPad, or nobody, and why.
    static func controlled(_ id: String = "pane_31", until: Double?, reason: String? = nil) -> Frame {
        var c: [String: Any] = [:]
        if let until {
            c["until"] = try? ProtoDates().encode(Date(timeIntervalSince1970: until))
            c["by"] = ["person": ["name": "james"], "device": ["name": "James's iPad"]]
        }
        if let reason { c["reason"] = reason }
        return PaneFrames.ctl(id, "controlled", c)
    }

    var later: TimeInterval { Date().timeIntervalSince1970 + 600 }

    // MARK: - the grant

    /// The §3 envelope's payload (shipwright, [18207]): op, ws, machine, extension, pane, until, ts and nonce,
    /// sorted, no spaces. No open_id: the pane binds it, the nonce stops a replay.
    func testTheGrantIsSigned() throws {
        let payload = try TerminalSigning.paneControlPayload(ext: "screen", pane: "pane_31", machine: "air", ws: "ws_1",
                                                             until: 1_791_803_600, now: Date(timeIntervalSince1970: 1_791_800_000),
                                                             nonce: "000102030405060708090a0b0c0d0e0f")
        XCTAssertEqual(payload, #"{"extension":"screen","machine":"air","nonce":"000102030405060708090a0b0c0d0e0f","op":"pane.control","pane":"pane_31","ts":1791800000,"until":1791803600,"ws":"ws_1"}"#)
        XCTAssertEqual(Array(payload.utf8).count, 165, "these bytes, exactly")
        XCTAssertFalse(payload.contains("open_id"))
        XCTAssertEqual(PaneControl.hour, 3600, "an hour at most: until ≤ ts + 3600")
    }

    /// Only the screen extension's video panes can control their Mac (v1)
    func testOnlyAScreenPaneHasControl() {
        let link = Sent()
        XCTAssertNotNil(screen(link).control)
        XCTAssertNil(screen(link, ext: "cam").control, "a camera has nothing to control")
        let plain = PaneSession(PaneOpened(id: "pane_9", extension: "screen", machine: "air", state: "open"), link: link)
        XCTAssertNil(plain.control, "a screen pane opened on another device has no picture here, and no control")
    }

    // MARK: - inputs on the wire

    func testEachInputAsItGoes() {
        func j(_ e: RemoteEvent) -> String {
            PaneFrames.eventText(Frame(pane: .init(input: e.typed, pane: .init("pane_31")))) ?? ""
        }
        XCTAssertEqual(j(.pointer(x: 0.25, y: 0.5, phase: .move)), #"{"kind":"pointer","phase":"move","x":0.25,"y":0.5}"#)
        XCTAssertEqual(j(.pointer(x: 0.123456, y: 0.987654, phase: .down, button: .left, clicks: 2)),
                       #"{"button":"left","clicks":2,"kind":"pointer","phase":"down","x":0.1235,"y":0.9877}"#, "4 places")
        XCTAssertEqual(j(.pointer(x: 1, y: 0, phase: .up, button: .right, clicks: 1, mods: ["cmd", "shift"])),
                       #"{"button":"right","clicks":1,"kind":"pointer","mods":["cmd","shift"],"phase":"up","x":1,"y":0}"#)
        XCTAssertEqual(j(.scroll(dx: 0, dy: -12.345, x: 0.5, y: 0.5)), #"{"dx":0,"dy":-12.3,"kind":"scroll","x":0.5,"y":0.5}"#)
        XCTAssertEqual(j(.key(code: 0x00, chars: "a", mods: ["cmd"], down: true)), #"{"chars":"a","code":0,"kind":"key","mods":["cmd"],"phase":"down"}"#)
        XCTAssertEqual(j(.key(code: 0x24, chars: "\r", mods: [], down: false)), #"{"chars":"\r","code":36,"kind":"key","mods":[],"phase":"up"}"#)
        XCTAssertEqual(j(.text("héllo ✓")), #"{"kind":"text","text":"héllo ✓"}"#)
        XCTAssertEqual(RemoteMods.names(cmd: true, opt: true, ctrl: true, shift: true), ["cmd", "opt", "ctrl", "shift"], "the design's order")
    }

    /// x and y are 0–1 of the picture, which is aspect-fit: the black beside it is nothing, unless a drag clamps
    func testWhereAPointFallsOnThePicture() throws {
        let view = CGSize(width: 1000, height: 1000), picture = CGSize(width: 1920, height: 1080)
        let r = RemotePicture.rect(in: view, picture: picture)
        XCTAssertEqual(r.minY, 218.75, accuracy: 0.001)
        XCTAssertEqual(r.height, 562.5, accuracy: 0.001)
        let mid = try XCTUnwrap(RemotePicture.point(CGPoint(x: 500, y: 500), in: view, picture: picture))
        XCTAssertEqual(mid.x, 0.5, accuracy: 0.0001)
        XCTAssertEqual(mid.y, 0.5, accuracy: 0.0001)
        let corner = try XCTUnwrap(RemotePicture.point(CGPoint(x: 1000, y: 781.25), in: view, picture: picture))
        XCTAssertEqual(corner.x, 1, accuracy: 0.0001)
        XCTAssertEqual(corner.y, 1, accuracy: 0.0001)
        XCTAssertNil(RemotePicture.point(CGPoint(x: 500, y: 100), in: view, picture: picture), "in the black above it")
        let held = try XCTUnwrap(RemotePicture.point(CGPoint(x: -40, y: 100), in: view, picture: picture, clamped: true))
        XCTAssertEqual(held, CGPoint(x: 0, y: 0), "a drag that leaves it stays at its edge")
        XCTAssertEqual(RemotePicture.pixels(10, in: view, picture: picture), 19.2, accuracy: 0.001, "points over the picture as its pixels")
        XCTAssertNil(RemotePicture.point(CGPoint(x: 1, y: 1), in: view, picture: .zero), "no frame yet: nowhere")
    }

    /// Moves at most 30 a second: one too soon waits, a newer one replaces it, the last always goes; a click goes at
    /// once, after the move it follows; scrolls add up
    func testMovesAtMostThirtyASecond() {
        var sent: [RemoteEvent] = []
        var clock: TimeInterval = 100
        var due: [(TimeInterval, @MainActor () -> Void)] = []
        let pacer = RemotePacer(send: { sent.append($0) }, now: { clock }, later: { wait, run in due.append((clock + wait, run)) })
        pacer.take(.pointer(x: 0.1, y: 0.1, phase: .move))
        XCTAssertEqual(sent.count, 1, "the first goes at once")
        clock += 0.01
        pacer.take(.pointer(x: 0.2, y: 0.2, phase: .move))
        clock += 0.01
        pacer.take(.pointer(x: 0.3, y: 0.3, phase: .move))
        XCTAssertEqual(sent.count, 1, "too soon: waiting")
        XCTAssertEqual(due.count, 1, "one turn asked for")
        XCTAssertEqual(due[0].0, 100 + 1.0 / 30, accuracy: 0.0001)
        clock = due[0].0
        due.removeFirst().1()
        XCTAssertEqual(sent.last, .pointer(x: 0.3, y: 0.3, phase: .move), "the newest, at its turn")
        XCTAssertEqual(sent.count, 2)

        // 3 s of moves every 5 ms: about 30 a second
        sent = []
        for i in 0..<600 {
            clock += 0.005
            while let first = due.first, first.0 <= clock { due.removeFirst(); first.1() }
            pacer.take(.pointer(x: Double(i) / 600, y: 0.5, phase: .move))
        }
        XCTAssertLessThanOrEqual(sent.count, 91)
        XCTAssertGreaterThanOrEqual(sent.count, 80)

        // a click after a waiting move: the move first
        sent = []
        clock += 0.001
        pacer.take(.pointer(x: 0.9, y: 0.9, phase: .move))
        pacer.take(.pointer(x: 0.9, y: 0.9, phase: .down, button: .left, clicks: 1))
        XCTAssertEqual(sent, [.pointer(x: 0.9, y: 0.9, phase: .move), .pointer(x: 0.9, y: 0.9, phase: .down, button: .left, clicks: 1)])

        // scrolls in the same 30th add up
        sent = []
        clock += 0.001
        pacer.take(.scroll(dx: 0, dy: 5, x: 0.5, y: 0.5))
        pacer.take(.scroll(dx: 1, dy: 7, x: 0.6, y: 0.5))
        while let first = due.first { clock = max(clock, first.0); due.removeFirst(); first.1() }
        XCTAssertEqual(sent, [.scroll(dx: 1, dy: 12, x: 0.6, y: 0.5)])
        // given back: what waits is dropped
        sent = []
        clock += 0.001
        pacer.take(.pointer(x: 0.1, y: 0.1, phase: .move))
        pacer.drop()
        while let first = due.first { clock = max(clock, first.0); due.removeFirst(); first.1() }
        XCTAssertEqual(sent, [])
    }

    func testEscTwiceAndTapsCounted() {
        var esc = EscapeTwice()
        XCTAssertFalse(esc.press(at: 1))
        XCTAssertTrue(esc.press(at: 1.4), "twice within half a second")
        XCTAssertFalse(esc.press(at: 2))
        XCTAssertFalse(esc.press(at: 2.6), "too slow")
        esc.other()
        XCTAssertFalse(esc.press(at: 2.7), "another key between")

        var taps = TapCount()
        XCTAssertEqual(taps.tap(at: CGPoint(x: 10, y: 10), time: 1), 1)
        XCTAssertEqual(taps.tap(at: CGPoint(x: 14, y: 12), time: 1.3), 2, "a double click")
        XCTAssertEqual(taps.tap(at: CGPoint(x: 14, y: 12), time: 1.5), 3)
        XCTAssertEqual(taps.tap(at: CGPoint(x: 14, y: 12), time: 1.7), 3, "never more than 3")
        XCTAssertEqual(taps.tap(at: CGPoint(x: 100, y: 12), time: 1.8), 1, "somewhere else")
        XCTAssertEqual(taps.tap(at: CGPoint(x: 100, y: 12), time: 3), 1, "too late")
    }

    /// An iPad keyboard's HID usages as macOS's key codes (Carbon's kVK_)
    func testIPadKeysAsTheMacsCodes() {
        let want: [Int: Int] = [0x04: 0x00, 0x05: 0x0B, 0x15: 0x0F, 0x1D: 0x06, 0x1E: 0x12, 0x27: 0x1D, 0x28: 0x24, 0x29: 0x35,
                                0x2A: 0x33, 0x2B: 0x30, 0x2C: 0x31, 0x38: 0x2C, 0x3A: 0x7A, 0x45: 0x6F, 0x4C: 0x75,
                                0x4F: 0x7C, 0x50: 0x7B, 0x51: 0x7D, 0x52: 0x7E, 0xE0: 0x3B, 0xE1: 0x38, 0xE2: 0x3A, 0xE3: 0x37,
                                0xE7: 0x36, 0x58: 0x4C, 0x62: 0x52]
        for (hid, mac) in want { XCTAssertEqual(RemoteKeyCodes.mac(hid: hid), mac, String(format: "HID %02x", hid)) }
        XCTAssertNil(RemoteKeyCodes.mac(hid: 0x00), "no key")
        XCTAssertEqual(Set((0x04...0x1D).compactMap(RemoteKeyCodes.mac(hid:))).count, 26, "every letter its own")
    }

    // MARK: - the switch follows the node

    func testTheSwitchFollowsTheNode() throws {
        let link = Sent()
        let pane = screen(link)
        let control = try XCTUnwrap(pane.control)
        XCTAssertFalse(control.on)
        pane.sendRemote(.key(code: 0, chars: "a", mods: [], down: true))
        XCTAssertEqual(link.events, [], "nothing goes before the node holds a grant")

        control.asked()
        XCTAssertTrue(control.asking)
        pane.sendRemote(.key(code: 0, chars: "a", mods: [], down: true))
        XCTAssertEqual(link.events, [], "nor while it's asked for")

        let until = later
        pane.receive(Self.controlled(until: until))
        XCTAssertTrue(control.on)
        XCTAssertFalse(control.asking)
        XCTAssertEqual(control.grant?.person, "james")
        XCTAssertEqual(control.grant?.device, "James's iPad")
        XCTAssertEqual(control.grant?.until.timeIntervalSince1970 ?? 0, until, accuracy: 0.001)
        pane.sendRemote(.key(code: 0, chars: "a", mods: ["shift"], down: true))
        pane.sendRemote(.text("hi"))
        XCTAssertEqual(link.events, [#"{"chars":"a","code":0,"kind":"key","mods":["shift"],"phase":"down"}"#, #"{"kind":"text","text":"hi"}"#])
        let inputs = link.frames.compactMap(\.pane).filter { $0.input != nil }
        XCTAssertEqual(inputs.count, 2, "pane inputs, through core")
        XCTAssertEqual(inputs.map { $0.pane?.id }, ["pane_31", "pane_31"])
        XCTAssertEqual(inputs.map { StreamFrames.number($0.seq) }, [0, 1], "this side's seq")

        // the extension says no: off, and why
        pane.receive(Self.controlled(until: nil, reason: "Turn on Accessibility for pointman-node: System Settings › Privacy & Security › Accessibility"))
        XCTAssertFalse(control.on)
        XCTAssertEqual(control.problem, "Turn on Accessibility for pointman-node: System Settings › Privacy & Security › Accessibility")
        pane.sendRemote(.text("after"))
        XCTAssertEqual(link.events.count, 2, "nothing more goes")

        // core refuses (Pointman not open there): off, and its words
        control.asked()
        control.refused("Pointman isn't open on air, so it couldn't show it's being controlled")
        XCTAssertFalse(control.on)
        XCTAssertFalse(control.asking)
        XCTAssertEqual(control.problem, "Pointman isn't open on air, so it couldn't show it's being controlled")

        // a grant already past, or another pane's: nothing
        pane.receive(Self.controlled(until: Date().timeIntervalSince1970 - 5))
        XCTAssertFalse(control.on)
        pane.receive(Self.controlled("pane_99", until: later))
        XCTAssertFalse(control.on)
    }

    /// No answer from the node within its time: off, and it says so
    func testNoAnswerTurnsItBackOff() async throws {
        PaneControl.answerWithin = .milliseconds(50)
        let control = PaneControl()
        control.asked()
        try await Task.sleep(for: .milliseconds(200))
        XCTAssertFalse(control.asking)
        XCTAssertEqual(control.problem, "The Mac didn't answer. Try again.")
    }

    /// The grant ends here when its time's up, and when the pane closes
    func testItEndsOnItsOwn() async throws {
        let link = Sent()
        let pane = screen(link, until: Date().timeIntervalSince1970 + 0.15)
        XCTAssertEqual(pane.control?.on, true)
        try await Task.sleep(for: .milliseconds(400))
        XCTAssertEqual(pane.control?.on, false, "past until: off without waiting for the node")

        let other = screen(Sent(), until: later)
        other.receive(PaneFrames.ctl("pane_31", "closed", ["reason": "closed"]))
        XCTAssertEqual(other.control?.on, false)
    }

    /// Giving the keys back lets go of what's held first: ⌃⌘R's own ⌃ and ⌘ went down before its R
    func testGivingBackLetsGoOfWhatsHeld() {
        var held = RemoteHeld()
        held.key(0x3B, down: true)
        held.key(0x37, down: true)
        held.key(0x00, down: true)
        held.key(0x00, down: false)
        held.press(.left, at: CGPoint(x: 0.5, y: 0.25))
        XCTAssertEqual(held.letGo(), [.pointer(x: 0.5, y: 0.25, phase: .up, button: .left, clicks: 1),
                                      .key(code: 0x37, chars: "", mods: [], down: false), .key(code: 0x3B, chars: "", mods: [], down: false)])
        XCTAssertEqual(held.letGo(), [], "once")
    }

    // MARK: - gestures and keys

    #if os(iOS)
    /// The iPad and iPhone: a tap is a click (two quick ones a double), a long press a right click, a keyboard's keys
    /// as the Mac's; ⌃⌘R and Esc twice give the keys back, letting go of what's held
    func testTapsAndKeysOnTheIPad() throws {
        let link = Sent()
        let pane = screen(link, until: later)
        let view = RemoteTouchView(frame: CGRect(x: 0, y: 0, width: 1000, height: 1000))
        var gaveBack = 0
        view.pane = pane
        view.picture = CGSize(width: 1920, height: 1080)
        view.giveBack = { gaveBack += 1 }
        view.capture(true)

        view.click(at: CGPoint(x: 500, y: 500), time: 10)
        view.click(at: CGPoint(x: 502, y: 501), time: 10.2)
        view.click(at: CGPoint(x: 500, y: 100), time: 11)            // in the black: nothing
        view.click(at: CGPoint(x: 250, y: 500), button: .right, time: 12)
        pane.remotePacer?.flush()
        XCTAssertEqual(link.events, [
            #"{"kind":"pointer","phase":"move","x":0.5,"y":0.5}"#,
            #"{"button":"left","clicks":1,"kind":"pointer","phase":"down","x":0.5,"y":0.5}"#,
            #"{"button":"left","clicks":1,"kind":"pointer","phase":"up","x":0.5,"y":0.5}"#,
            #"{"kind":"pointer","phase":"move","x":0.502,"y":0.5018}"#,
            #"{"button":"left","clicks":2,"kind":"pointer","phase":"down","x":0.502,"y":0.5018}"#,
            #"{"button":"left","clicks":2,"kind":"pointer","phase":"up","x":0.502,"y":0.5018}"#,
            #"{"kind":"pointer","phase":"move","x":0.25,"y":0.5}"#,
            #"{"button":"right","clicks":1,"kind":"pointer","phase":"down","x":0.25,"y":0.5}"#,
            #"{"button":"right","clicks":1,"kind":"pointer","phase":"up","x":0.25,"y":0.5}"#,
        ])

        link.frames = []
        XCTAssertTrue(view.key(hid: 0xE1, chars: "", plain: "", flags: .shift, down: true, time: 20))          // ⇧
        XCTAssertTrue(view.key(hid: 0x04, chars: "A", plain: "a", flags: .shift, down: true, time: 20.1))      // A
        XCTAssertTrue(view.key(hid: 0x04, chars: "A", plain: "a", flags: .shift, down: false, time: 20.2))
        XCTAssertTrue(view.key(hid: 0xE1, chars: "", plain: "", flags: [], down: false, time: 20.3))
        XCTAssertFalse(view.key(hid: 0x00, chars: "", plain: "", flags: [], down: true, time: 20.4), "no such key: not taken")
        XCTAssertEqual(link.events, [
            #"{"chars":"","code":56,"kind":"key","mods":["shift"],"phase":"down"}"#,
            #"{"chars":"A","code":0,"kind":"key","mods":["shift"],"phase":"down"}"#,
            #"{"chars":"A","code":0,"kind":"key","mods":["shift"],"phase":"up"}"#,
            #"{"chars":"","code":56,"kind":"key","mods":[],"phase":"up"}"#,
        ])

        // ⌃⌘R: ⌃ and ⌘ go down first, then let go, then the keys come back; R itself never goes
        link.frames = []
        view.key(hid: 0xE0, chars: "", plain: "", flags: .control, down: true, time: 30)
        view.key(hid: 0xE3, chars: "", plain: "", flags: [.control, .command], down: true, time: 30.1)
        XCTAssertTrue(view.key(hid: 0x15, chars: "r", plain: "r", flags: [.control, .command], down: true, time: 30.2))
        XCTAssertEqual(gaveBack, 1)
        XCTAssertEqual(link.events, [
            #"{"chars":"","code":59,"kind":"key","mods":["ctrl"],"phase":"down"}"#,
            #"{"chars":"","code":55,"kind":"key","mods":["cmd","ctrl"],"phase":"down"}"#,
            #"{"chars":"","code":55,"kind":"key","mods":[],"phase":"up"}"#,
            #"{"chars":"","code":59,"kind":"key","mods":[],"phase":"up"}"#,
        ])

        XCTAssertFalse(view.key(hid: 0x15, chars: "r", plain: "r", flags: [.control, .command], down: false, time: 30.3),
                       "given back: its R's up is the iPad's")

        // Esc twice: the first goes, the second gives the keys back, letting the first go
        view.capture(true)
        link.frames = []
        view.key(hid: 0x29, chars: "\u{1b}", plain: "\u{1b}", flags: [], down: true, time: 40)
        view.key(hid: 0x29, chars: "\u{1b}", plain: "\u{1b}", flags: [], down: true, time: 40.3)
        XCTAssertEqual(gaveBack, 2)
        XCTAssertEqual(link.events, [
            #"{"chars":"\u001b","code":53,"kind":"key","mods":[],"phase":"down"}"#,
            #"{"chars":"","code":53,"kind":"key","mods":[],"phase":"up"}"#,
        ])

        // off: nothing is taken
        XCTAssertFalse(view.key(hid: 0x04, chars: "a", plain: "a", flags: [], down: true, time: 50))
    }
    #endif

    #if os(macOS)
    /// The Mac: moves, a double click, a right click, a drag off the picture's edge, a scroll, keys with their
    /// modifiers, ⌘V as text, and ⌃⌘R giving the keys back — with real NSEvents into the surface, sent to a stand-in
    func testTheMacsMouseAndKeys() throws {
        let link = Sent()
        let pane = screen(link, until: later)
        let window = NSWindow(contentRect: NSRect(x: -9000, y: 0, width: 1000, height: 1000), styleMask: [.borderless],
                              backing: .buffered, defer: true)
        let view = RemoteCaptureView(frame: NSRect(x: 0, y: 0, width: 1000, height: 1000))
        window.contentView = view
        var gaveBack = 0
        view.pane = pane
        view.picture = CGSize(width: 1920, height: 1080)
        view.giveBack = { gaveBack += 1 }
        view.capture(true)
        XCTAssertTrue(window.firstResponder === view, "on, it has the keys")

        // window points: y up, so the view's (flipped) y 500 is the window's 500, y 250 is 750
        func mouse(_ type: NSEvent.EventType, _ x: CGFloat, _ y: CGFloat, clicks: Int = 1, flags: NSEvent.ModifierFlags = []) -> NSEvent {
            NSEvent.mouseEvent(with: type, location: NSPoint(x: x, y: 1000 - y), modifierFlags: flags, timestamp: 0,
                               windowNumber: window.windowNumber, context: nil, eventNumber: 0, clickCount: clicks, pressure: 1)!
        }
        view.mouseMoved(with: mouse(.mouseMoved, 500, 500))
        view.mouseDown(with: mouse(.leftMouseDown, 500, 500, clicks: 2))
        view.mouseUp(with: mouse(.leftMouseUp, 500, 500, clicks: 2))
        view.rightMouseDown(with: mouse(.rightMouseDown, 250, 500, flags: .shift))
        view.rightMouseUp(with: mouse(.rightMouseUp, 250, 500, flags: .shift))
        view.mouseDown(with: mouse(.leftMouseDown, 500, 50))                      // in the black: nothing, nor its up
        view.mouseUp(with: mouse(.leftMouseUp, 500, 50))
        pane.remotePacer?.flush()
        XCTAssertEqual(link.events, [
            #"{"kind":"pointer","phase":"move","x":0.5,"y":0.5}"#,
            #"{"button":"left","clicks":2,"kind":"pointer","phase":"down","x":0.5,"y":0.5}"#,
            #"{"button":"left","clicks":2,"kind":"pointer","phase":"up","x":0.5,"y":0.5}"#,
            #"{"button":"right","clicks":1,"kind":"pointer","mods":["shift"],"phase":"down","x":0.25,"y":0.5}"#,
            #"{"button":"right","clicks":1,"kind":"pointer","mods":["shift"],"phase":"up","x":0.25,"y":0.5}"#,
        ])

        // a drag that leaves the picture keeps going at its edge, and lets go there
        link.frames = []
        view.mouseDown(with: mouse(.leftMouseDown, 100, 500))
        view.mouseDragged(with: mouse(.leftMouseDragged, 1200, 500))
        pane.remotePacer?.flush()
        view.mouseUp(with: mouse(.leftMouseUp, 1200, 500))
        XCTAssertEqual(link.events, [
            #"{"button":"left","clicks":1,"kind":"pointer","phase":"down","x":0.1,"y":0.5}"#,
            #"{"kind":"pointer","phase":"move","x":1,"y":0.5}"#,
            #"{"button":"left","clicks":1,"kind":"pointer","phase":"up","x":1,"y":0.5}"#,
        ])

        // keys: A with ⇧, then ⌘V pastes this Mac's text (its V's up stays here)
        link.frames = []
        func key(_ type: NSEvent.EventType, _ code: UInt16, _ chars: String, _ flags: NSEvent.ModifierFlags = [], at t: TimeInterval = 0) -> NSEvent {
            NSEvent.keyEvent(with: type, location: .zero, modifierFlags: flags, timestamp: t, windowNumber: window.windowNumber,
                             context: nil, characters: chars, charactersIgnoringModifiers: chars.lowercased(), isARepeat: false,
                             keyCode: code)!
        }
        view.key(key(.keyDown, 0x00, "A", .shift), down: true)
        view.key(key(.keyUp, 0x00, "A", .shift), down: false)
        view.pasteboard = { "pasted ✓" }                                          // never this Mac's own
        view.key(key(.keyDown, 0x09, "v", .command), down: true)
        view.key(key(.keyUp, 0x09, "v", .command), down: false)
        XCTAssertEqual(link.events, [
            #"{"chars":"A","code":0,"kind":"key","mods":["shift"],"phase":"down"}"#,
            #"{"chars":"A","code":0,"kind":"key","mods":["shift"],"phase":"up"}"#,
            #"{"kind":"text","text":"pasted ✓"}"#,
        ])

        // ⌃⌘R gives the keys back; R never goes, nor its up. Then Esc twice
        link.frames = []
        view.key(key(.keyDown, 0x0F, "r", [.control, .command]), down: true)
        view.key(key(.keyUp, 0x0F, "r", [.control, .command]), down: false)
        XCTAssertEqual(gaveBack, 1)
        XCTAssertEqual(link.events, [])
        XCTAssertFalse(view.capturing, "nothing more taken, before the switch hears")
        view.capture(true)
        view.key(key(.keyDown, 0x35, "\u{1b}", at: 5), down: true)
        view.key(key(.keyDown, 0x35, "\u{1b}", at: 5.2), down: true)
        XCTAssertEqual(gaveBack, 2)
        XCTAssertEqual(link.events.count, 2, "the first Esc went, and was let go")

        view.capture(true)
        view.capture(false)
        XCTAssertFalse(window.firstResponder === view, "off, the keys are the app's again")
        XCTAssertNil(view.hitTest(NSPoint(x: 500, y: 500)), "off, clicks go through to the pane")
    }
    #endif

    #if os(iOS)
    /// The iPhone with Control on (EXT-60): a screen pane's picture (a stand-in desktop, staged: no node), the switch over
    /// its top left, the ring round it, and the field for text under it, by day and by night. PNGs in
    /// CONTROL_RENDER_DIR (TEST_RUNNER_CONTROL_RENDER_DIR), else tmp; each path printed.
    func testRenderTheIPhone() async throws {
        let link = Sent()
        let pane = screen(link, until: later)
        let feed = try XCTUnwrap(pane.video)
        feed.stage(try XCTUnwrap(Self.desktop()))
        let model = AppModel(api: API(baseURL: URL(string: "https://board.invalid")!, token: "mb_control_render"))
        let dir = ProcessInfo.processInfo.environment["CONTROL_RENDER_DIR"].map { URL(fileURLWithPath: $0) }
            ?? FileManager.default.temporaryDirectory
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        let window = UIWindow(windowScene: scene)
        window.windowLevel = .alert + 1
        window.frame = CGRect(x: 0, y: 0, width: 393, height: 852)
        window.makeKeyAndVisible()
        defer { window.isHidden = true }
        for style in [UIUserInterfaceStyle.light, .dark] {
            window.overrideUserInterfaceStyle = style
            window.rootViewController = UIHostingController(rootView: NavigationStack {
                PaneVideoView(pane: pane, feed: feed)
                    .navigationTitle("Screen")
                    .navigationBarTitleDisplayMode(.inline)
            }.environment(model))
            try await Task.sleep(for: .seconds(1.5))
            let image = UIGraphicsImageRenderer(bounds: window.bounds).image { _ in
                window.drawHierarchy(in: window.bounds, afterScreenUpdates: true)
            }
            let url = dir.appendingPathComponent("iphone-control-on-\(style == .dark ? "night" : "day").png")
            try XCTUnwrap(image.pngData()).write(to: url)
            print("render:", url.path)
        }
        XCTAssertEqual(pane.control?.on, true)
    }

    /// A desktop to stand in for the Mac's screen: a wallpaper, a menu bar and a window with some text.
    static func desktop() -> CGImage? {
        let size = CGSize(width: 1440, height: 900)
        let format = UIGraphicsImageRendererFormat()
        format.scale = 1
        return UIGraphicsImageRenderer(size: size, format: format).image { ctx in
            let cg = ctx.cgContext
            let colors = [UIColor(red: 0.16, green: 0.30, blue: 0.55, alpha: 1).cgColor, UIColor(red: 0.55, green: 0.33, blue: 0.62, alpha: 1).cgColor]
            if let g = CGGradient(colorsSpace: CGColorSpaceCreateDeviceRGB(), colors: colors as CFArray, locations: [0, 1]) {
                cg.drawLinearGradient(g, start: .zero, end: CGPoint(x: size.width, y: size.height), options: [])
            }
            UIColor(white: 1, alpha: 0.78).setFill()
            cg.fill(CGRect(x: 0, y: 0, width: size.width, height: 26))
            ("  Finder     File     Edit     View     Go     Window     Help" as NSString)
                .draw(at: CGPoint(x: 8, y: 4), withAttributes: [.font: UIFont.systemFont(ofSize: 14, weight: .semibold)])
            let win = CGRect(x: 220, y: 140, width: 900, height: 560)
            UIColor(white: 0.97, alpha: 1).setFill()
            UIBezierPath(roundedRect: win, cornerRadius: 12).fill()
            UIColor(white: 0.88, alpha: 1).setFill()
            UIBezierPath(roundedRect: CGRect(x: win.minX, y: win.minY, width: win.width, height: 44), cornerRadius: 12).fill()
            for (i, c) in [UIColor.systemRed, .systemYellow, .systemGreen].enumerated() {
                c.setFill()
                UIBezierPath(ovalIn: CGRect(x: win.minX + 18 + CGFloat(i) * 22, y: win.minY + 15, width: 14, height: 14)).fill()
            }
            ("notes.md — air" as NSString).draw(at: CGPoint(x: win.midX - 50, y: win.minY + 13),
                                                 withAttributes: [.font: UIFont.systemFont(ofSize: 15, weight: .semibold), .foregroundColor: UIColor.darkGray])
            let lines = ["# Release 34", "", "- remote control from the apps", "- Control on a screen pane: ⌃⌘R",
                         "- Esc twice gives the keys back", "- a banner on the Mac being controlled"]
            for (i, line) in lines.enumerated() {
                (line as NSString).draw(at: CGPoint(x: win.minX + 36, y: win.minY + 76 + CGFloat(i) * 32),
                                        withAttributes: [.font: UIFont.monospacedSystemFont(ofSize: 18, weight: .regular)])
            }
        }.cgImage
    }
    #endif

    // MARK: - the banner's grants

    func testTheBannerShowsOnlyThisMacsGrants() {
        let here = ControlledHere.shared
        here.machine = { "air" }
        let until = later
        here.take(machine: "mac-m4", pane: "pane_1", ext: "screen", person: "james", device: "James's iPad", until: until)
        XCTAssertEqual(here.grants, [], "another Mac's")
        here.take(machine: "air", pane: "pane_31", ext: "screen", person: "james", device: "James's iPad", until: until)
        XCTAssertEqual(here.grants.map(\.pane), ["pane_31"])
        XCTAssertEqual(ControlledHere.words(here.grants[0], name: "James"), "James is controlling this Mac from James's iPad")
        XCTAssertEqual(ControlledHere.words(here.grants[0], name: nil), "@james is controlling this Mac from James's iPad")
        here.take(machine: "air", pane: "pane_31", ext: "screen", person: "james", device: "James's iPad", until: nil)
        XCTAssertEqual(here.grants, [], "ended: until null")
        here.machine = { nil }
        here.take(machine: "air", pane: "pane_31", ext: "screen", person: "james", device: nil, until: until)
        XCTAssertEqual(here.grants, [], "no node here (an iPhone): never")
    }

    #if os(macOS)
    /// This Mac's machine: agent.toml's name, else the computer's name before its first dot, as the node takes it
    func testThisMacsMachineIsItsNodesName() {
        XCTAssertEqual(ThisMacNode.machine(in: "server = \"https://x\"\nname = \"mac-m4\"\n"), "mac-m4")
        XCTAssertEqual(ThisMacNode.machine(in: "server = \"https://x\"\nname = \"\"\n", host: "jamess-air.local"), "jamess-air")
        XCTAssertEqual(ThisMacNode.machine(in: "server = \"https://x\"\n", host: "studio"), "studio")
        XCTAssertNil(ThisMacNode.machine(in: nil), "no node set up here")
    }

    /// MB-812: the Mac's name comes from the system's settings, never from `Host` or `ProcessInfo.hostName`: those
    /// resolve the Mac's names over mDNS, and an ad hoc signed harness raised "find devices on local networks?" for it.
    func testThisMacsNameIsTakenWithNoLookup() throws {
        XCTAssertEqual(ThisMacName.shown(computerName: { " James's MacBook Air " }), "James's MacBook Air")
        XCTAssertNil(ThisMacName.shown(computerName: { " " }))
        XCTAssertNil(ThisMacName.shown(computerName: { nil }))
        XCTAssertEqual(ThisMacName.host(localHostName: { "Jamess-MacBook-Air" }, gethostname: { "other.local" }), "Jamess-MacBook-Air")
        XCTAssertEqual(ThisMacName.host(localHostName: { nil }, gethostname: { "studio.local" }), "studio")
        XCTAssertNil(ThisMacName.host(localHostName: { "" }, gethostname: { nil }))
        XCTAssertFalse((ThisMacName.systemHostName() ?? "").isEmpty, "this machine's own hostname")

        // the three places and the helper never name a call that looks the Mac up
        let ios = URL(fileURLWithPath: #filePath).deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent()
        for path in ["MessageBoard/Support/ThisMacName.swift", "MessageBoard/Support/Pairing.swift",
                     "MessageBoard/Support/DeviceKey.swift", "../macos/MessageBoardMac/Support/ThisMacNode.swift"] {
            let code = try String(contentsOf: ios.appendingPathComponent(path), encoding: .utf8)
                .split(separator: "\n").filter { !$0.trimmingCharacters(in: .whitespaces).hasPrefix("//") }.joined(separator: "\n")
            XCTAssertFalse(code.contains("Host.current()"), "\(path) looks the Mac up")
            XCTAssertFalse(code.contains("processInfo.hostName"), "\(path) looks the Mac up")
        }
    }
    #endif
}
