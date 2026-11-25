import SwiftUI
import XCTest
@testable import MessageBoard

/// Saving a file to the phone (MB-915, Support/FileSaver.swift): the version's original is downloaded with progress
/// and Cancel into a folder of its own, then handed over by its own name, and the folder goes. What failed says so.
@MainActor
final class FileSaverTests: XCTestCase {
    private var folder: URL!

    override func setUp() async throws {
        folder = FileManager.default.temporaryDirectory.appendingPathComponent("save-tests-\(UUID().uuidString)", isDirectory: true)
    }

    override func tearDown() async throws {
        try? FileManager.default.removeItem(at: folder)
    }

    // MARK: what's saved

    private func version(_ files: [[String: Any]]) throws -> Version {
        let json: [String: Any] = ["id": 8372, "asset_id": 5108, "number": 3, "created_at": 0, "meta": [:], "note_count": 0, "files": files]
        return try API.decoder.decode(Version.self, from: JSONSerialization.data(withJSONObject: json))
    }

    private func file(_ role: String, _ name: String, _ mime: String, size: Int = 16_243_209) -> [String: Any] {
        ["role": role, "name": name, "mime": mime, "size": size, "sha256": "\(role)-\(name)", "url": "/media/\(role)/\(name)?e=1&s=x"]
    }

    private let api = API(baseURL: URL(string: "https://board.test")!, token: "unused")

    /// voice-demo.mp4 (file_5108 v3, shared as it is): its one `file` rendition, to Photos as a video.
    func testAVideoSharedAsItIsSavesItsOriginalToPhotosOrFiles() throws {
        let v = try version([file("file", "voice-demo.mp4", "video/mp4")])
        let save = try XCTUnwrap(Saveable.of(v, api: api))
        XCTAssertEqual(save.file.name, "voice-demo.mp4")
        XCTAssertEqual(save.url.absoluteString, "https://board.test/media/file/voice-demo.mp4?e=1&s=x", "its signed link")
        XCTAssertEqual(save.photos, .video)
        XCTAssertEqual(save.destinations, [.photos, .files, .share])
    }

    /// The original, not what was made from it: a scene's preview video isn't what's saved, the .blend is.
    func testTheOriginalWinsOverWhatWasMadeFromIt() throws {
        let scene = try version([file("video", "preview.mp4", "video/mp4"), file("thumb", "t.jpg", "image/jpeg"),
                                 file("file", "scene.blend", "application/octet-stream")])
        let save = try XCTUnwrap(Saveable.of(scene, api: api))
        XCTAssertEqual(save.file.name, "scene.blend")
        XCTAssertNil(save.photos, "Photos doesn't take a .blend")
        XCTAssertEqual(save.destinations, [.files, .share])

        let published = try version([file("poster", "p.jpg", "image/jpeg"), file("thumb", "t.jpg", "image/jpeg"),
                                     file("video", "cut.mov", "video/quicktime")])
        XCTAssertEqual(Saveable.of(published, api: api)?.file.name, "cut.mov", "published as a video: that file")
        XCTAssertEqual(Saveable.of(published, api: api)?.photos, .video)

        let still = try version([file("image", "frame.png", "image/png"), file("thumb", "t.jpg", "image/jpeg")])
        XCTAssertEqual(Saveable.of(still, api: api)?.photos, .image)
        let zip = try version([file("file", "frames.zip", "application/zip")])
        XCTAssertEqual(Saveable.of(zip, api: api)?.destinations, [.files, .share])
        let webm = try version([file("file", "clip.webm", "video/webm")])
        XCTAssertNil(Saveable.of(webm, api: api)?.photos, "a video this device doesn't play goes to Files")
        XCTAssertNil(Saveable.of(try version([file("page", "index.html", "text/html")]), api: api), "a page has no file to save")
        XCTAssertNil(Saveable.of(still, api: nil), "no board to fetch from")
    }

    func testItsSavedByItsOwnNameNeverAPath() {
        XCTAssertEqual(FileSaver.fileName("voice-demo.mp4"), "voice-demo.mp4")
        XCTAssertEqual(FileSaver.fileName("../../etc/passwd"), "passwd")
        XCTAssertEqual(FileSaver.fileName("a:b.png"), "a-b.png")
        XCTAssertEqual(FileSaver.fileName(".."), "file")
        XCTAssertEqual(FileSaver.fileName(""), "file")
    }

    // MARK: download, then hand over

    /// voice-demo.mp4 in two halves, with a pause between them for the test to look at the progress.
    func testItDownloadsWithProgressThenHandsTheFileItselfOver() async throws {
        let bytes = Data(repeating: 7, count: 4096)
        let downloads = FakeDownloads(bytes: bytes)
        let exports = FakeExports()
        let saver = FileSaver(downloads: downloads, exports: exports, folder: folder)
        exports.saver = saver
        let save = try XCTUnwrap(Saveable.of(try version([file("file", "voice-demo.mp4", "video/mp4", size: 4096)]), api: api))

        saver.save(save, to: .photos)
        XCTAssertEqual(saver.job?.name, "voice-demo.mp4")
        XCTAssertEqual(saver.job?.phase, .downloading(received: 0, total: 4096), "the size it was shared with, before the first bytes")
        try await until { saver.job?.phase == .downloading(received: 2048, total: 4096) }
        XCTAssertTrue(exports.handed.isEmpty, "nothing handed over mid-download")
        downloads.gate.open()
        await saver.finished()

        XCTAssertEqual(exports.handed.count, 1)
        let handed = try XCTUnwrap(exports.handed.first)
        XCTAssertEqual(handed.name, "voice-demo.mp4", "by its own name, so Files and the share sheet say it")
        XCTAssertEqual(handed.bytes, bytes, "the whole file, there when it's handed over")
        XCTAssertEqual(handed.destination, .photos)
        XCTAssertEqual(handed.media, .video)
        XCTAssertEqual(handed.phase, .handing)
        XCTAssertEqual(saver.job?.phase, .saved("Saved to Photos"))
        XCTAssertFalse(FileManager.default.fileExists(atPath: handed.path), "its copy goes once handed over")
        XCTAssertEqual(try FileManager.default.contentsOfDirectory(atPath: folder.path), [])
        XCTAssertEqual(downloads.urls, [save.url])

        let id = try XCTUnwrap(saver.job?.id)
        saver.seen(id)
        XCTAssertNil(saver.job, "the result goes once seen")
    }

    func testCancelStopsTheDownloadAndHandsNothingOver() async throws {
        let downloads = FakeDownloads(bytes: Data(count: 4096))
        let exports = FakeExports()
        let saver = FileSaver(downloads: downloads, exports: exports, folder: folder)
        let save = Saveable(file: try XCTUnwrap(try version([file("file", "voice-demo.mp4", "video/mp4")]).file("file")),
                            url: URL(string: "https://board.test/media/x")!)

        saver.save(save, to: .files)
        try await until { saver.job?.phase == .downloading(received: 2048, total: 4096) }
        saver.cancel()
        XCTAssertNil(saver.job, "Cancel puts it away at once")
        await downloads.stopped.wait()
        try await Task.sleep(for: .milliseconds(50))
        XCTAssertTrue(exports.handed.isEmpty)
        XCTAssertNil(saver.job, "a cancelled save says nothing after")
        XCTAssertEqual(try FileManager.default.contentsOfDirectory(atPath: folder.path), [], "its copy goes")
    }

    func testAFailedDownloadSaysWhatFailed() async throws {
        let downloads = FakeDownloads(bytes: Data(count: 10), failure: SaveFailure.http(403))
        let exports = FakeExports()
        let saver = FileSaver(downloads: downloads, exports: exports, folder: folder)
        let save = try XCTUnwrap(Saveable.of(try version([file("file", "voice-demo.mp4", "video/mp4")]), api: api))

        saver.save(save, to: .photos)
        await saver.finished()
        XCTAssertEqual(saver.job?.phase, .failed("Couldn't download voice-demo.mp4: The download answered HTTP 403."))
        XCTAssertTrue(exports.handed.isEmpty)
        XCTAssertEqual(try FileManager.default.contentsOfDirectory(atPath: folder.path), [])
    }

    /// Retry on a failed save: the same file, downloaded afresh, to the same place.
    func testRetrySavesTheSameFileToTheSamePlace() async throws {
        let downloads = FakeDownloads(bytes: Data(repeating: 1, count: 64), failure: SaveFailure.http(403), fails: 1, gated: false)
        let exports = FakeExports()
        let saver = FileSaver(downloads: downloads, exports: exports, folder: folder)
        let save = try XCTUnwrap(Saveable.of(try version([file("file", "voice-demo.mp4", "video/mp4", size: 64)]), api: api))

        saver.retry()
        XCTAssertNil(saver.job, "nothing to retry")
        saver.save(save, to: .files)
        await saver.finished()
        guard case .failed = saver.job?.phase else { return XCTFail("the first download fails") }
        saver.retry()
        XCTAssertEqual(saver.job?.phase, .downloading(received: 0, total: 64), "it starts again at once")
        await saver.finished()
        XCTAssertEqual(saver.job?.phase, .saved("Saved to Files"))
        XCTAssertEqual(downloads.urls, [save.url, save.url])
        XCTAssertEqual(exports.handed.map(\.destination), [.files])
        XCTAssertEqual(exports.handed.first?.bytes, Data(repeating: 1, count: 64))
        saver.retry()
        XCTAssertEqual(downloads.urls.count, 2, "a save that worked isn't saved again")
    }

    func testARefusalWhenHandingOverSaysWhatFailed() async throws {
        let exports = FakeExports()
        exports.failure = SaveFailure.photosNotAllowed
        let saver = FileSaver(downloads: FakeDownloads(bytes: Data(count: 10), gated: false), exports: exports, folder: folder)
        let save = try XCTUnwrap(Saveable.of(try version([file("file", "voice-demo.mp4", "video/mp4")]), api: api))

        saver.save(save, to: .photos)
        await saver.finished()
        XCTAssertEqual(saver.job?.phase, .failed("Photos didn't take voice-demo.mp4: Pointman may not add to Photos. "
                                                 + "Allow it in Settings › Pointman › Photos."))
    }

    /// Closing the export picker or the share sheet is no failure: nothing's said.
    func testBackingOutOfThePickerSaysNothing() async throws {
        let exports = FakeExports()
        exports.answer = false
        let saver = FileSaver(downloads: FakeDownloads(bytes: Data(count: 10), gated: false), exports: exports, folder: folder)
        let save = try XCTUnwrap(Saveable.of(try version([file("file", "frames.zip", "application/zip")]), api: api))

        saver.save(save, to: .files)
        await saver.finished()
        XCTAssertEqual(exports.handed.map(\.destination), [.files])
        XCTAssertNil(exports.handed.first?.media)
        XCTAssertNil(saver.job)
    }

    /// A second save stops the first: only the second is handed over.
    func testANewSaveStopsTheOneUnderWay() async throws {
        let first = FakeDownloads(bytes: Data(count: 4096))
        let exports = FakeExports()
        let saver = FileSaver(downloads: first, exports: exports, folder: folder)
        let a = try XCTUnwrap(Saveable.of(try version([file("file", "a.mp4", "video/mp4")]), api: api))
        let b = try XCTUnwrap(Saveable.of(try version([file("file", "b.png", "image/png")]), api: api))

        saver.save(a, to: .photos)
        try await until { saver.job?.phase == .downloading(received: 2048, total: 4096) }
        saver.save(b, to: .share)
        await first.stopped.wait()
        first.gate.open()
        await saver.finished()
        XCTAssertEqual(exports.handed.map(\.name), ["b.png"])
        XCTAssertEqual(saver.job?.phase, .saved("Shared"))
    }

    // MARK: the real download

    /// On a URLSession: the bytes land in the file, a refusal is its HTTP status, and Cancel stops it.
    func testTheSessionDownloadLandsTheBytesOrSaysTheStatus() async throws {
        let config = URLSessionConfiguration.ephemeral
        config.protocolClasses = [SaveStub.self]
        let session = URLSession(configuration: config)
        let downloads = URLSessionDownloads(session: { session })
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)

        let out = folder.appendingPathComponent("voice-demo.mp4")
        let seen = Seen()
        try await downloads.download(URL(string: "https://save.test/ok")!, to: out) { got, total in seen.add(got, total) }
        XCTAssertEqual(try Data(contentsOf: out), SaveStub.body)
        XCTAssertEqual(seen.last?.0, Int64(SaveStub.body.count), "its progress reaches the end")
        XCTAssertEqual(seen.last?.1, Int64(SaveStub.body.count), "out of its Content-Length")

        do {
            try await downloads.download(URL(string: "https://save.test/gone")!, to: folder.appendingPathComponent("x")) { _, _ in }
            XCTFail("a 403 is no file")
        } catch {
            XCTAssertEqual(error as? SaveFailure, .http(403))
        }
        XCTAssertFalse(FileManager.default.fileExists(atPath: folder.appendingPathComponent("x").path))

        let silent = Task { try await downloads.download(URL(string: "https://save.test/silent")!, to: folder.appendingPathComponent("y")) { _, _ in } }
        try await Task.sleep(for: .milliseconds(200))
        silent.cancel()
        let started = Date()
        do {
            try await silent.value
            XCTFail("cancelled")
        } catch {
            XCTAssertEqual((error as? URLError)?.code, .cancelled)
        }
        XCTAssertLessThan(Date().timeIntervalSince(started), 2, "Cancel stops it at once")
    }

    // MARK: how it looks

    /// A post's card for voice-demo.mp4, a picture's and a .zip's, each with its Save button beside the title bar, and
    /// the bar at the bottom of the screen: mid-download, saved, failed. PNGs in the simulator's tmp ("render: …").
    func testRenderTheCardsAndTheProgress() async throws {
        UserDefaults.standard.set("https://board.test", forKey: "DailiesServer")    // a board for the model's api (DEBUG)
        UserDefaults.standard.set("unused", forKey: "DailiesToken")
        defer {
            UserDefaults.standard.removeObject(forKey: "DailiesServer")
            UserDefaults.standard.removeObject(forKey: "DailiesToken")
        }
        let model = AppModel()
        XCTAssertNotNil(model.api)
        func post(_ id: Int, _ title: String, _ kind: String, _ files: [[String: Any]]) throws -> Message {
            let asset: [String: Any] = ["id": id, "path": "shared/voice-shoot/\(title)", "title": title, "kind": kind,
                                        "project": ["slug": "shared", "name": "shared"], "created_at": 0, "updated_at": 0,
                                        "version_count": 3, "open_notes": 0]
            let version: [String: Any] = ["id": id * 10, "asset_id": id, "number": 3, "created_at": 0, "meta": [:], "note_count": 0, "files": files]
            let json: [String: Any] = ["id": id, "channel_id": 3, "thread_id": 4159, "body": "", "kind": "message", "meta": [:],
                                       "created_at": 0, "deleted": false, "reply_count": 0, "reactions": [], "mentions": [],
                                       "attachments": [["asset": asset, "version": version]], "attachment_count": 1]
            return try API.decoder.decode(Message.self, from: JSONSerialization.data(withJSONObject: json))
        }
        let posts = try [post(5108, "voice-demo.mp4", "other", [file("file", "voice-demo.mp4", "video/mp4")]),
                         post(5109, "frame.png", "image", [file("image", "frame.png", "image/png", size: 2_400_000)]),
                         post(5110, "frames.zip", "other", [file("file", "frames.zip", "application/zip", size: 48_000_000)])]
        let cards = VStack(alignment: .leading, spacing: 16) {
            ForEach(posts) { AttachmentsView(message: $0) }
        }.padding(16)

        let downloads = FakeDownloads(bytes: Data(count: 16_243_209))
        let saver = FileSaver(downloads: downloads, exports: FakeExports(), folder: folder)
        let video = try XCTUnwrap(Saveable.of(posts[0].attachments[0].version, api: model.api))
        saver.save(video, to: .photos)
        try await until { saver.job?.phase == .downloading(received: 8_121_604, total: 16_243_209) }
        try await shoot("save-downloading", cards, saver, .light, model)
        downloads.gate.open()
        await saver.finished()
        try await shoot("save-saved", cards, saver, .dark, model)

        let failing = FileSaver(downloads: FakeDownloads(bytes: Data(), failure: SaveFailure.http(403)), exports: FakeExports(), folder: folder)
        failing.save(video, to: .photos)
        await failing.finished()
        try await shoot("save-failed", cards, failing, .light, model)
        try await shoot("save-failed-dark", cards, failing, .dark, model)
        try await shoot("save-failed-ax5", Color.clear, failing, .light, model, size: .accessibility5)
        try await shoot("save-failed-ax5-dark", Color.clear, failing, .dark, model, size: .accessibility5)

        let long = FakeDownloads(bytes: Data(count: 16_243_209))
        let downloading = FileSaver(downloads: long, exports: FakeExports(), folder: folder)
        downloading.save(video, to: .photos)
        try await until { downloading.job?.phase == .downloading(received: 8_121_604, total: 16_243_209) }
        try await shoot("save-downloading-ax5-dark", Color.clear, downloading, .dark, model, size: .accessibility5)
        downloading.cancel()
        long.gate.open()
    }

    /// The screen as the simulator draws it, UIKit's controls included (the Save menu, the progress bar).
    private func shoot<V: View>(_ name: String, _ view: V, _ saver: FileSaver, _ scheme: ColorScheme, _ model: AppModel,
                                size: DynamicTypeSize = .large) async throws {
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        let window = UIWindow(windowScene: scene)
        window.windowLevel = .alert + 1
        window.overrideUserInterfaceStyle = scheme == .dark ? .dark : .light
        window.rootViewController = UIHostingController(rootView: view
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
            .overlay(alignment: .bottom) { SaveProgress(saver: saver) }       // as the root has it (saveProgress)
            .background(scheme == .dark ? Color.black : Color.white)
            .environment(model)
            .dynamicTypeSize(size))
        window.makeKeyAndVisible()
        try await Task.sleep(for: .milliseconds(700))
        let image = UIGraphicsImageRenderer(bounds: window.bounds).image { _ in
            window.drawHierarchy(in: window.bounds, afterScreenUpdates: true)
        }
        window.isHidden = true
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent("save-renders", isDirectory: true)
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        let url = dir.appendingPathComponent("\(name).png")
        try XCTUnwrap(image.pngData()).write(to: url)
        print("render:", url.path)
    }

    // MARK: helpers

    private func until(_ timeout: TimeInterval = 5, _ check: () -> Bool) async throws {
        let end = Date().addingTimeInterval(timeout)
        while !check() {
            guard Date() < end else { return XCTFail("waited \(timeout) s") }
            try await Task.sleep(for: .milliseconds(10))
        }
    }
}

/// Writes half the bytes, says so, waits at its gate (or until cancelled), then writes the rest.
private final class FakeDownloads: SaveDownloads, @unchecked Sendable {
    let bytes: Data
    let failure: Error?
    let gate = Gate()
    let stopped = Gate()
    private let gated: Bool
    private let lock = NSLock()
    private var seen: [URL] = []
    var urls: [URL] { lock.withLock { seen } }

    /// how many downloads fail with `failure` before they work
    private let fails: Int

    init(bytes: Data, failure: Error? = nil, fails: Int = .max, gated: Bool = true) {
        self.bytes = bytes
        self.failure = failure
        self.fails = fails
        self.gated = gated
    }

    func download(_ url: URL, to file: URL, progress: @escaping @Sendable (Int64, Int64?) -> Void) async throws {
        let attempt: Int = lock.withLock { seen.append(url); return seen.count }
        if let failure, attempt <= fails { throw failure }
        let total = Int64(bytes.count)
        progress(total / 2, total)
        if gated {
            await withTaskCancellationHandler { await gate.wait() } onCancel: { gate.open() }
            if Task.isCancelled {
                stopped.open()
                throw CancellationError()
            }
        }
        try bytes.write(to: file)
        progress(total, total)
    }
}

@MainActor
private final class FakeExports: SaveExports {
    struct Handed {
        let name: String
        let path: String
        let bytes: Data?
        let destination: FileSaver.Destination
        let media: Saveable.Media?
        let phase: FileSaver.Phase?
    }
    var handed: [Handed] = []
    var answer = true
    var failure: Error?

    func export(_ file: URL, to destination: FileSaver.Destination, as media: Saveable.Media?) async throws -> Bool {
        handed.append(Handed(name: file.lastPathComponent, path: file.path, bytes: try? Data(contentsOf: file),
                             destination: destination, media: media, phase: saver?.job?.phase))
        if let failure { throw failure }
        return answer
    }

    /// the saver handing over, to note its phase then
    weak var saver: FileSaver?
}

/// Opens once; everyone waiting goes on.
private final class Gate: @unchecked Sendable {
    private let lock = NSLock()
    private var isOpen = false
    private var waiting: [CheckedContinuation<Void, Never>] = []

    func open() {
        let go: [CheckedContinuation<Void, Never>] = lock.withLock {
            isOpen = true
            defer { waiting = [] }
            return waiting
        }
        go.forEach { $0.resume() }
    }

    func wait() async {
        await withCheckedContinuation { c in
            let now: Bool = lock.withLock {
                if isOpen { return true }
                waiting.append(c)
                return false
            }
            if now { c.resume() }
        }
    }
}

private final class Seen: @unchecked Sendable {
    private let lock = NSLock()
    private var all: [(Int64, Int64?)] = []
    func add(_ got: Int64, _ total: Int64?) { lock.withLock { all.append((got, total)) } }
    var last: (Int64, Int64?)? { lock.withLock { all.max { $0.0 < $1.0 } } }
}

/// /ok: 256 KB in four pieces, with its length; /gone: 403; /silent: never answers.
final class SaveStub: URLProtocol, @unchecked Sendable {
    static let body = Data((0..<262_144).map { UInt8($0 % 251) })

    override class func canInit(with request: URLRequest) -> Bool { request.url?.host == "save.test" }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }

    override func startLoading() {
        switch request.url?.path {
        case "/ok":
            let answer = HTTPURLResponse(url: request.url!, statusCode: 200, httpVersion: "HTTP/2",
                                         headerFields: ["Content-Length": "\(Self.body.count)", "Content-Type": "video/mp4"])!
            client?.urlProtocol(self, didReceive: answer, cacheStoragePolicy: .notAllowed)
            let piece = Self.body.count / 4
            for i in 0..<4 { client?.urlProtocol(self, didLoad: Self.body.subdata(in: i * piece..<(i + 1) * piece)) }
            client?.urlProtocolDidFinishLoading(self)
        case "/gone":
            let answer = HTTPURLResponse(url: request.url!, statusCode: 403, httpVersion: "HTTP/2", headerFields: nil)!
            client?.urlProtocol(self, didReceive: answer, cacheStoragePolicy: .notAllowed)
            client?.urlProtocol(self, didLoad: Data("<Error>expired</Error>".utf8))
            client?.urlProtocolDidFinishLoading(self)
        default:
            break                                         // silence
        }
    }

    override func stopLoading() {}
}
