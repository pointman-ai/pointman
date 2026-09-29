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
        // the server knows it now: asking again is free
        let again: UploadStart = try await api.send("POST", "/api/uploads",
                                                     UploadStartBody(sha256: sha, size: data.count, mime: "video/mp4"))
        XCTAssertTrue(again.exists)
    }

    func testSmallUploadStillWorks() async throws {
        let data = random(1000)
        let sha = try await api.upload(data, mime: "image/jpeg")
        XCTAssertEqual(sha, sha256Hex(data))
    }
}
