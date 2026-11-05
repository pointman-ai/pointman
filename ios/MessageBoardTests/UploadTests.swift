import HTTPTypes
import Observation
import OpenAPIRuntime
import UIKit
import XCTest
@testable import MessageBoard

/// Uploads from the app's own networking code against a running server. With S3 storage behind it
/// (MB_STORAGE=s3) the parts go straight to the bucket; this also prints throughput for benchmarks.
final class UploadTests: XCTestCase {
    private var api: API!

    override func setUpWithError() throws {
        let env = ProcessInfo.processInfo.environment
        guard let server = env["DAILIES_SERVER"].flatMap(URL.init(string:)), let token = env["DAILIES_TOKEN"] else {
            throw XCTSkip("set TEST_RUNNER_DAILIES_SERVER and TEST_RUNNER_DAILIES_TOKEN")
        }
        api = API(baseURL: server, token: token)
    }

    private func random(_ bytes: Int) -> Data {
        var data = Data(count: bytes)
        data.withUnsafeMutableBytes { _ = SecRandomCopyBytes(kSecRandomDefault, bytes, $0.baseAddress!) }
        return data
    }

    func testUploadIsStoredAndVerified() async throws {
        let size = Int(ProcessInfo.processInfo.environment["DAILIES_UPLOAD_MB"] ?? "20")! << 20
        let data = random(size)
        var progress: [Double] = []
        let start = Date()
        let sha = try await api.upload(data, mime: "video/mp4") { progress.append($0) }
        let seconds = Date().timeIntervalSince(start)
        print(String(format: "UPLOAD-BENCH %.1f MB in %.2fs = %.2f MB/s", Double(size) / 1e6, seconds,
                     Double(size) / 1e6 / seconds))
        XCTAssertEqual(sha, sha256Hex(data))
        XCTAssertEqual(progress.last ?? 0, 1, accuracy: 0.0001)
        // core knows it now: uploading it again sends nothing, done at once
        var again: [Double] = []
        _ = try await api.upload(data, mime: "video/mp4") { again.append($0) }
        XCTAssertEqual(again, [1])
    }

    /// A file goes up from disk, a piece at a time (MB-886), and is stored as the same bytes as it would be from memory.
    func testFileUploadIsStoredAndVerified() async throws {
        let data = random(20 << 20 + 3)       // more than one 8 MiB part, and a short last one
        let url = FileManager.default.temporaryDirectory.appendingPathComponent("clip-\(UUID().uuidString).mov")
        try data.write(to: url)
        defer { try? FileManager.default.removeItem(at: url) }
        var progress: [Double] = []
        let sha = try await api.upload(file: url, mime: "video/quicktime") { progress.append($0) }
        XCTAssertEqual(sha, sha256Hex(data))
        XCTAssertEqual(progress.last ?? 0, 1, accuracy: 0.0001)
        var again: [Double] = []
        _ = try await api.upload(data, mime: "video/quicktime") { again.append($0) }
        XCTAssertEqual(again, [1], "core has it: the same bytes")
    }

    func testSmallUploadStillWorks() async throws {
        let data = random(1000)
        let sha = try await api.upload(data, mime: "image/jpeg")
        XCTAssertEqual(sha, sha256Hex(data))
    }

    /// A photo's progress moves on the main actor: URLSession says what it has sent from its own queue, and
    /// the upload's progress was set there, changing what SwiftUI draws off the main thread (iobugs, thread
    /// 7376). The Mac's uploader already hopped.
    @MainActor
    func testAPhotosProgressMovesOnTheMainThread() async throws {
        let side = 2400, noise = random(side * side * 4)    // noise, so its JPEG is megabytes, sent in many reports
        let cg = try XCTUnwrap(CGImage(width: side, height: side, bitsPerComponent: 8, bitsPerPixel: 32, bytesPerRow: side * 4,
                                       space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: CGBitmapInfo(rawValue: CGImageAlphaInfo.noneSkipLast.rawValue),
                                       provider: try XCTUnwrap(CGDataProvider(data: noise as CFData)), decode: nil,
                                       shouldInterpolate: false, intent: .defaultIntent))
        let photo = try XCTUnwrap(UIImage(cgImage: cg).pngData())
        let upload = PendingUpload(name: "photo.jpg", kind: "image")
        final class Changes: @unchecked Sendable {
            let lock = NSLock()
            var main = 0, elsewhere = 0
            func note() { lock.withLock { if Thread.isMainThread { main += 1 } else { elsewhere += 1 } } }
        }
        let changes = Changes()
        func watch() {
            withObservationTracking { _ = upload.progress } onChange: {
                changes.note()
                DispatchQueue.main.async { watch() }
            }
        }
        watch()
        _ = try await Uploader.image(photo, api: api, upload: upload)
        try await Task.sleep(for: .milliseconds(300))      // the last hops land
        XCTAssertGreaterThan(changes.main, 0, "the ring moved")
        XCTAssertEqual(changes.elsewhere, 0, "never off the main thread")
    }
}

/// MB-886 (James, thread 38012 [38116]): a camera clip of several GB "couldn't be opened", mapped whole into memory.
/// Uploads now read files a range at a time; these need no board.
final class UploadFromDiskTests: XCTestCase {
    private var url: URL!

    override func setUpWithError() throws {
        url = FileManager.default.temporaryDirectory.appendingPathComponent("clip-\(UUID().uuidString).mov")
    }

    override func tearDown() {
        try? FileManager.default.removeItem(at: url)
    }

    private func write(_ bytes: Int) throws -> Data {
        var data = Data(count: bytes)
        data.withUnsafeMutableBytes { _ = SecRandomCopyBytes(kSecRandomDefault, bytes, $0.baseAddress!) }
        try data.write(to: url)
        return data
    }

    func testAFilesHashIsItsBytesHash() throws {
        let data = try write(20 << 20 + 3)      // the hash reads 8 MiB at a time: two whole reads and a short one
        XCTAssertEqual(try sha256Hex(file: url), sha256Hex(data))
        try Data().write(to: url)
        XCTAssertEqual(try sha256Hex(file: url), sha256Hex(Data()))
    }

    func testAFileIsReadARangeAtATime() throws {
        let data = try write(10 << 20 + 5)
        let bytes = try FileBytes(url)
        XCTAssertEqual(bytes.count, data.count)
        XCTAssertEqual(try bytes.read(0..<(8 << 20)), data.subdata(in: 0..<(8 << 20)))
        XCTAssertEqual(try bytes.read((8 << 20)..<data.count), data.subdata(in: (8 << 20)..<data.count), "the short last part")
        XCTAssertThrowsError(try bytes.read((10 << 20)..<(11 << 20)), "past its end: never fewer bytes than asked for")
    }

    /// A 6 GiB file (sparse: no disk used) has a size and pieces from anywhere in it, without being read whole.
    func testAClipBiggerThanAnAppMayMapIsReadInPieces() throws {
        FileManager.default.createFile(atPath: url.path, contents: nil)
        let handle = try FileHandle(forWritingTo: url)
        let size: UInt64 = 6 << 30
        try handle.truncate(atOffset: size)
        try handle.seek(toOffset: size - 4)
        try handle.write(contentsOf: Data([1, 2, 3, 4]))
        try handle.close()
        let bytes = try FileBytes(url)
        XCTAssertEqual(bytes.count, Int(size))
        let last = try bytes.read((Int(size) - (8 << 20))..<Int(size))
        XCTAssertEqual(last.count, 8 << 20)
        XCTAssertEqual(Array(last.suffix(4)), [1, 2, 3, 4])
    }

    /// MB-888: an app that quit mid-upload left its 5 GB export in the temp folder; the next launch empties the
    /// uploads' own folder, and a copy made after it is made where it should be.
    func testCopiesLeftByAQuitAppGoAtLaunch() throws {
        let left = UploadScratch.file("mp4")
        try Data(repeating: 7, count: 1000).write(to: left)
        let mine = url!           // not one of the uploads' copies: never touched
        try Data([1]).write(to: mine)
        UploadScratch.sweep()
        XCTAssertFalse(FileManager.default.fileExists(atPath: left.path))
        XCTAssertTrue(FileManager.default.fileExists(atPath: mine.path))
        let next = UploadScratch.file("mov")
        XCTAssertEqual(next.deletingLastPathComponent().standardizedFileURL, UploadScratch.folder.standardizedFileURL)
        XCTAssertNoThrow(try Data([2]).write(to: next))
        try? FileManager.default.removeItem(at: next)
    }

    /// MB-888: a 3.98 GB camera clip's 1080p export came out at 5.03 GB. The smaller of the two goes up, and an
    /// export not used is removed; the original is never removed.
    func testTheSmallerOfAClipAndItsExportGoesUp() throws {
        let original = url!
        try Data(count: 1000).write(to: original)
        let bigger = UploadScratch.file("mp4")
        try Data(count: 1300).write(to: bigger)
        XCTAssertEqual(UploadScratch.smaller(export: bigger, original: original), original)
        XCTAssertFalse(FileManager.default.fileExists(atPath: bigger.path), "the export not used is removed")
        XCTAssertTrue(FileManager.default.fileExists(atPath: original.path))

        let smaller = UploadScratch.file("mp4")
        try Data(count: 400).write(to: smaller)
        XCTAssertEqual(UploadScratch.smaller(export: smaller, original: original), smaller)
        XCTAssertTrue(FileManager.default.fileExists(atPath: smaller.path))
        try? FileManager.default.removeItem(at: smaller)
    }

    /// MB-889: a cancelled export leaves a side file beside its output; removing the copy takes that too, and nothing else.
    func testRemovingACopyTakesItsSideFiles() throws {
        let copy = UploadScratch.file("mp4")
        let side = URL(fileURLWithPath: copy.path + ".sb-8ad5d44d-qrBI71-otherTracks.mp4")
        let other = UploadScratch.file("mp4")
        for file in [copy, side, other] { try Data([1]).write(to: file) }
        defer { try? FileManager.default.removeItem(at: other) }
        UploadScratch.remove(copy)
        XCTAssertFalse(FileManager.default.fileExists(atPath: copy.path))
        XCTAssertFalse(FileManager.default.fileExists(atPath: side.path))
        XCTAssertTrue(FileManager.default.fileExists(atPath: other.path))
    }

    /// MB-889: removing an upload's chip (or deleting its unsent post) cancels its work.
    @MainActor
    func testRemovingAnUploadCancelsIt() throws {
        let upload = PendingUpload(name: "video.mp4", kind: "video")
        upload.restart = {}
        upload.task = Task { try? await Task.sleep(for: .seconds(30)) }
        let task = try XCTUnwrap(upload.task)
        upload.cancel()
        XCTAssertTrue(task.isCancelled)
        XCTAssertNil(upload.task)
        XCTAssertNil(upload.restart, "nothing to retry once it's gone")
    }

    /// MB-889: a clip removed while it waits for the encoder skips its export when its turn comes, and the next goes.
    @MainActor
    func testARemovedClipSkipsItsTurn() async throws {
        let line = OneAtATime()
        final class Ran: @unchecked Sendable { var clips: [Int] = [] }
        let ran = Ran()
        let first = Task { @MainActor in try await line.run { try await Task.sleep(for: .milliseconds(100)); ran.clips.append(1) } }
        try await Task.sleep(for: .milliseconds(10))
        let second = Task { @MainActor in try await line.run { ran.clips.append(2) } }
        let third = Task { @MainActor in try await line.run { ran.clips.append(3) } }
        try await Task.sleep(for: .milliseconds(10))
        second.cancel()                                   // its chip removed while the first exports
        _ = await (first.result, second.result, third.result)
        XCTAssertEqual(ran.clips, [1, 3])
        if case .success = await second.result { XCTFail("a removed clip's turn throws CancellationError") }
    }

    /// MB-889 and MB-886: however a clip's upload ends, the phone's copy goes. A file that isn't a video fails before
    /// anything is sent, so this needs no board.
    @MainActor
    func testAClipsCopyGoesWhenItsUploadFails() async throws {
        let copy = UploadScratch.file("mov")
        try Data(repeating: 7, count: 4096).write(to: copy)
        let upload = PendingUpload(name: "video.mp4", kind: "video")
        let api = API(baseURL: URL(string: "https://nowhere.test")!, token: "unused")
        do {
            _ = try await Uploader.video(copy, api: api, upload: upload)
            XCTFail("that isn't a video")
        } catch {}
        XCTAssertFalse(FileManager.default.fileExists(atPath: copy.path))
    }

    /// A cancelled upload's hash stops at its next piece rather than reading the rest of a 5 GB file.
    func testACancelledHashStops() async throws {
        _ = try write(20 << 20)
        let file = url!
        let hashing = Task { () -> Error? in
            withUnsafeCurrentTask { $0?.cancel() }
            do { _ = try sha256Hex(file: file); return nil } catch { return error }
        }
        let stopped = await hashing.value
        XCTAssertTrue(stopped is CancellationError)
    }

    /// The phone's clips go through the encoder one at a time, in turn, the next after one that failed too.
    @MainActor
    func testExportsRunOneAtATimeInTurn() async throws {
        let line = OneAtATime()
        final class Log: @unchecked Sendable { var events: [String] = []; var running = 0, most = 0 }
        let log = Log()
        struct Failed: Error {}
        let clips = (1...3).map { n in
            Task { @MainActor in
                try await line.run {
                    log.running += 1
                    log.most = max(log.most, log.running)
                    log.events.append("start \(n)")
                    try await Task.sleep(for: .milliseconds(50))
                    log.running -= 1
                    log.events.append("end \(n)")
                    if n == 1 { throw Failed() }
                }
            }
        }
        for clip in clips { _ = await clip.result }
        XCTAssertEqual(log.most, 1, "never two at once")
        XCTAssertEqual(log.events.count, 6, "all three ran, the one after the failure too")
        for i in stride(from: 0, to: log.events.count, by: 2) {      // each ends before the next starts
            XCTAssertEqual(log.events[i].dropFirst(6), log.events[i + 1].dropFirst(4))
        }
    }
}

/// MB-223 (thread 1018 [3148]): a connection that goes silent is given up on in seconds, and the
/// request is asked again once, on a new session (a new connection) over HTTP/2.
final class WireTests: XCTestCase {
    /// A network where the first request to each path never answers (a connection the ISP dropped)
    /// and later ones do. It notes each request, and whether it said HTTP/3 was fine.
    final class Silent: URLProtocol, @unchecked Sendable {
        nonisolated(unsafe) static var seen: [(path: String, h3: Bool)] = []
        static let lock = NSLock()

        override class func canInit(with request: URLRequest) -> Bool { request.url?.host == "wire.test" }
        override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }

        override func startLoading() {
            let path = request.url?.path ?? ""
            let first: Bool = Self.lock.withLock {
                let first = !Self.seen.contains { $0.path == path }
                Self.seen.append((path, request.assumesHTTP3Capable))
                return first
            }
            if first || path.hasPrefix("/write-no-key") { return }   // silence: a dropped connection
            let answer = HTTPURLResponse(url: request.url!, statusCode: 200, httpVersion: "HTTP/2", headerFields: nil)!
            client?.urlProtocol(self, didReceive: answer, cacheStoragePolicy: .notAllowed)
            client?.urlProtocol(self, didLoad: Data("ok".utf8))
            client?.urlProtocolDidFinishLoading(self)
        }

        override func stopLoading() {}
    }

    override func setUp() {
        Silent.lock.withLock { Silent.seen = [] }
        Lost.lock.withLock { Lost.seen = [] }
    }

    /// A network where the first request to each path finds its connection gone (-1005: iOS sent it on a reused
    /// connection that had gone, James's answer in thread 1018 [14026]) and later ones are answered, a second
    /// later on /slow paths. /always-lost paths never get through.
    final class Lost: URLProtocol, @unchecked Sendable {
        nonisolated(unsafe) static var seen: [String] = []
        static let lock = NSLock()

        override class func canInit(with request: URLRequest) -> Bool { request.url?.host == "lost.test" }
        override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }

        override func startLoading() {
            let path = request.url?.path ?? ""
            let first: Bool = Self.lock.withLock {
                defer { Self.seen.append(path) }
                return !Self.seen.contains(path)
            }
            if first || path.hasPrefix("/always-lost") {
                client?.urlProtocol(self, didFailWithError: URLError(.networkConnectionLost))
                return
            }
            DispatchQueue.global().asyncAfter(deadline: .now() + (path.hasPrefix("/slow") ? 1 : 0)) { [self] in
                let answer = HTTPURLResponse(url: request.url!, statusCode: 200, httpVersion: "HTTP/2", headerFields: nil)!
                client?.urlProtocol(self, didReceive: answer, cacheStoragePolicy: .notAllowed)
                client?.urlProtocol(self, didLoad: Data("ok".utf8))
                client?.urlProtocolDidFinishLoading(self)
            }
        }

        override func stopLoading() {}
    }

    private func lostWire() -> Wire {
        Wire(timeout: 3, reads: 3) { $0.protocolClasses = [Lost.self] }
    }

    private func sends(_ path: String) -> Int { Lost.lock.withLock { Lost.seen.filter { $0 == path }.count } }

    /// Sent again after a lost connection only where a second send can't do anything twice (thread 1018 [14080]):
    /// reads, PUT and DELETE, a write with a key, and the POSTs core never takes twice; never a new post unkeyed.
    func testWhichRequestsAreSentAgain() {
        func req(_ method: String, key: Bool = false) -> URLRequest {
            var r = URLRequest(url: URL(string: "https://lost.test/x")!)
            r.httpMethod = method
            if key { r.setValue("k-1", forHTTPHeaderField: "Idempotency-Key") }
            return r
        }
        for method in ["GET", "HEAD", "PUT", "DELETE"] { XCTAssertTrue(Wire.repeatable(req(method)), method) }
        XCTAssertFalse(Wire.repeatable(req("POST")))
        XCTAssertFalse(Wire.repeatable(req("PATCH")))
        XCTAssertTrue(Wire.repeatable(req("POST", key: true)), "core answers a key's repeat with its first answer")
        XCTAssertTrue(Wire.repeatable(req("POST"), safe: true))
        for op in ["answerDecision", "settleDecision", "approveApproval", "denyApproval", "approvePermission", "declinePermission",
                   "updateThreadReadState", "updateChannelReadState", "updateInboxReadState", "acknowledgeNeedRecord",
                   "dismissNeedRecord", "completeFollow", "clearNeedsYou"] {
            XCTAssertTrue(BoardV1.repeatable.contains(op), op)
        }
        for op in ["createPost", "createThread", "createJob", "createFile", "createChannel", "runCommand", "tapAction", "createTerminal",
                   "createFollow", "updatePost", "createSecretVersion", "createPairing"] {
            XCTAssertFalse(BoardV1.repeatable.contains(op), op)
        }
    }

    /// Through the v1 client's transport: a decision's answer that lost its connection is sent once more and
    /// gets its answer; an unkeyed post isn't sent again; and an answer that loses it twice fails, sent twice only.
    func testALostAnswerIsSentAgainOnce() async throws {
        let transport = H3Transport(wire: lostWire())
        let base = URL(string: "https://lost.test")!
        func send(_ path: String, _ operation: String) async throws -> HTTPResponse {
            try await transport.send(HTTPRequest(method: .post, scheme: nil, authority: nil, path: path),
                                     body: HTTPBody("{\"choice\": 1}"), baseURL: base, operationID: operation).0
        }
        let answered = try await send("/answer", "answerDecision")
        XCTAssertEqual(answered.status.code, 200)
        XCTAssertEqual(sends("/answer"), 2, "lost once, then sent again")

        do {
            _ = try await send("/reply", "reply")
            XCTFail("an unkeyed post isn't sent again")
        } catch {
            XCTAssertEqual((error as? URLError)?.code, .networkConnectionLost)
        }
        XCTAssertEqual(sends("/reply"), 1)

        do {
            _ = try await send("/always-lost-answer", "answerDecision")
            XCTFail("lost twice: it fails")
        } catch {
            XCTAssertEqual(LoadFailure.line("Couldn't answer", error), "Couldn't answer: Lost the connection.")
        }
        XCTAssertEqual(sends("/always-lost-answer"), 2, "once more, never more")
    }

    /// "Trying again…" only if the second send is still going after 400 ms: a quick one goes unseen.
    @MainActor func testTryingAgainShowsOnlyWhenItTakesAWhile() async throws {
        let wire = lostWire()
        var shown: [Bool] = []
        _ = try await TryingAgain.watch({ shown.append($0) }) {
            try await wire.data(for: URLRequest(url: URL(string: "https://lost.test/quick")!))
        }
        try await Task.sleep(for: .milliseconds(600))
        XCTAssertEqual(shown, [], "answered at once the second time: nothing said")
        XCTAssertEqual(sends("/quick"), 2)

        let started = Date()
        _ = try await TryingAgain.watch({ shown.append($0) }) {
            try await wire.data(for: URLRequest(url: URL(string: "https://lost.test/slow")!))
        }
        XCTAssertEqual(shown, [true, false], "the second send took a second: said, then gone")
        XCTAssertGreaterThan(Date().timeIntervalSince(started), 0.9)
        _ = try await wire.data(for: URLRequest(url: URL(string: "https://lost.test/slow-unwatched")!))   // no one told
        XCTAssertEqual(shown, [true, false])
    }

    private func wire() -> Wire {
        Wire(timeout: 1, reads: 0.5) { $0.protocolClasses = [Silent.self] }
    }

    func testASilentReadIsAskedAgainOnANewConnectionOverHTTP2() async throws {
        let wire = wire()
        let first = wire.session
        var req = URLRequest(url: URL(string: "https://wire.test/read")!)
        req.assumesHTTP3Capable = true
        let started = Date()
        let (data, _) = try await wire.data(for: req)
        XCTAssertEqual(String(data: data, encoding: .utf8), "ok")
        XCTAssertLessThan(Date().timeIntervalSince(started), 3, "half a second of silence, then the retry")
        let seen = Silent.lock.withLock { Silent.seen }
        XCTAssertEqual(seen.map(\.path), ["/read", "/read"])
        XCTAssertEqual(seen.map(\.h3), [true, false], "the retry goes over HTTP/2")
        XCTAssertFalse(wire.session === first, "the session with the dead connection is retired")
    }

    func testAWriteWithAKeyIsAskedAgainAndOneWithoutIsNot() async throws {
        let wire = wire()
        var keyed = URLRequest(url: URL(string: "https://wire.test/write-key")!)
        keyed.httpMethod = "POST"
        keyed.setValue("k-1", forHTTPHeaderField: "Idempotency-Key")
        _ = try await wire.data(for: keyed)                        // core answers a repeat once per key

        var plain = URLRequest(url: URL(string: "https://wire.test/write-no-key")!)
        plain.httpMethod = "POST"
        do {
            _ = try await wire.data(for: plain)
            XCTFail("a write without a key isn't asked again")
        } catch {
            XCTAssertTrue(Wire.deadConnection(error))
        }
        let paths = Silent.lock.withLock { Silent.seen.map(\.path) }
        XCTAssertEqual(paths.filter { $0 == "/write-key" }.count, 2)
        XCTAssertEqual(paths.filter { $0 == "/write-no-key" }.count, 1)
    }

    func testWhatCountsAsADeadConnection() {
        XCTAssertTrue(Wire.deadConnection(URLError(.timedOut)))
        XCTAssertTrue(Wire.deadConnection(URLError(.networkConnectionLost)))
        XCTAssertFalse(Wire.deadConnection(URLError(.notConnectedToInternet)), "offline: a new connection won't help")
        XCTAssertFalse(Wire.deadConnection(URLError(.cancelled)))
        XCTAssertEqual(BoardV1.longPollWait, BoardV1.maxWait + 5)
    }

    /// Answers after a second: a long poll core held until something happened.
    final class Held: URLProtocol, @unchecked Sendable {
        override class func canInit(with request: URLRequest) -> Bool { request.url?.host == "held.test" }
        override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }
        override func startLoading() {
            DispatchQueue.global().asyncAfter(deadline: .now() + 1) { [self] in
                let answer = HTTPURLResponse(url: request.url!, statusCode: 200, httpVersion: "HTTP/2", headerFields: nil)!
                client?.urlProtocol(self, didReceive: answer, cacheStoragePolicy: .notAllowed)
                client?.urlProtocol(self, didLoad: Data("held".utf8))
                client?.urlProtocolDidFinishLoading(self)
            }
        }
        override func stopLoading() {}
    }

    /// A read that finds the connection dead retires its session, and a long poll on it stops at once
    /// rather than waiting out its own wait on the dead connection (review, thread 6216).
    func testALongPollStopsWhenItsSessionIsRetired() async throws {
        let wire = wire()                                                 // reads give up after half a second
        let started = Date()
        async let poll: (Data, URLResponse) = wire.data(for: URLRequest(url: URL(string: "https://wire.test/events")!), wait: 5)
        try await Task.sleep(for: .milliseconds(100))
        _ = try await wire.data(for: URLRequest(url: URL(string: "https://wire.test/read")!))   // silent, then asked again
        do {
            _ = try await poll
            XCTFail("the poll on the dead connection was stopped")
        } catch {
            XCTAssertEqual((error as? URLError)?.code, .cancelled)
        }
        XCTAssertLessThan(Date().timeIntervalSince(started), 2.5, "stopped with the session, not after its 5 s")
    }

    /// Back after longer than core keeps an idle connection: a new session, and the long poll on the old one
    /// stops (to ask again on the new); back sooner, the same connection (sprint, thread 6216).
    func testBackFromAwayTakesANewConnection() async throws {
        let wire = wire()
        let first = wire.session
        wire.wentAway()
        wire.cameBack()
        XCTAssertTrue(wire.session === first, "away a moment: the same connection")
        Wire.awayLimit = 0
        defer { Wire.awayLimit = 30 }
        async let poll: (Data, URLResponse) = wire.data(for: URLRequest(url: URL(string: "https://wire.test/away-events")!), wait: 5)
        try await Task.sleep(for: .milliseconds(150))
        wire.wentAway()
        try await Task.sleep(for: .milliseconds(20))
        wire.cameBack()
        XCTAssertFalse(wire.session === first, "away longer than core keeps it: a new connection")
        do {
            _ = try await poll
            XCTFail("the poll on the old connection stops")
        } catch {
            XCTAssertEqual((error as? URLError)?.code, .cancelled)
        }
    }

    /// Long polls share the app's Wire (and so its connection, which they keep busy) with a wait of
    /// their own: a read's half second of silence doesn't cut them off or retire the session.
    func testALongPollOnTheSharedWireWaitsItsOwnTime() async throws {
        let wire = Wire(timeout: 1, reads: 0.5) { $0.protocolClasses = [Held.self] }
        let first = wire.session
        let req = URLRequest(url: URL(string: "https://held.test/events")!)
        let (data, _) = try await wire.data(for: req, wait: 3)
        XCTAssertEqual(String(data: data, encoding: .utf8), "held")
        XCTAssertTrue(wire.session === first, "nothing died: the same session, the same connection")
        do {
            _ = try await wire.data(for: req)
            XCTFail("an ordinary read gives up after half a second")
        } catch {
            XCTAssertTrue(Wire.deadConnection(error))
        }
    }
}
