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

    func testSmallUploadStillWorks() async throws {
        let data = random(1000)
        let sha = try await api.upload(data, mime: "image/jpeg")
        XCTAssertEqual(sha, sha256Hex(data))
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

    override func setUp() { Silent.lock.withLock { Silent.seen = [] } }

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

    /// Counts what reaches the network, answering each after a moment.
    final class Counted: URLProtocol, @unchecked Sendable {
        nonisolated(unsafe) static var paths: [String] = []
        static let lock = NSLock()
        override class func canInit(with request: URLRequest) -> Bool { request.url?.host == "counted.test" }
        override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }
        override func startLoading() {
            Self.lock.withLock { Self.paths.append((request.httpMethod ?? "GET") + " " + (request.url?.path ?? "")) }
            DispatchQueue.global().asyncAfter(deadline: .now() + 0.2) { [self] in
                let answer = HTTPURLResponse(url: request.url!, statusCode: 200, httpVersion: "HTTP/2", headerFields: nil)!
                client?.urlProtocol(self, didReceive: answer, cacheStoragePolicy: .notAllowed)
                client?.urlProtocol(self, didLoad: Data(request.url!.path.utf8))
                client?.urlProtocolDidFinishLoading(self)
            }
        }
        override func stopLoading() {}
    }

    /// The same read asked twice at once goes out once, and both get its answer (sprint, thread 6216:
    /// the inbox 7 times at launch); other reads and every write go out as asked.
    func testTheSameReadAtOnceGoesOutOnce() async throws {
        Counted.lock.withLock { Counted.paths = [] }
        let wire = Wire(timeout: 2, reads: 2) { $0.protocolClasses = [Counted.self] }
        let inbox = URLRequest(url: URL(string: "https://counted.test/inbox")!)
        async let a = wire.data(for: inbox)
        async let b = wire.data(for: inbox)
        async let c = wire.data(for: URLRequest(url: URL(string: "https://counted.test/needs-you")!))
        let (one, two, three) = try await (a, b, c)
        XCTAssertEqual(String(data: one.0, encoding: .utf8), "/inbox")
        XCTAssertEqual(String(data: two.0, encoding: .utf8), "/inbox")
        XCTAssertEqual(String(data: three.0, encoding: .utf8), "/needs-you")
        var write = URLRequest(url: URL(string: "https://counted.test/posts")!)
        write.httpMethod = "POST"
        write.httpBody = Data("{}".utf8)
        async let w1 = wire.data(for: write)
        async let w2 = wire.data(for: write)
        _ = try await (w1, w2)
        let paths = Counted.lock.withLock { Counted.paths }
        XCTAssertEqual(paths.filter { $0 == "GET /inbox" }.count, 1, "asked twice at once, sent once")
        XCTAssertEqual(paths.filter { $0 == "GET /needs-you" }.count, 1)
        XCTAssertEqual(paths.filter { $0 == "POST /posts" }.count, 2, "writes are never shared")
        XCTAssertEqual(wire.sharedReads, 0, "nothing left waiting")
        _ = try await wire.data(for: inbox)
        XCTAssertEqual(Counted.lock.withLock { Counted.paths }.filter { $0 == "GET /inbox" }.count, 2, "asked again later, sent again")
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
