import Foundation
import ImageIO
import SwiftUI
import UIKit

/// Media is content-addressed (sha256), so a file downloaded once is valid
/// forever: images are cached on disk and in memory by hash, and "Save offline"
/// keeps videos and 3D files for viewing without a connection.
actor MediaCache {
    static let shared = MediaCache()

    private let memory = NSCache<NSString, UIImage>()
    private var inflight: [String: Task<UIImage?, Never>] = [:]
    let imageDir: URL
    let offlineDir: URL

    init() {
        let caches = FileManager.default.urls(for: .cachesDirectory, in: .userDomainMask)[0]
        imageDir = caches.appendingPathComponent("images", isDirectory: true)
        let support = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
        offlineDir = support.appendingPathComponent("offline", isDirectory: true)
        try? FileManager.default.createDirectory(at: imageDir, withIntermediateDirectories: true)
        try? FileManager.default.createDirectory(at: offlineDir, withIntermediateDirectories: true)
        memory.totalCostLimit = 200 * 1024 * 1024
    }

    /// An image, downsampled to `maxPixel` on its long side (nil = full size).
    func image(sha: String, url: URL, maxPixel: CGFloat?) async -> UIImage? {
        let key = "\(sha)-\(Int(maxPixel ?? 0))"
        if let hit = memory.object(forKey: key as NSString) { return hit }
        if let task = inflight[key] { return await task.value }
        let task = Task<UIImage?, Never> {
            let file = imageDir.appendingPathComponent(sha)
            if !FileManager.default.fileExists(atPath: file.path) {
                guard let (tmp, response) = try? await API.session.download(from: url),
                      (response as? HTTPURLResponse)?.statusCode == 200 else { return nil }
                try? FileManager.default.moveItem(at: tmp, to: file)
            }
            return MediaCache.decode(file, maxPixel: maxPixel)
        }
        inflight[key] = task
        let image = await task.value
        inflight[key] = nil
        if let image {
            memory.setObject(image, forKey: key as NSString, cost: Int(image.size.width * image.size.height * 4))
        }
        return image
    }

    private static func decode(_ file: URL, maxPixel: CGFloat?) -> UIImage? {
        guard let src = CGImageSourceCreateWithURL(file as CFURL, nil) else { return nil }
        var opts: [CFString: Any] = [kCGImageSourceCreateThumbnailFromImageAlways: true,
                                     kCGImageSourceCreateThumbnailWithTransform: true,
                                     kCGImageSourceShouldCacheImmediately: true]
        if let maxPixel { opts[kCGImageSourceThumbnailMaxPixelSize] = maxPixel }
        else if let props = CGImageSourceCopyPropertiesAtIndex(src, 0, nil) as? [CFString: Any],
                let w = props[kCGImagePropertyPixelWidth] as? CGFloat, let h = props[kCGImagePropertyPixelHeight] as? CGFloat {
            opts[kCGImageSourceThumbnailMaxPixelSize] = max(w, h)
        }
        guard let cg = CGImageSourceCreateThumbnailAtIndex(src, 0, opts as CFDictionary) else { return nil }
        return UIImage(cgImage: cg)
    }

    // MARK: offline files

    nonisolated func offlineURL(for file: FileRef) -> URL {
        let support = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
        let ext = file.fileExtension.isEmpty ? "bin" : file.fileExtension
        return support.appendingPathComponent("offline/\(file.sha256).\(ext)")
    }

    nonisolated func isOffline(_ file: FileRef) -> Bool {
        FileManager.default.fileExists(atPath: offlineURL(for: file).path)
    }

    /// Download a file for offline use (or to hand to Quick Look).
    func download(_ file: FileRef, from url: URL) async throws -> URL {
        let dest = offlineURL(for: file)
        if FileManager.default.fileExists(atPath: dest.path) { return dest }
        let (tmp, response) = try await API.session.download(from: url)
        guard (response as? HTTPURLResponse)?.statusCode == 200 else {
            throw APIError.http((response as? HTTPURLResponse)?.statusCode ?? 0, "download failed")
        }
        try? FileManager.default.removeItem(at: dest)
        try FileManager.default.moveItem(at: tmp, to: dest)
        return dest
    }

    func removeOffline(_ file: FileRef) {
        try? FileManager.default.removeItem(at: offlineURL(for: file))
    }

    func sizes() -> (images: Int64, offline: Int64) {
        (MediaCache.folderSize(imageDir), MediaCache.folderSize(offlineDir))
    }

    func clear(offline: Bool) {
        memory.removeAllObjects()
        for dir in offline ? [imageDir, offlineDir] : [imageDir] {
            try? FileManager.default.removeItem(at: dir)
            try? FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        }
    }

    private static func folderSize(_ url: URL) -> Int64 {
        let files = FileManager.default.enumerator(at: url, includingPropertiesForKeys: [.fileSizeKey])
        var total: Int64 = 0
        while let f = files?.nextObject() as? URL {
            total += Int64((try? f.resourceValues(forKeys: [.fileSizeKey]).fileSize) ?? 0)
        }
        return total
    }
}

/// An image from the server, cached by content hash.
struct RemoteImage: View {
    @Environment(AppModel.self) private var model
    let file: FileRef?
    var maxPixel: CGFloat? = 800
    var contentMode: ContentMode = .fill
    @State private var image: UIImage?
    @State private var failed = false

    var body: some View {
        ZStack {
            if let image {
                Image(uiImage: image).resizable().aspectRatio(contentMode: contentMode)
            } else {
                Rectangle().fill(.quaternary)
                    .overlay {
                        if failed { Image(systemName: "photo").foregroundStyle(.secondary) }
                        else if file != nil { ProgressView().controlSize(.small) }
                    }
            }
        }
        .task(id: file?.sha256) {
            guard let file, let api = model.api else { return }
            image = await MediaCache.shared.image(sha: file.sha256, url: api.url(file.url), maxPixel: maxPixel)
            failed = image == nil
        }
    }
}
