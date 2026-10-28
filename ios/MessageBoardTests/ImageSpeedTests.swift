import XCTest
@testable import MessageBoard

/// How long images take in the app itself (network, the cache, decoding), cold, against a real
/// server. Read-only. Prints IMAGE-BENCH lines; run with TEST_RUNNER_DAILIES_SERVER/_TOKEN.
final class ImageSpeedTests: XCTestCase {
    private var api: API!

    override func setUpWithError() throws {
        let env = ProcessInfo.processInfo.environment
        guard let server = env["DAILIES_SERVER"].flatMap(URL.init(string:)), let token = env["DAILIES_TOKEN"] else {
            throw XCTSkip("set TEST_RUNNER_DAILIES_SERVER and TEST_RUNNER_DAILIES_TOKEN")
        }
        api = API(baseURL: server, token: token)
    }

    /// The newest images' renditions in this role (ListFiles, newest first, 100 a page).
    private func files(role: String, count: Int, offset: Int) async throws -> [FileRef] {
        let v1 = BoardV1(api)
        let ws = try await v1.workspace().id
        var found: [FileRef] = [], after: String?
        repeat {
            guard case .ok(let ok) = try await v1.client.listFiles(path: .init(workspace_id: ws),
                                                                  query: .init(after: after, limit: 100, kind: "FILE_KIND_IMAGE"))
            else { break }
            let page = try ok.body.json
            found += (page.files ?? []).compactMap { f in f.latest?.renditions?.first { $0.role == role }.map { V1Models.fileRef($0) } }
            after = page.page?.next
        } while after != nil && found.count < offset + count
        return Array(found.dropFirst(offset).prefix(count))
    }

    private func time(_ label: String, _ files: [FileRef], maxPixel: CGFloat?) async {
        let start = Date()
        var firstDone: TimeInterval?
        await withTaskGroup(of: Void.self) { group in
            for f in files {
                group.addTask { [api] in _ = await MediaCache.shared.image(f, url: api!.url(f.url), maxPixel: maxPixel) }
            }
            for await _ in group { if firstDone == nil { firstDone = Date().timeIntervalSince(start) } }
        }
        print(String(format: "IMAGE-BENCH %@: %d images, first %.2fs, all %.2fs", label, files.count, firstDone ?? 0,
                     Date().timeIntervalSince(start)))
    }

    func testScreenfulOfImages() async throws {
        await MediaCache.shared.clear(offline: false)
        let thumbs = try await files(role: "thumb", count: 20, offset: 60)
        let full = try await files(role: "image", count: 6, offset: 60)
        await time("20 list thumbnails (cold)", thumbs, maxPixel: 240)
        await time("6 full images for file pages, screen size (cold)", full, maxPixel: 1280)
        await time("the same 6, sharper for zooming (cold)", full, maxPixel: 2560)
        await time("the same 20 thumbnails again (memory)", thumbs, maxPixel: 240)
        await MediaCache.shared.clear(offline: false)
        let mixed = try await files(role: "thumb", count: 12, offset: 100)
        let big = try await files(role: "image", count: 3, offset: 100)
        async let a: Void = time("12 thumbnails while 3 big images load", mixed, maxPixel: 240)
        async let b: Void = time("3 big images alongside", big, maxPixel: nil)
        _ = await (a, b)
    }
}

extension ImageSpeedTests {
    /// Where the time goes for full images: the download itself, then decoding.
    func testWhereTheTimeGoes() async throws {
        let full = try await files(role: "image", count: 6, offset: 60)
        for f in full {
            let t0 = Date()
            let (tmp, response) = try await API.session.download(from: api.media(f))
            let t1 = Date()
            let bytes = (try? FileManager.default.attributesOfItem(atPath: tmp.path)[.size] as? Int) ?? 0
            let src = CGImageSourceCreateWithURL(tmp as CFURL, nil)!
            let opts: [CFString: Any] = [kCGImageSourceCreateThumbnailFromImageAlways: true,
                                         kCGImageSourceCreateThumbnailWithTransform: true,
                                         kCGImageSourceShouldCacheImmediately: true,
                                         kCGImageSourceThumbnailMaxPixelSize: 2400]
            _ = CGImageSourceCreateThumbnailAtIndex(src, 0, opts as CFDictionary)
            let t2 = Date()
            let proto = (response as? HTTPURLResponse)?.value(forHTTPHeaderField: "alt-svc") != nil ? "alt-svc" : ""
            print(String(format: "IMAGE-DIAG %@ %.0f KB %dx%d: download %.2fs, decode %.2fs %@", f.name,
                         Double(bytes) / 1e3, f.width ?? 0, f.height ?? 0, t1.timeIntervalSince(t0),
                         t2.timeIntervalSince(t1), proto))
        }
    }
}
