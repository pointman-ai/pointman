@preconcurrency import AVFoundation
import CoreImage
import os
#if os(iOS)
import UIKit
#endif

// The camera in a call (docs/dev/call-video.md; VOICE-36): one capture for both apps (loupe, 22556 [22576]), a share's
// source (CallShareSource, callshare's store wires it to the feed). The camera captures at up to 10 a second; at most 5
// a second go up, each one whole JPEG with its long edge at most 1280 px, and a frame that won't fit a share frame goes
// again smaller. On the iPhone and iPad the front camera first and a tap flips it, the picture kept upright as the device
// turns; on the Mac the chosen camera, else the system's. Nothing is kept: each frame goes up and is gone. The self view
// is CallCameraPreview. Shared with the Mac.

/// One camera, as the apps offer it: the iPhone's front and back, an iPad's external one, the Mac's built-in and
/// Continuity cameras.
struct CallCameraDevice: Identifiable, Equatable, Sendable {
    enum Facing: String, Sendable {
        case front, back, other
    }

    /// AVCaptureDevice.uniqueID
    let id: String
    /// "Front Camera", "MacBook Pro Camera"
    let name: String
    let facing: Facing
}

/// At most `fps` frames a second, at a steady rate: a frame captured sooner than 1/fps after the last one kept is
/// passed over, and so is one that would make `fps` + 1 within a second. Times are seconds on any one clock; 2 ms of a
/// camera clock's jitter either way is allowed for.
struct CallCameraPace {
    let every: Double
    let fps: Int
    private(set) var last: Double?
    /// the times of the last `fps` kept, oldest first
    private var kept: [Double] = []

    static let jitter = 0.002

    init(fps: Double = CallCameraJPEG.fps) {
        every = 1 / fps
        self.fps = Int(fps.rounded())
    }

    /// whether the frame captured at `t` goes; one that goes is the last from then on
    mutating func take(_ t: Double) -> Bool {
        if let last, t >= last {
            // a hair under the period, so a 10-a-second camera's every other frame isn't lost to its clock's jitter
            if t - last < every - Self.jitter { return false }
            if kept.count >= fps, t - kept[0] < 1 - Self.jitter { return false }
        } else if last != nil {
            kept = []                                                  // a clock that went back: start over
        }
        last = t
        kept.append(t)
        if kept.count > fps { kept.removeFirst(kept.count - fps) }
        return true
    }

    mutating func reset() {
        last = nil
        kept = []
    }
}

/// A camera frame as it goes up (call-video.md, "The wire"): scaled so its long edge is at most 1280 px, one JPEG.
enum CallCameraJPEG {
    /// a camera's long edge, at most
    static let longest = 1280
    /// frames a second, at most
    static let fps: Double = 5
    /// what the camera captures at, at most: twice what goes, so one is always near when the next is due
    static let captureFPS: Int32 = 10
    /// the qualities tried in turn, until the JPEG fits
    static let qualities: [Double] = [0.7, 0.5, 0.35, 0.2]
    /// a share frame is at most 256 KiB sealed: the nonce, the tag and its 22 bytes ahead of the JPEG leave this
    static let most = CallFrame.mostJPEG

    /// w×h scaled so the long edge is at most `longest`, the shape kept, each side even and at least 2; never larger
    static func fit(_ w: Int, _ h: Int, longest: Int = longest) -> (width: Int, height: Int) {
        guard w > 0, h > 0 else { return (0, 0) }
        let scale = min(1, Double(longest) / Double(max(w, h)))
        func even(_ v: Double) -> Int { max(2, Int((v / 2).rounded(.down)) * 2) }
        return scale >= 1 ? (w, h) : (even(Double(w) * scale), even(Double(h) * scale))
    }

    /// `image` scaled to fit and encoded, the first quality whose JPEG fits a share frame; a picture too dense to fit
    /// at any quality goes again smaller, down to half its size; nil when nothing fits even then
    static func encode(_ image: CIImage, capturedMs: UInt64, context: CIContext, longest: Int = longest,
                       most: Int = most) -> CallShareImage? {
        let w = Int(image.extent.width.rounded()), h = Int(image.extent.height.rounded())
        let full = fit(w, h, longest: longest)
        guard full.width > 0 else { return nil }
        let origin = image.transformed(by: CGAffineTransform(translationX: -image.extent.minX, y: -image.extent.minY))
        let space = CGColorSpace(name: CGColorSpace.sRGB) ?? CGColorSpaceCreateDeviceRGB()
        for shrink in smaller {
            let size = fit(w, h, longest: Int(Double(max(full.width, full.height)) * shrink))
            var scaled = origin
            if size.width != w || size.height != h {
                scaled = origin.samplingLinear()
                    .transformed(by: CGAffineTransform(scaleX: CGFloat(size.width) / CGFloat(w), y: CGFloat(size.height) / CGFloat(h)))
                    .cropped(to: CGRect(x: 0, y: 0, width: size.width, height: size.height))
            }
            for q in qualities {
                let options = [CIImageRepresentationOption(rawValue: kCGImageDestinationLossyCompressionQuality as String): q]
                guard let jpeg = context.jpegRepresentation(of: scaled, colorSpace: space, options: options) else { return nil }
                if jpeg.count <= most { return CallShareImage(jpeg: jpeg, width: size.width, height: size.height, capturedMs: capturedMs) }
            }
        }
        return nil
    }

    /// the sizes tried in turn, of the fitted one, once no quality fits
    static let smaller: [Double] = [1, 0.75, 0.5]
}

/// Why the camera couldn't start, or stopped: in words for the call's line.
struct CallCameraProblem: LocalizedError, Equatable {
    let words: String
    init(_ words: String) { self.words = words }
    var errorDescription: String? { words }

    #if os(iOS)
    static let refused = CallCameraProblem("Camera access is off: turn it on in Settings › Pointman.")
    #else
    static let refused = CallCameraProblem("Camera access is off: turn it on in System Settings › Privacy & Security › Camera.")
    #endif
    static let none = CallCameraProblem("There's no camera here.")
    static let cantStart = CallCameraProblem("The camera couldn't start.")
    static let busy = CallCameraProblem("The camera stopped: another app is using it.")
    static let sideBySide = CallCameraProblem("The camera stopped: it can't run beside another app here.")
    static let stopped = CallCameraProblem("The camera stopped.")
    /// the iPhone and iPad: a camera never goes on from the background (call-video.md, "Privacy")
    static let background = CallCameraProblem("Your camera stopped sharing: Pointman went to the background.")
}

/// The camera, as a share's source: started by the share's store once core has said the share's number, stopped by it
/// (Stop Sharing, leaving, the call ending). On the iPhone and iPad it stops itself as the app goes to the background,
/// and says so through `failed`, so the store ends the share. One capture session; frames come off the
/// main thread, at most 5 a second, and go straight to the store's `frame`.
@MainActor @Observable
final class CallCamera: CallShareSource {
    /// the camera in use, or to use when it starts: front first on the iPhone and iPad, the system's on the Mac
    private(set) var device: CallCameraDevice?
    /// capturing now
    private(set) var running = false
    /// why it stopped by itself, or couldn't start
    private(set) var problem: String?

    /// for the self view (CallCameraPreview)
    @ObservationIgnored nonisolated let session = AVCaptureSession()
    nonisolated static let log = Logger(subsystem: "ai.aurelio.messageboard", category: "call")

    @ObservationIgnored private let queue = DispatchQueue(label: "ai.aurelio.messageboard.call.camera", qos: .userInitiated)
    @ObservationIgnored private let tap = CallCameraTap()
    @ObservationIgnored private var output: AVCaptureVideoDataOutput?
    @ObservationIgnored private var failed: (@Sendable (String) -> Void)?
    /// the cameras here, once asked
    @ObservationIgnored private var known: [CallCameraDevice]?
    @ObservationIgnored private var watching: [NSObjectProtocol] = []
    #if DEBUG
    /// what the self view shows in renders and keys-smoke, where there's no camera
    var standIn: CGImage?
    #endif
    #if os(iOS)
    @ObservationIgnored private var turning: AVCaptureDevice.RotationCoordinator?
    @ObservationIgnored private var turned: NSKeyValueObservation?
    #endif

    init(device: CallCameraDevice? = nil) {
        self.device = device ?? Self.first()
    }

    // MARK: which cameras

    /// every camera here: the built-in ones first (front, then back), then any plugged in or nearby
    nonisolated static func devices() -> [CallCameraDevice] {
        #if os(iOS)
        let types: [AVCaptureDevice.DeviceType] = [.builtInWideAngleCamera, .external]
        #else
        let types: [AVCaptureDevice.DeviceType] = [.builtInWideAngleCamera, .external, .continuityCamera]
        #endif
        let found = AVCaptureDevice.DiscoverySession(deviceTypes: types, mediaType: .video, position: .unspecified).devices
        return found.map(Self.describe).sorted { rank($0.facing) < rank($1.facing) }
    }

    nonisolated private static func rank(_ f: CallCameraDevice.Facing) -> Int {
        switch f { case .front: 0; case .back: 1; case .other: 2 }
    }

    nonisolated private static func describe(_ d: AVCaptureDevice) -> CallCameraDevice {
        let facing: CallCameraDevice.Facing = switch d.position { case .front: .front; case .back: .back; default: .other }
        return CallCameraDevice(id: d.uniqueID, name: d.localizedName, facing: facing)
    }

    /// the one to start with: the front camera on the iPhone and iPad, the system's choice on the Mac
    nonisolated static func first() -> CallCameraDevice? {
        #if os(iOS)
        let d = AVCaptureDevice.default(.builtInWideAngleCamera, for: .video, position: .front) ?? AVCaptureDevice.default(for: .video)
        #else
        let d = AVCaptureDevice.systemPreferredCamera ?? AVCaptureDevice.default(for: .video)
        #endif
        return d.map(describe)
    }

    /// what the share is called (CallShare.title): "iPhone Camera" on iOS, whichever way it faces; the camera's own
    /// name on the Mac ("MacBook Pro Camera")
    var title: String {
        #if os(iOS)
        return "\(UIDevice.current.model) Camera"
        #else
        return device?.name ?? "Camera"
        #endif
    }

    /// The camera may be used: true at once once allowed, the system's prompt the first time, false once refused.
    static func allowed() async -> Bool {
        switch AVCaptureDevice.authorizationStatus(for: .video) {
        case .authorized: return true
        case .notDetermined: return await AVCaptureDevice.requestAccess(for: .video)
        default: return false
        }
    }

    // MARK: CallShareSource

    /// Starts capturing from `device`, each frame (at most 5 a second, one JPEG each) to `frame` off the main thread.
    /// Anything that stops it by itself, or keeps it from starting, goes to `failed` in words, once.
    func start(_ frame: @escaping @Sendable (CallShareImage) -> Void, failed: @escaping @Sendable (String) -> Void) {
        stop()
        problem = nil
        known = nil                                                      // one plugged in since: found again
        self.failed = failed
        guard AVCaptureDevice.authorizationStatus(for: .video) == .authorized else { return fail(.refused) }
        guard let device, let camera = AVCaptureDevice(uniqueID: device.id) ?? Self.first().flatMap({ AVCaptureDevice(uniqueID: $0.id) }) else {
            return fail(.none)
        }
        tap.begin(frame)
        let session = session, tap = tap, queue = queue
        let output = AVCaptureVideoDataOutput()
        output.alwaysDiscardsLateVideoFrames = true
        output.videoSettings = [kCVPixelBufferPixelFormatTypeKey as String: kCVPixelFormatType_32BGRA]
        output.setSampleBufferDelegate(tap, queue: queue)
        self.output = output
        running = true
        watch()
        queue.async { [weak self] in
            let ok = Self.configure(session, camera: camera, output: output)
            if ok { session.startRunning() }
            Task { @MainActor in
                guard let self, self.output === output else { return }
                if !ok { self.fail(.cantStart) } else { self.turnWith(camera, output) }
            }
        }
        Self.log.info("CALL camera on: \(device.name, privacy: .public)")
    }

    /// Stops capturing; nothing more goes to `frame`. Says nothing to `failed`.
    func stop() {
        tap.end()
        for w in watching { NotificationCenter.default.removeObserver(w) }
        watching = []
        #if os(iOS)
        turned?.invalidate()
        turned = nil
        turning = nil
        #endif
        let had = output != nil
        output = nil
        failed = nil
        running = false
        guard had else { return }
        let session = session
        queue.async {
            session.stopRunning()
            session.beginConfiguration()
            for i in session.inputs { session.removeInput(i) }
            for o in session.outputs { session.removeOutput(o) }
            session.commitConfiguration()
        }
        Self.log.info("CALL camera off")
    }

    // MARK: flipping

    /// the other way: back from the front, front from the back (iPhone and iPad); nil with only one
    var flipped: CallCameraDevice? {
        if known == nil { known = Self.devices() }                       // asked once: a view asks on every draw
        let all = known ?? []
        switch device?.facing {
        case .front: return all.first { $0.facing == .back }
        case .back: return all.first { $0.facing == .front }
        default: return nil
        }
    }

    /// Turns to `to` (another camera), at once if it's running: the share goes on, its frames now from this one.
    func use(_ to: CallCameraDevice) {
        guard to != device else { return }
        device = to
        guard running, let output, let camera = AVCaptureDevice(uniqueID: to.id) else { return }
        tap.restart()
        let session = session
        queue.async { [weak self] in
            let ok = Self.configure(session, camera: camera, output: output)
            Task { @MainActor in
                guard let self, self.output === output else { return }
                if ok { self.turnWith(camera, output) } else { self.fail(.cantStart) }
            }
        }
        Self.log.info("CALL camera now: \(to.name, privacy: .public)")
    }

    func flip() {
        if let other = flipped { use(other) }
    }

    // MARK: the session

    /// The session with `camera` in and `output` out, at 720p where it has it, at most 10 a second. On its queue.
    nonisolated private static func configure(_ session: AVCaptureSession, camera: AVCaptureDevice, output: AVCaptureVideoDataOutput) -> Bool {
        guard let input = try? AVCaptureDeviceInput(device: camera) else { return false }
        session.beginConfiguration()
        defer { session.commitConfiguration() }
        for i in session.inputs { session.removeInput(i) }
        session.sessionPreset = session.canSetSessionPreset(.hd1280x720) ? .hd1280x720 : .high
        guard session.canAddInput(input) else { return false }
        session.addInput(input)
        if !session.outputs.contains(output) {
            guard session.canAddOutput(output) else { return false }
            session.addOutput(output)
        }
        #if os(iOS)
        if session.isMultitaskingCameraAccessSupported { session.isMultitaskingCameraAccessEnabled = true }  // Split View, Stage Manager
        #endif
        slow(camera)
        return true
    }

    /// At most 10 frames a second from the camera, where its format allows: less to wake for, and the light it gets.
    nonisolated private static func slow(_ camera: AVCaptureDevice) {
        let want = CMTime(value: 1, timescale: CallCameraJPEG.captureFPS)
        guard camera.activeFormat.videoSupportedFrameRateRanges.contains(where: { $0.minFrameDuration <= want && want <= $0.maxFrameDuration }),
              (try? camera.lockForConfiguration()) != nil else { return }
        camera.activeVideoMinFrameDuration = want
        camera.unlockForConfiguration()
    }

    /// Upright as the device turns (iPhone, iPad): the frames come rotated to the horizon, so a portrait phone sends
    /// a portrait picture. The Mac's camera doesn't turn.
    private func turnWith(_ camera: AVCaptureDevice, _ output: AVCaptureVideoDataOutput) {
        #if os(iOS)
        let coordinator = AVCaptureDevice.RotationCoordinator(device: camera, previewLayer: nil)
        turning = coordinator
        let queue = queue
        let apply: @Sendable (CGFloat) -> Void = { angle in
            queue.async {
                guard let c = output.connection(with: .video), c.isVideoRotationAngleSupported(angle) else { return }
                c.videoRotationAngle = angle
            }
        }
        apply(coordinator.videoRotationAngleForHorizonLevelCapture)
        turned = coordinator.observe(\.videoRotationAngleForHorizonLevelCapture, options: [.new]) { c, _ in
            apply(c.videoRotationAngleForHorizonLevelCapture)
        }
        #endif
    }

    /// What stops it by itself: another app taking the camera, the system's own stop, an error.
    private func watch() {
        let center = NotificationCenter.default
        watching.append(center.addObserver(forName: AVCaptureSession.wasInterruptedNotification, object: session, queue: .main) { [weak self] note in
            #if os(iOS)
            let reason = (note.userInfo?[AVCaptureSessionInterruptionReasonKey] as? Int).flatMap(AVCaptureSession.InterruptionReason.init)
            let problem: CallCameraProblem = switch reason {
            case .videoDeviceNotAvailableInBackground: .background
            case .videoDeviceInUseByAnotherClient: .busy
            case .videoDeviceNotAvailableWithMultipleForegroundApps: .sideBySide
            default: .stopped
            }
            #else
            let problem = CallCameraProblem.stopped
            #endif
            MainActor.assumeIsolated { self?.fail(problem) }
        })
        watching.append(center.addObserver(forName: AVCaptureSession.runtimeErrorNotification, object: session, queue: .main) { [weak self] note in
            let error = note.userInfo?[AVCaptureSessionErrorKey] as? Error
            Self.log.error("CALL camera error: \(error.map { String(describing: $0) } ?? "none", privacy: .public)")
            MainActor.assumeIsolated { self?.fail(.stopped) }
        })
        #if os(iOS)
        // the app going to the background stops the share at once, before the system takes the camera away
        watching.append(center.addObserver(forName: UIApplication.didEnterBackgroundNotification, object: nil, queue: .main) { [weak self] _ in
            MainActor.assumeIsolated { self?.fail(.background) }
        })
        #endif
    }

    /// Stops, and says why once.
    private func fail(_ p: CallCameraProblem) {
        let said = failed
        problem = p.words
        stop()
        Self.log.info("CALL camera stopped: \(p.words, privacy: .public)")
        said?(p.words)
    }
}

/// The camera's frames as they come, on its queue: at most 5 a second kept, each scaled, encoded and handed on. Late
/// ones are dropped by the output, so one slow encode never piles frames up.
final class CallCameraTap: NSObject, AVCaptureVideoDataOutputSampleBufferDelegate, @unchecked Sendable {
    private let lock = NSLock()
    private var frame: (@Sendable (CallShareImage) -> Void)?
    private var pace = CallCameraPace()
    private let context = CIContext(options: [.cacheIntermediates: false])

    func begin(_ frame: @escaping @Sendable (CallShareImage) -> Void) {
        lock.withLock {
            self.frame = frame
            pace.reset()
        }
    }

    func end() { lock.withLock { frame = nil } }

    /// another camera, the same share: the next frame goes at once
    func restart() { lock.withLock { pace.reset() } }

    func captureOutput(_ output: AVCaptureOutput, didOutput sample: CMSampleBuffer, from connection: AVCaptureConnection) {
        take(sample)
    }

    /// one frame from the camera: kept if it's due, then scaled, encoded and handed on, all on the camera's queue
    func take(_ sample: CMSampleBuffer) {
        let at = CMSampleBufferGetPresentationTimeStamp(sample)
        guard at.isValid, let pixels = CMSampleBufferGetImageBuffer(sample) else { return }
        let send = lock.withLock { () -> (@Sendable (CallShareImage) -> Void)? in
            guard let frame, pace.take(at.seconds) else { return nil }
            return frame
        }
        guard let send else { return }
        let image = CIImage(cvPixelBuffer: pixels)
        guard let shot = CallCameraJPEG.encode(image, capturedMs: Self.capturedMs(at), context: context) else { return }
        send(shot)
    }

    /// The Unix ms the camera captured a frame at: its timestamp is on the host's clock, so now less how long ago that was.
    static func capturedMs(_ at: CMTime, now: Date = Date(), hostNow: CMTime = CMClockGetTime(CMClockGetHostTimeClock())) -> UInt64 {
        let ago = min(max(0, (hostNow - at).seconds), 1)
        return UInt64(max(0, (now.timeIntervalSince1970 - ago) * 1000))
    }
}
