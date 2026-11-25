import AVFoundation
import SwiftUI
import XCTest
#if os(macOS)
@testable import Message_Board
#else
@testable import MessageBoard
#endif

/// Share Camera on the iPhone and iPad (VOICE-36): the camera's prompt, the share it starts and stops, where the stage
/// goes by the room it has, and what a live call's card says is shared. Core is a stand-in (CallShareTests'), and the
/// camera is never asked for: the simulator has none.
@MainActor
final class CallCameraShareTests: XCTestCase {
    override func tearDown() async throws {
        CallCameraShare.allowed = { await CallCamera.allowed() }
        CallCameraShare.camera = CallCamera()
    }

    private func inCall() async throws -> (AppModel, ShareStandIn) {
        let model = AppModel()
        let core = ShareStandIn()
        model.calls.reset(api: core, me: "mem_1")
        try await model.calls.join("call_1")
        return (model, core)
    }

    private func waitFor(_ check: @escaping () async -> Bool) async throws {
        for _ in 0..<100 {
            if await check() { return }
            try await Task.sleep(for: .milliseconds(20))
        }
        XCTFail("waited 2 s")
    }

    // MARK: Share Camera and Stop Sharing

    func testShareCameraRefusedSaysSoAndAsksCoreNothing() async throws {
        let (model, core) = try await inCall()
        CallCameraShare.allowed = { false }
        await CallCameraShare.start(model)
        XCTAssertEqual(model.calls.failure, CallCameraProblem.refused.words)
        XCTAssertTrue(model.calls.myShares.isEmpty)
        let log = await core.log
        XCTAssertFalse(log.contains { $0.hasPrefix("start") }, "\(log)")
    }

    func testShareCameraStartsTheShareWithTheCameraAsItsSource() async throws {
        // never a real camera in a test: where this host may use one, this isn't run
        try XCTSkipIf(AVCaptureDevice.authorizationStatus(for: .video) == .authorized, "the camera is allowed here")
        let (model, core) = try await inCall()
        CallCameraShare.allowed = { true }
        await CallCameraShare.start(model)
        let log = await core.log
        XCTAssertTrue(log.contains("start call_1 camera \(CallCameraShare.camera.title)"), "\(log)")
        // the test's camera isn't allowed: it says so once, and the store ends the share it started
        try await waitFor { await core.log.contains("stop call_1 share_1") }
        XCTAssertEqual(model.calls.failure, CallCameraProblem.refused.words)
        XCTAssertTrue(model.calls.myShares.isEmpty)
        XCTAssertFalse(CallCameraShare.camera.running)
    }

    func testStopSharingEndsYourCameraShareOnly() async throws {
        let (model, core) = try await inCall()
        let camera = FakeShareSource(), screen = FakeShareSource()
        _ = try await model.calls.startShare(kind: .camera, title: "iPhone Camera", source: camera)
        _ = try await model.calls.startShare(kind: .pane, title: "Kitchen", source: screen)
        XCTAssertTrue(CallCameraShare.sharing(model))
        XCTAssertEqual(CallCameraShare.share(model)?.id, "share_1")
        CallCameraShare.allowed = { XCTFail("asked while it's shared"); return true }
        await CallCameraShare.start(model)                                   // shared already: nothing again

        await CallCameraShare.stop(model)
        XCTAssertTrue(camera.stopped)
        XCTAssertFalse(screen.stopped)
        XCTAssertFalse(CallCameraShare.sharing(model))
        XCTAssertEqual(model.calls.myShares.map(\.id), ["share_2"])
        let log = await core.log
        XCTAssertEqual(log.filter { $0.hasPrefix("start") }.count, 2)
        XCTAssertTrue(log.contains("stop call_1 share_1"))
        await CallCameraShare.stop(model)                                    // none now: asks nothing
        let after = await core.log
        XCTAssertEqual(after.filter { $0.hasPrefix("stop") }.count, 1)
    }

    func testTheCameraGoingToTheBackgroundEndsItsShare() async throws {
        let (model, core) = try await inCall()
        let camera = FakeShareSource()
        _ = try await model.calls.startShare(kind: .camera, title: "iPhone Camera", source: camera)
        camera.fail(CallCameraProblem.background.words)                     // as CallCamera says it, going behind
        try await waitFor { await core.log.contains("stop call_1 share_1") }
        XCTAssertEqual(model.calls.failure, CallCameraProblem.background.words)
        XCTAssertFalse(CallCameraShare.sharing(model))
    }

    // MARK: where the stage goes

    func testUprightPhoneTheFacesUnderAndTheStageAsTallAsThePicture() {
        let size = CGSize(width: 402, height: 780)
        let wide = CallStageFit.fit(size, aspect: 16.0 / 9)
        XCTAssertEqual(wide.layout, .below)
        XCTAssertFalse(wide.captionsBeside)
        XCTAssertEqual(wide.height, (402 - 32) / (16.0 / 9) + CallStageFit.belowRows, accuracy: 0.5)
        let tall = CallStageFit.fit(size, aspect: 9.0 / 16)                 // a portrait phone's camera: as tall as allowed
        XCTAssertEqual(tall.height, 780 - CallStageFit.around - CallStageFit.captions, accuracy: 0.5)
        XCTAssertGreaterThan(tall.height, wide.height)
        let waiting = CallStageFit.fit(size)                                 // no picture yet
        XCTAssertEqual(waiting.height, 780 * 0.6, accuracy: 0.5)
        for fit in [wide, tall, waiting] {                                   // the captions always keep their room
            XCTAssertLessThanOrEqual(fit.height + CallStageFit.around + CallStageFit.captions, 780.5)
        }
    }

    func testPhoneOnItsSideTheStageFillsAndTheCaptionsGoBeside() {
        let fit = CallStageFit.fit(CGSize(width: 874, height: 360), aspect: 16.0 / 9)
        XCTAssertEqual(fit.layout, .beside)
        XCTAssertTrue(fit.captionsBeside)
        XCTAssertEqual(fit.height, 360 - CallStageFit.around)
    }

    func testIPadTilesWideBesideNarrowBelow() {
        let wide = CallStageFit.fit(CGSize(width: 700, height: 900))
        XCTAssertEqual(wide.layout, .beside)
        XCTAssertFalse(wide.captionsBeside)
        XCTAssertEqual(wide.height, 900 * 0.58, accuracy: 0.5)
        let narrow = CallStageFit.fit(CGSize(width: 420, height: 1000), aspect: 4.0 / 3)
        XCTAssertEqual(narrow.layout, .below)
        let full = CallStageFit.fit(CGSize(width: 1032, height: 1300))      // the whole iPad, upright
        XCTAssertEqual(full.layout, .beside)
        XCTAssertLessThanOrEqual(full.height, 1300 - CallStageFit.around - CallStageFit.captions)
        // a wide picture: no taller than it is at the stage's width, so it doesn't sit in bars
        let landscape = CallStageFit.fit(CGSize(width: 1032, height: 1300), aspect: 16.0 / 9)
        XCTAssertEqual(landscape.height, (1032 - 32 - CallStageFit.besideColumn - 12) / (16.0 / 9), accuracy: 0.5)
        XCTAssertLessThan(landscape.height, full.height)
        let tall = CallStageFit.fit(CGSize(width: 1032, height: 1300), aspect: 9.0 / 16)   // a phone's: as tall as allowed
        XCTAssertEqual(tall.height, full.height)
    }

    // MARK: the live card's line

    private func member(_ id: Int, _ handle: String, _ name: String, _ kind: String = "human") -> Member {
        Member(id: id, handle: handle, name: name, kind: kind, description: nil, lastSeen: nil, wake: nil)
    }

    func testTheLiveCardSaysWhatsSharedAndTheEndedOneNothing() throws {
        let model = AppModel()
        model.me = member(1, "james", "James")
        model.members = [member(1, "james", "James"), member(2, "ana", "Ana"), member(16, "loupe", "Loupe", "agent")]
        let looks = CallStoreLooks(store: model.calls, model: model)
        var call = CallState(id: "call_1", channel: 40, machine: "mac-m4", state: .live, shares: [
            CallShare(id: "share_1", no: 1, member: "mem_2", kind: .screen, title: "Display 1"),
            CallShare(id: "share_2", no: 2, member: "mem_1", kind: .camera, title: "iPhone Camera"),
            CallShare(id: "share_3", no: 3, member: "mem_2", kind: .camera, title: "MacBook Pro Camera", endedAt: Date()),
        ])
        let live = try XCTUnwrap(looks.look(call))
        XCTAssertEqual(live.sharing.map(\.handle), ["ana", "james"], "the ended one isn't said")
        XCTAssertEqual(CallWords.sharing(live, model: model), "Sharing: Ana's screen and your camera")
        var one = live
        one.sharing = [.init(handle: "ana", kind: "pane", title: "Kitchen")]
        XCTAssertEqual(CallWords.sharing(one, model: model), "Sharing: Ana's video")
        one.sharing = []
        XCTAssertEqual(CallWords.sharing(one, model: model), "")
        call.state = .ended
        XCTAssertEqual(looks.look(call)?.sharing, [], "ended: core's card lists the spans")
        call.state = .live
        call.shares = nil                                                    // a client without shares yet
        XCTAssertEqual(looks.look(call)?.sharing, [])
    }
}

#if os(iOS)
/// The call with cameras shared, drawn on the iPhone and the iPad, as PNGs in CALL_RENDER_DIR, by day and night: the
/// iPhone upright (Ana's camera on the stage, yours small, the faces under) and on its side; the iPad whole and as a
/// narrow tile. Staged as if a node had said it: no node, no path, no camera.
@MainActor
final class CallCameraRenderTests: XCTestCase {
    /// a camera's picture: a person against a wall, in `hue`
    static func person(_ w: Int, _ h: Int, hue: CGFloat) -> CGImage {
        let ctx = CGContext(data: nil, width: w, height: h, bitsPerComponent: 8, bytesPerRow: 0, space: CGColorSpaceCreateDeviceRGB(),
                            bitmapInfo: CGImageAlphaInfo.noneSkipFirst.rawValue | CGBitmapInfo.byteOrder32Little.rawValue)!
        let wall = UIColor(hue: hue, saturation: 0.25, brightness: 0.55, alpha: 1).cgColor
        let lit = UIColor(hue: hue, saturation: 0.15, brightness: 0.8, alpha: 1).cgColor
        let gradient = CGGradient(colorsSpace: CGColorSpaceCreateDeviceRGB(), colors: [lit, wall] as CFArray, locations: [0, 1])!
        ctx.drawLinearGradient(gradient, start: CGPoint(x: 0, y: h), end: CGPoint(x: w, y: 0), options: [])
        let s = CGFloat(min(w, h))
        ctx.setFillColor(UIColor(hue: 0.07, saturation: 0.35, brightness: 0.85, alpha: 1).cgColor)
        ctx.fillEllipse(in: CGRect(x: CGFloat(w) / 2 - s * 0.16, y: CGFloat(h) * 0.42, width: s * 0.32, height: s * 0.4))
        ctx.setFillColor(UIColor(hue: (hue + 0.5).truncatingRemainder(dividingBy: 1), saturation: 0.5, brightness: 0.45, alpha: 1).cgColor)
        ctx.fillEllipse(in: CGRect(x: CGFloat(w) / 2 - s * 0.36, y: -s * 0.2, width: s * 0.72, height: CGFloat(h) * 0.5))
        return ctx.makeImage()!
    }

    func testRenderTheCallWithCameras() async throws {
        guard let dir = ProcessInfo.processInfo.environment["CALL_RENDER_DIR"].map({ URL(fileURLWithPath: $0) }) else {
            throw XCTSkip("CALL_RENDER_DIR not set")
        }
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        let model = AppModel()
        func member(_ id: Int, _ handle: String, _ name: String, _ kind: String) -> Member {
            Member(id: id, handle: handle, name: name, kind: kind, description: nil, lastSeen: nil, wake: kind == "agent" ? true : nil)
        }
        model.me = member(1, "james", "James", "human")
        model.members = [member(1, "james", "James", "human"), member(2, "ana", "Ana", "human"),
                         member(16, "loupe", "Loupe", "agent"), member(17, "cairn", "Cairn", "agent")]
        let core = ShareStandIn()
        model.calls.reset(api: core, me: "mem_1")
        try await model.calls.join("call_1")
        // your camera, shared from here: its self view a still, as there's no camera
        let camera = CallCamera(device: CallCameraDevice(id: "front", name: "Front Camera", facing: .front))
        camera.standIn = Self.person(720, 1280, hue: 0.58)
        CallCameraShare.camera = camera
        model.calls.myShares = [CallShare(id: "share_1", no: 1, member: "mem_1", kind: .camera, title: "iPhone Camera")]
        model.calls.shareSources["share_1"] = camera
        defer {
            model.calls.shareSources = [:]
            CallCameraShare.camera = CallCamera()
        }

        var opened = PaneOpened(id: "pane_40", extension: "", machine: "mac-m4", state: "open", title: "Call in #pm-voice")
        opened.call = VideoKey(raw: Data(0..<32), machine: "mac-m4")
        let pane = PaneSession(opened, request: .call("call_1", machine: "mac-m4"), link: nil)
        let feed = try XCTUnwrap(pane.call)
        feed.me = "james"
        feed.stage([
            ["kind": "members", "members": [["handle": "james", "role": "person"], ["handle": "ana", "role": "person"],
                                            ["handle": "loupe", "role": "agent"], ["handle": "cairn", "role": "agent"]]],
            ["kind": "share", "id": "share_1", "no": 1, "handle": "james", "share": "camera", "title": "iPhone Camera", "on": true],
            ["kind": "share", "id": "share_2", "no": 2, "handle": "ana", "share": "camera", "title": "MacBook Pro Camera", "on": true],
            ["kind": "speaking", "handle": "loupe", "on": true],
            ["kind": "caption", "id": "c1", "handle": "ana", "text": "Can you see the whiteboard behind me?", "final": true],
            ["kind": "caption", "id": "c2", "handle": "loupe", "text": "Yes: three boxes, and the arrow from Core to the node is crossed out.", "final": false],
        ], since: Date().addingTimeInterval(-372))
        feed.stageFrame(2, Self.person(1280, 720, hue: 0.1))

        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        let window = UIWindow(windowScene: scene)
        window.windowLevel = .alert + 1
        window.makeKeyAndVisible()
        defer { window.isHidden = true }
        let device = UIDevice.current.userInterfaceIdiom == .pad ? "ipad" : "iphone"
        // the whole screen, then a size of its own: on its side (iPhone), a narrow tile (iPad)
        let other: (String, CGSize) = device == "ipad" ? ("tile", CGSize(width: 440, height: 900)) : ("side", CGSize(width: 874, height: 402))
        for style in [UIUserInterfaceStyle.light, .dark] {
            window.overrideUserInterfaceStyle = style
            let night = style == .dark ? "night" : "day"
            window.rootViewController = UIHostingController(rootView: PaneView(pane: pane).environment(model))
            try await Task.sleep(for: .seconds(1.2))
            let image = UIGraphicsImageRenderer(bounds: window.bounds).image { _ in
                window.drawHierarchy(in: window.bounds, afterScreenUpdates: true)
            }
            try XCTUnwrap(image.pngData()).write(to: dir.appendingPathComponent("callcam-\(device)-\(night).png"))

            // the window itself at the other size, so the call lays out as it would there
            let whole = window.frame
            window.frame = CGRect(origin: .zero, size: other.1)
            window.rootViewController = UIHostingController(rootView: PaneView(pane: pane).environment(model))
            try await Task.sleep(for: .seconds(1.2))
            let part = UIGraphicsImageRenderer(bounds: window.bounds).image { _ in
                window.drawHierarchy(in: window.bounds, afterScreenUpdates: true)
            }
            window.frame = whole
            try XCTUnwrap(part.pngData()).write(to: dir.appendingPathComponent("callcam-\(device)-\(other.0)-\(night).png"))

            // the call bar while your camera's shared: the iPhone's accessory (red words, the camera button red), and the
            // sidebar's foot (the pill, the row with the camera first); then the same without a share
            for (name, shares) in [("bar", model.calls.myShares), ("bar-off", [CallShare]())] {
                let kept = model.calls.myShares
                model.calls.myShares = shares
                let bars = VStack(spacing: Space.l) {
                    CallBar(place: .accessory).frame(height: 52).background(.bar, in: Capsule())
                    CallBar(place: .sidebar).frame(width: 320)
                }
                .padding(Space.l)
                .environment(model)
                window.frame = CGRect(x: 0, y: 0, width: 402, height: 340)
                window.rootViewController = UIHostingController(rootView: bars)
                try await Task.sleep(for: .seconds(1))
                let shot = UIGraphicsImageRenderer(bounds: window.bounds).image { _ in
                    window.drawHierarchy(in: window.bounds, afterScreenUpdates: true)
                }
                window.frame = whole
                model.calls.myShares = kept
                try XCTUnwrap(shot.pngData()).write(to: dir.appendingPathComponent("callcam-\(device)-\(name)-\(night).png"))
            }
        }
    }
}
#endif
