import AVFoundation
import CoreImage
import XCTest
#if os(macOS)
@testable import Message_Board
#else
@testable import MessageBoard
#endif

/// The camera in a call (VOICE-36; Panes/CallCamera.swift): its pace, its size, its JPEG, and frames through its tap as a
/// camera would hand them over. No camera here: the simulator has none, and the tests never ask for one.
final class CallCameraTests: XCTestCase {
    // MARK: at most 5 a second

    func testPaceKeepsFiveASecondFromACameraAtThirty() {
        var pace = CallCameraPace()
        let kept = (0..<90).map { Double($0) / 30 }.filter { pace.take($0) }      // 3 s of a 30-a-second camera
        XCTAssertEqual(kept.count, 15)
        for (a, b) in zip(kept, kept.dropFirst()) { XCTAssertGreaterThanOrEqual(b - a, 0.198) }
    }

    func testPaceKeepsEveryOtherFromACameraAtTen() {
        var pace = CallCameraPace()
        // a 10-a-second camera's clock jitters a little either way: none of its every-other frames is lost to it
        let times: [Double] = (0..<50).map { (i: Int) -> Double in
            let jitter: Double = i % 2 == 0 ? 0.0015 : -0.0015
            return Double(i) / 10 + jitter
        }
        let kept = times.filter { pace.take($0) }
        XCTAssertEqual(kept.count, 25)
    }

    func testPaceNeverMoreThanFiveInAnyOneSecond() {
        var pace = CallCameraPace()
        var kept: [Double] = []
        var t = 0.0
        while t < 10 {                                                          // an uneven camera: 7 to 40 ms apart
            if pace.take(t) { kept.append(t) }
            t += 0.007 + Double(Int(t * 1000) % 33) / 1000
        }
        XCTAssertGreaterThan(kept.count, 40, "and close to 5 a second")
        for start in kept {                                                // within the 2 ms of jitter it allows for
            XCTAssertLessThanOrEqual(kept.filter { $0 >= start && $0 < start + 1 - CallCameraPace.jitter }.count, 5, "from \(start)")
        }
    }

    func testPaceAfterResetOrAClockThatWentBackTakesTheNextAtOnce() {
        var pace = CallCameraPace()
        XCTAssertTrue(pace.take(10))
        XCTAssertFalse(pace.take(10.1))
        pace.reset()                                                             // another camera, the same share
        XCTAssertTrue(pace.take(10.15))
        XCTAssertTrue(pace.take(3))                                              // a camera whose clock starts over
    }

    // MARK: at most 1280 px

    func testFitKeepsTheShapeWithTheLongEdgeAt1280() {
        XCTAssertTrue(CallCameraJPEG.fit(1920, 1080) == (1280, 720))
        XCTAssertTrue(CallCameraJPEG.fit(1080, 1920) == (720, 1280))             // a portrait phone
        XCTAssertTrue(CallCameraJPEG.fit(4032, 3024) == (1280, 960))
        XCTAssertTrue(CallCameraJPEG.fit(1280, 720) == (1280, 720))              // the camera's own 720p: as it is
        XCTAssertTrue(CallCameraJPEG.fit(640, 480) == (640, 480))                // never larger
        XCTAssertTrue(CallCameraJPEG.fit(3000, 1) == (1280, 2))                  // even, and at least 2
        XCTAssertTrue(CallCameraJPEG.fit(0, 720) == (0, 0))
        XCTAssertTrue(CallCameraJPEG.fit(1921, 1081) == (1280, 720))
    }

    // MARK: one JPEG

    private let context = CIContext(options: [.cacheIntermediates: false])

    /// a picture of w×h: a gradient, or noise (the hardest to squeeze)
    private func picture(_ w: Int, _ h: Int, noise: Bool = false) -> CIImage {
        let rect = CGRect(x: 0, y: 0, width: w, height: h)
        if noise { return CIFilter(name: "CIRandomGenerator")!.outputImage!.cropped(to: rect) }
        let g = CIFilter(name: "CILinearGradient", parameters: [
            "inputPoint0": CIVector(x: 0, y: 0), "inputPoint1": CIVector(x: CGFloat(w), y: CGFloat(h)),
            "inputColor0": CIColor(red: 0.1, green: 0.4, blue: 0.9), "inputColor1": CIColor(red: 0.9, green: 0.7, blue: 0.2),
        ])!
        return g.outputImage!.cropped(to: rect)
    }

    private func jpegSize(_ data: Data) -> (Int, Int)? {
        guard let src = CGImageSourceCreateWithData(data as CFData, nil),
              let props = CGImageSourceCopyPropertiesAtIndex(src, 0, nil) as? [CFString: Any],
              let w = props[kCGImagePropertyPixelWidth] as? Int, let h = props[kCGImagePropertyPixelHeight] as? Int else { return nil }
        return (w, h)
    }

    func testEncodeScalesTo1280AndSaysItsSizeAndTime() throws {
        let shot = try XCTUnwrap(CallCameraJPEG.encode(picture(1920, 1080), capturedMs: 1_760_576_400_123, context: context))
        XCTAssertEqual(shot.width, 1280)
        XCTAssertEqual(shot.height, 720)
        XCTAssertEqual(shot.capturedMs, 1_760_576_400_123)
        XCTAssertEqual(Array(shot.jpeg.prefix(2)), [0xFF, 0xD8])                    // one whole JPEG
        XCTAssertEqual(Array(shot.jpeg.suffix(2)), [0xFF, 0xD9])
        let size = try XCTUnwrap(jpegSize(shot.jpeg))
        XCTAssertEqual(size.0, 1280)
        XCTAssertEqual(size.1, 720)
    }

    func testEncodeAPortraitFrameStaysPortrait() throws {
        let shot = try XCTUnwrap(CallCameraJPEG.encode(picture(720, 1280), capturedMs: 1, context: context))
        XCTAssertEqual(shot.width, 720)
        XCTAssertEqual(shot.height, 1280)
        let size = try XCTUnwrap(jpegSize(shot.jpeg))
        XCTAssertEqual(size.0, 720)
        XCTAssertEqual(size.1, 1280)
    }

    func testEncodeAPictureOffTheOrigin() throws {
        // a rotated camera frame's extent needn't start at 0,0: it still comes out whole, at its own size
        let moved = picture(1280, 720).transformed(by: CGAffineTransform(translationX: -1280, y: 300))
        let shot = try XCTUnwrap(CallCameraJPEG.encode(moved, capturedMs: 1, context: context))
        XCTAssertTrue((shot.width, shot.height) == (1280, 720))
        XCTAssertNotNil(jpegSize(shot.jpeg))
    }

    func testEveryFrameFitsAShareFrame() throws {
        // noise at full size is the worst a camera can do: it still goes, under 256 KiB sealed
        let shot = try XCTUnwrap(CallCameraJPEG.encode(picture(1280, 720, noise: true), capturedMs: 1, context: context))
        XCTAssertLessThanOrEqual(shot.jpeg.count, CallCameraJPEG.most)
        XCTAssertLessThanOrEqual(12 + 16 + 22 + shot.jpeg.count, 256 << 10)
    }

    func testEncodeLowersTheQualityUntilItFits() throws {
        let image = picture(1280, 720, noise: true)
        let best = try XCTUnwrap(CallCameraJPEG.encode(image, capturedMs: 1, context: context, most: .max))
        // a limit the first quality misses: a lower one fits it
        let squeezed = try XCTUnwrap(CallCameraJPEG.encode(image, capturedMs: 1, context: context, most: best.jpeg.count - 1))
        XCTAssertLessThan(squeezed.jpeg.count, best.jpeg.count)
        XCTAssertTrue((squeezed.width, squeezed.height) == (1280, 720))
        // no quality fits at full size: it goes smaller rather than not at all
        let smaller = try XCTUnwrap(CallCameraJPEG.encode(image, capturedMs: 1, context: context, most: best.jpeg.count / 6))
        XCTAssertLessThan(smaller.width, 1280)
        XCTAssertEqual(Double(smaller.width) / Double(smaller.height), 1280.0 / 720, accuracy: 0.02)
        XCTAssertLessThanOrEqual(smaller.jpeg.count, best.jpeg.count / 6)
        // nothing fits even at half: nothing goes, rather than a frame that ends the path
        XCTAssertNil(CallCameraJPEG.encode(image, capturedMs: 1, context: context, most: 1000))
    }

    // MARK: the time it was captured

    func testCapturedMsIsNowLessHowLongAgo() {
        let now = Date(timeIntervalSince1970: 1_760_576_400.5)
        let host = CMTime(seconds: 500, preferredTimescale: 1_000_000_000)
        XCTAssertEqual(CallCameraTap.capturedMs(CMTime(seconds: 499.9, preferredTimescale: 1_000_000_000), now: now, hostNow: host), 1_760_576_400_400)
        // a timestamp from ahead, or long ago: kept between now and a second before
        XCTAssertEqual(CallCameraTap.capturedMs(CMTime(seconds: 501, preferredTimescale: 1_000_000_000), now: now, hostNow: host), 1_760_576_400_500)
        XCTAssertEqual(CallCameraTap.capturedMs(CMTime(seconds: 400, preferredTimescale: 1_000_000_000), now: now, hostNow: host), 1_760_576_399_500)
    }

    // MARK: the tap, as the camera hands it frames

    /// one BGRA camera frame of w×h at host time `t`
    private func sample(_ w: Int, _ h: Int, at t: Double) throws -> CMSampleBuffer {
        var pixels: CVPixelBuffer?
        let attrs = [kCVPixelBufferIOSurfacePropertiesKey as String: [:]] as CFDictionary
        XCTAssertEqual(CVPixelBufferCreate(nil, w, h, kCVPixelFormatType_32BGRA, attrs, &pixels), kCVReturnSuccess)
        let buffer = try XCTUnwrap(pixels)
        CVPixelBufferLockBaseAddress(buffer, [])
        memset(CVPixelBufferGetBaseAddress(buffer), 0x80, CVPixelBufferGetDataSize(buffer))
        CVPixelBufferUnlockBaseAddress(buffer, [])
        var format: CMVideoFormatDescription?
        CMVideoFormatDescriptionCreateForImageBuffer(allocator: nil, imageBuffer: buffer, formatDescriptionOut: &format)
        var timing = CMSampleTimingInfo(duration: CMTime(value: 1, timescale: 30), presentationTimeStamp: CMTime(seconds: t, preferredTimescale: 1_000_000_000),
                                        decodeTimeStamp: .invalid)
        var out: CMSampleBuffer?
        CMSampleBufferCreateReadyWithImageBuffer(allocator: nil, imageBuffer: buffer, formatDescription: try XCTUnwrap(format),
                                                 sampleTiming: &timing, sampleBufferOut: &out)
        return try XCTUnwrap(out)
    }

    private final class Said: @unchecked Sendable {
        let lock = NSLock()
        var words: [String] = []
        func add(_ w: String) { lock.withLock { words.append(w) } }
        var all: [String] { lock.withLock { words } }
    }

    private final class Got: @unchecked Sendable {
        let lock = NSLock()
        var shots: [CallShareImage] = []
        func add(_ s: CallShareImage) { lock.withLock { shots.append(s) } }
        var all: [CallShareImage] { lock.withLock { shots } }
    }

    func testTapSendsFiveASecondEachAJPEGAt1280() throws {
        let tap = CallCameraTap(), got = Got()
        tap.begin { got.add($0) }
        let start = CMClockGetTime(CMClockGetHostTimeClock()).seconds
        for i in 0..<30 {                                                       // 1 s of a 1080p camera at 30
            tap.take(try sample(1920, 1080, at: start + Double(i) / 30))
        }
        XCTAssertEqual(got.all.count, 5)
        for s in got.all {
            XCTAssertTrue((s.width, s.height) == (1280, 720))
            XCTAssertEqual(Array(s.jpeg.prefix(2)), [0xFF, 0xD8])
            XCTAssertLessThanOrEqual(s.jpeg.count, CallCameraJPEG.most)
        }
        XCTAssertEqual(got.all.map(\.capturedMs), got.all.map(\.capturedMs).sorted())
    }

    func testTapAfterEndSendsNothing() throws {
        let tap = CallCameraTap(), got = Got()
        tap.begin { got.add($0) }
        let t = CMClockGetTime(CMClockGetHostTimeClock()).seconds
        tap.take(try sample(640, 480, at: t))
        tap.end()
        tap.take(try sample(640, 480, at: t + 1))
        XCTAssertEqual(got.all.count, 1)
        XCTAssertTrue((got.all[0].width, got.all[0].height) == (640, 480))      // smaller than 1280: as it is
    }

    func testTapRestartSendsTheNextAtOnce() throws {
        let tap = CallCameraTap(), got = Got()
        tap.begin { got.add($0) }
        let t = CMClockGetTime(CMClockGetHostTimeClock()).seconds
        tap.take(try sample(640, 480, at: t))
        tap.take(try sample(640, 480, at: t + 0.05))                             // too soon
        tap.restart()                                                             // flipped: the other camera's first goes
        tap.take(try sample(640, 480, at: t + 0.06))
        XCTAssertEqual(got.all.count, 2)
    }

    // MARK: the camera itself, without one

    @MainActor
    func testStartWithoutCameraAccessSaysSoOnceAndStaysOff() {
        // tests never ask for the camera: here it's not allowed (or not asked), so it says so and doesn't run
        guard AVCaptureDevice.authorizationStatus(for: .video) != .authorized else { return }
        let camera = CallCamera(device: CallCameraDevice(id: "none", name: "Stand-in", facing: .front))
        let said = Got()
        let why = Said()
        camera.start({ said.add($0) }, failed: { why.add($0) })
        XCTAssertEqual(why.all, [CallCameraProblem.refused.words])
        XCTAssertFalse(camera.running)
        XCTAssertEqual(camera.problem, CallCameraProblem.refused.words)
        camera.stop()                                                             // stopping again says nothing more
        XCTAssertEqual(why.all.count, 1)
        XCTAssertTrue(said.all.isEmpty)
    }

    @MainActor
    func testTitleSaysWhichDevice() {
        let camera = CallCamera(device: CallCameraDevice(id: "x", name: "MacBook Pro Camera", facing: .other))
        #if os(iOS)
        XCTAssertEqual(camera.title, "\(UIDevice.current.model) Camera")         // "iPhone Camera", whichever way it faces
        #else
        XCTAssertEqual(camera.title, "MacBook Pro Camera")
        #endif
    }
}
