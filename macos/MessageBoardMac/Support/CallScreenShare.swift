import AppKit
import AVFoundation
import CoreMedia
import ScreenCaptureKit
import SwiftUI
import VideoToolbox

// Sharing in a call on the Mac (docs/dev/call-video.md; VOICE-35): a display or a window through macOS's own picker
// (ScreenCaptureKit's), the camera (the apps' one CallCamera), or a video pane open here, its frames forwarded. Each is
// a CallShareSource for CallStore (Support/CallShares.swift). Before macOS asks for the screen or the camera, a few
// words say what it's for. Sharing stops when the Mac sleeps or locks, as when you leave or the call ends.

/// The call view's Share…: what you can share, each a click, and Stop Sharing while something is.
struct CallSharePicker: View {
    let feed: CallFeed
    let done: () -> Void
    @Environment(AppModel.self) private var model: AppModel?

    var body: some View {
        VStack(alignment: .leading, spacing: 2) {
            Text("Share in the call").font(.headline).padding(.bottom, Space.xs)
            row("Screen or Window…", "rectangle.inset.filled.on.rectangle", key: "call.share_screen", id: "call-share-screen") {
                Self.shareScreen(model)
            }
            row("Camera", "video", key: "call.share_camera", id: "call-share-camera") { Self.shareCamera(model) }
            let panes = Self.videoPanes(model)
            if !panes.isEmpty {
                Divider().padding(.vertical, Space.xs)
                Text("Video panes").font(.caption.weight(.semibold)).foregroundStyle(.secondary)
                ForEach(panes, id: \.id) { p in
                    row(p.title ?? p.machine ?? "Video", "play.rectangle", key: nil, id: "call-share-pane-\(p.id)") {
                        Self.showPane(p, model: model)
                    }
                }
            }
            Text("Everyone in the call sees what you share, and so do its agents. Nothing is kept.")
                .font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                .padding(.top, Space.s)
        }
        .padding(Space.l)
        .frame(width: 280)
        .accessibilityIdentifier("call-share-picker")
    }

    private func row(_ title: String, _ icon: String, key: String?, id: String, act: @escaping () -> Void) -> some View {
        Button {
            done()
            act()
        } label: {
            HStack(spacing: Space.s) {
                Image(systemName: icon).frame(width: 20)
                Text(title).lineLimit(1)
                Spacer(minLength: 0)
                if let key, let symbol = Keys.shared.keys(key).first?.symbol { Text(symbol).foregroundStyle(.secondary) }
            }
            .contentShape(Rectangle())
            .padding(.vertical, 5)
        }
        .buttonStyle(.plain)
        .accessibilityIdentifier(id)
    }

    // MARK: what each starts

    /// A display or a window: the words first, the first time, then macOS's picker; what's picked is shared.
    static func shareScreen(_ model: AppModel?) {
        guard let model, model.calls.mine != nil else { return }
        pickScreen(model)
    }

    /// what Share Screen and Share Camera start: macOS's picker and the camera in the app; keys-smoke's stand-ins, never
    /// the real screen or camera, there
    static var pickScreen: @MainActor (AppModel) -> Void = { model in
        CallShareAsk.first(.screen, model: model) { CallScreenPicker.shared.pick(model) }
    }
    static var pickCamera: @MainActor (AppModel) -> Void = { model in
        CallShareAsk.first(.camera, model: model) {
            CallShareGuard.shared.watch(model)
            Task { await CallCameraShare.start(model) }                 // the apps' one camera (VOICE-36's CallCamera)
        }
    }

    /// This Mac's camera: the words first while macOS hasn't asked yet, then it's shared (the apps' one capture,
    /// CallCamera, VOICE-36's).
    static func shareCamera(_ model: AppModel?) {
        guard let model, model.calls.mine != nil else { return }
        pickCamera(model)
    }

    /// A video pane open here (Show in Call): its frames, as they come, forwarded up your call's pane.
    static func showPane(_ pane: PaneSession, model: AppModel?) {
        guard let model, let video = pane.video else { return }
        let source = CallPaneShare(video)
        Task { await start(.pane, title: pane.title ?? pane.machine ?? "Video", pane: pane.id, source: source, model: model) }
    }

    /// the video panes open here now, live
    static func videoPanes(_ model: AppModel?) -> [PaneSession] {
        (model?.paneHubFor?.hub.panes.values.map { $0 } ?? [])
            .filter { $0.video != nil && !$0.id.isEmpty && $0.phase.takesInput }
            .sorted { ($0.title ?? "") < ($1.title ?? "") }
    }

    @MainActor static func start(_ kind: CallShare.Kind, title: String, pane: String? = nil, source: CallShareSource,
                                 model: AppModel) async {
        CallShareGuard.shared.watch(model)
        do { try await model.calls.startShare(kind: kind, title: title, pane: pane, source: source) } catch {
            source.stop()
            model.calls.failure = LoadFailure.line("Couldn't share it in the call", error)
        }
    }
}

/// A video pane's own Show in Call, while you're in a call: its frames go up your call's pane, and again Stops
/// Showing it.
struct ShowVideoInCall: View {
    let pane: PaneSession
    @Environment(AppModel.self) private var model: AppModel?

    var body: some View {
        if let model, model.calls.mine != nil, pane.video != nil, !pane.id.isEmpty {
            let shown = model.calls.myShares.first { $0.kind == .pane && $0.pane == pane.id }
            Button {
                if let shown { Task { await model.calls.stopShare(shown.id) } } else { CallSharePicker.showPane(pane, model: model) }
            } label: {
                Label(shown == nil ? "Show in Call" : "Stop Showing", systemImage: shown == nil ? "rectangle.inset.filled.and.person.filled" : "stop.fill")
                    .font(.callout.weight(.semibold)).foregroundStyle(.white)
                    .padding(.horizontal, Space.s).frame(height: 30)
                    .background(shown == nil ? Color.black.opacity(0.55) : Color.red, in: Capsule())
                    .contentShape(Capsule())
            }
            .buttonStyle(.plain)
            .help(shown == nil ? "Show this video to everyone in your call, and its agents" : "Stop showing it in your call")
            .accessibilityIdentifier("video-show-in-call")
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
            .padding(Space.s)
        }
    }
}

// MARK: - the words before macOS asks

/// What sharing the screen or the camera means, said once before macOS's own ask (James wants the prompts explained
/// before they show): an alert with Continue, never again once you've gone on.
@MainActor enum CallShareAsk {
    enum What: String {
        case screen, camera
    }

    static func first(_ what: What, model: AppModel, then go: @escaping () -> Void) {
        let needed = switch what {
        case .screen: !UserDefaults.standard.bool(forKey: "callShareScreenExplained")
        case .camera: AVCaptureDevice.authorizationStatus(for: .video) == .notDetermined
        }
        guard needed else { return go() }
        let alert = NSAlert()
        switch what {
        case .screen:
            alert.messageText = "Share your screen or a window"
            alert.informativeText = "macOS shows its picker next: choose one display or one window. Everyone in the call "
                + "sees it, and so do its agents, while the red Sharing pill is on. Nothing is recorded or kept. If macOS "
                + "asks to let Pointman record the screen, that's for this."
        case .camera:
            alert.messageText = "Share your camera"
            alert.informativeText = "macOS asks next whether Pointman may use the camera. Everyone in the call sees it, and "
                + "so do its agents, while the red Sharing pill is on. Nothing is recorded or kept."
        }
        alert.addButton(withTitle: "Continue")
        alert.addButton(withTitle: "Cancel")
        guard alert.runModal() == .alertFirstButtonReturn else { return }
        if what == .screen { UserDefaults.standard.set(true, forKey: "callShareScreenExplained") }
        go()
    }
}

// MARK: - a display or a window

/// macOS's own picker (SCContentSharingPicker): one display or one window, then it's shared. One for the app.
@MainActor final class CallScreenPicker: NSObject, SCContentSharingPickerObserver {
    static let shared = CallScreenPicker()
    private weak var model: AppModel?

    func pick(_ model: AppModel) {
        self.model = model
        let picker = SCContentSharingPicker.shared
        var config = SCContentSharingPickerConfiguration()
        config.allowedPickerModes = [.singleDisplay, .singleWindow]
        picker.defaultConfiguration = config
        picker.add(self)
        picker.isActive = true
        picker.present()
    }

    private func done() {
        SCContentSharingPicker.shared.remove(self)
        SCContentSharingPicker.shared.isActive = false
    }

    nonisolated func contentSharingPicker(_ picker: SCContentSharingPicker, didCancelFor stream: SCStream?) {
        Task { @MainActor in self.done() }
    }

    nonisolated func contentSharingPicker(_ picker: SCContentSharingPicker, didUpdateWith filter: SCContentFilter, for stream: SCStream?) {
        Task { @MainActor in
            self.done()
            guard let model = self.model else { return }
            let screen = CallScreen(filter)
            await CallSharePicker.start(.screen, title: screen.title, source: screen, model: model)
        }
    }

    nonisolated func contentSharingPickerStartDidFailWithError(_ error: Error) {
        Task { @MainActor in
            self.done()
            self.model?.calls.failure = LoadFailure.line("Couldn't show the screen picker", error)
        }
    }
}

/// One display or window as ScreenCaptureKit gives it: a frame only when the picture changes, at most 5 a second,
/// scaled to 1920 px on its long edge, each a JPEG that fits a share frame.
@MainActor final class CallScreen: CallShareSource {
    let filter: SCContentFilter
    let title: String
    private var stream: SCStream?
    private var output: CallScreenOutput?

    init(_ filter: SCContentFilter) {
        self.filter = filter
        title = Self.title(filter)
    }

    func start(_ frame: @escaping @Sendable (CallShareImage) -> Void, failed: @escaping @Sendable (String) -> Void) {
        let config = SCStreamConfiguration()
        let scale = Double(filter.pointPixelScale)
        let size = CallShareJPEG.fit(width: Int(filter.contentRect.width * scale), height: Int(filter.contentRect.height * scale),
                                     most: CallShareJPEG.mostScreen)
        config.width = max(2, size.width)
        config.height = max(2, size.height)
        config.minimumFrameInterval = CMTime(value: 1, timescale: 5)
        config.pixelFormat = kCVPixelFormatType_32BGRA
        config.queueDepth = 3
        config.showsCursor = true
        config.capturesAudio = false
        let output = CallScreenOutput(frame: frame, failed: failed)
        let stream = SCStream(filter: filter, configuration: config, delegate: output)
        do { try stream.addStreamOutput(output, type: .screen, sampleHandlerQueue: output.queue) } catch {
            failed(LoadFailure.line("Couldn't share the screen", error))
            return
        }
        self.output = output
        self.stream = stream
        stream.startCapture { error in
            if let error { failed(CallScreen.words(error)) }
        }
    }

    func stop() {
        output?.stopped()
        stream?.stopCapture { _ in }
        stream = nil
        output = nil
    }

    /// "Safari: pointman.ai", "Display 1"; ScreenCaptureKit names what a filter holds from macOS 15.2
    static func title(_ filter: SCContentFilter) -> String {
        if #available(macOS 15.2, *) {
            if let w = filter.includedWindows.first {
                let app = w.owningApplication?.applicationName ?? ""
                let name = w.title ?? ""
                let both = [app, name].filter { !$0.isEmpty }.joined(separator: ": ")
                if !both.isEmpty { return String(both.prefix(CallShare.mostTitle)) }
            }
            if let d = filter.includedDisplays.first {
                let screens = NSScreen.screens
                if let i = screens.firstIndex(where: { ($0.deviceDescription[NSDeviceDescriptionKey("NSScreenNumber")] as? NSNumber)?.uint32Value == d.displayID }) {
                    return screens.count == 1 ? "Screen" : "Display \(i + 1)"
                }
            }
        }
        return filter.style == .window ? "A window" : "Screen"
    }

    /// what a capture that didn't start says, macOS's refusal in words to act on
    nonisolated static func words(_ error: Error) -> String {
        if (error as NSError).code == SCStreamError.userDeclined.rawValue {
            return "Pointman can't record the screen: allow it in System Settings › Privacy & Security › Screen & System Audio Recording."
        }
        return LoadFailure.line("The screen share stopped", error)
    }
}

/// ScreenCaptureKit's frames, on its own queue: only a complete one (a changed picture), at most one every 200 ms,
/// as a JPEG.
final class CallScreenOutput: NSObject, SCStreamOutput, SCStreamDelegate, @unchecked Sendable {
    let queue = DispatchQueue(label: "ai.aurelio.messageboard.call.screen", qos: .userInitiated)
    private let lock = NSLock()
    private var frame: (@Sendable (CallShareImage) -> Void)?
    private var failed: (@Sendable (String) -> Void)?
    private var last: UInt64 = 0

    init(frame: @escaping @Sendable (CallShareImage) -> Void, failed: @escaping @Sendable (String) -> Void) {
        self.frame = frame
        self.failed = failed
    }

    func stopped() { lock.withLock { frame = nil; failed = nil } }

    func stream(_ stream: SCStream, didOutputSampleBuffer sample: CMSampleBuffer, of type: SCStreamOutputType) {
        guard type == .screen, let send = lock.withLock({ frame }), Self.complete(sample), let pixels = sample.imageBuffer else { return }
        let now = CallShareJPEG.nowMs()
        guard now >= last + 200 else { return }
        var image: CGImage?
        VTCreateCGImageFromCVPixelBuffer(pixels, options: nil, imageOut: &image)
        guard let image, var out = CallShareJPEG.encode(image, most: CallShareJPEG.mostScreen) else { return }
        last = now
        out = CallShareImage(jpeg: out.jpeg, width: out.width, height: out.height, capturedMs: now)
        send(out)
    }

    func stream(_ stream: SCStream, didStopWithError error: Error) {
        lock.withLock { failed }?(CallScreen.words(error))
    }

    /// a frame whose picture changed: ScreenCaptureKit marks a still screen's `idle`
    static func complete(_ sample: CMSampleBuffer) -> Bool {
        guard let infos = CMSampleBufferGetSampleAttachmentsArray(sample, createIfNecessary: false) as? [[SCStreamFrameInfo: Any]],
              let raw = infos.first?[.status] as? Int, let status = SCFrameStatus(rawValue: raw) else { return false }
        return status == .complete
    }
}

// MARK: - stops on sleep and lock

/// Sharing stops when the Mac sleeps or locks, or another person's session takes the screen (call-video.md,
/// "Privacy"): every share of yours, as Stop Sharing does.
@MainActor final class CallShareGuard {
    static let shared = CallShareGuard()
    private weak var model: AppModel?
    private var watching: [NSObjectProtocol] = []

    func watch(_ model: AppModel) {
        self.model = model
        guard watching.isEmpty else { return }
        let stop: @Sendable (Notification) -> Void = { _ in Task { @MainActor in CallShareGuard.shared.model?.calls.stopAllShares() } }
        let ws = NSWorkspace.shared.notificationCenter
        // not the display sleeping by itself: a person talking in a call needn't touch the Mac, and a display that locks
        // as it sleeps says so (screenIsLocked)
        watching = [NSWorkspace.willSleepNotification, NSWorkspace.sessionDidResignActiveNotification]
            .map { ws.addObserver(forName: $0, object: nil, queue: .main, using: stop) }
        watching.append(DistributedNotificationCenter.default().addObserver(forName: .init("com.apple.screenIsLocked"), object: nil,
                                                                             queue: .main, using: stop))
    }
}
