import AVFoundation
import Foundation
import ImageIO
import SwiftUI
import UIKit
import UniformTypeIdentifiers

/// The sizes the server resizes images to (`/media/...?w=`), matching server/renditions.py.
/// Asking for the size an image is shown at, instead of the original, makes a big render a
/// few hundred KB of WebP rather than several MB of PNG: the difference between instant and
/// seconds from the other side of the world.
enum Rendition {
    static let widths = [160, 320, 640, 1280, 1920, 2560]
    private static let resizable: Set<String> = ["image/png", "image/jpeg", "image/webp", "image/gif",
                                                 "image/tiff", "image/bmp"]
    private static let extensions: Set<String> = ["png", "jpg", "jpeg", "webp", "gif", "tif", "tiff", "bmp"]

    static func snap(_ px: CGFloat) -> Int { widths.first { CGFloat($0) >= px } ?? widths[widths.count - 1] }

    /// The width to ask the server for, or nil for the original (already that small, or not
    /// an image the server resizes).
    static func width(for file: FileRef, maxPixel: CGFloat?) -> Int? {
        guard let maxPixel else { return nil }
        let w = snap(maxPixel)
        if let fw = file.width, let fh = file.height, max(fw, fh) <= w { return nil }
        guard file.mime.map(resizable.contains) ?? extensions.contains(file.fileExtension) else { return nil }
        return w
    }
}

/// Media is content-addressed (sha256), so a file downloaded once is valid
/// forever: images are cached on disk and in memory by hash (and size), and
/// "Save offline" keeps videos and 3D files for viewing without a connection.
///
/// Downloads and decoding run off the actor, side by side; the actor only keeps
/// track of what's in flight. Memory lookups are synchronous, so an image that's
/// already been shown appears without a placeholder flashing first.
actor MediaCache {
    /// Whether files may be fetched ahead now, and whether whole documents may.
    typealias AheadGate = @MainActor @Sendable () -> (open: Bool, whole: Bool)

    static let shared = MediaCache()

    nonisolated(unsafe) private let memory = NSCache<NSString, UIImage>()
    /// the biggest image decoded so far for each file: shown while a sharper one loads
    nonisolated(unsafe) private let best = NSCache<NSString, UIImage>()
    private var inflight: [String: Task<UIImage?, Never>] = [:]
    private var prefetching = 0
    private var prefetchQueue: [(FileRef, URL, CGFloat?)] = []
    /// new posts' files on their way to this device's disk (`ahead`), the newest first, and those asked for this launch
    private(set) var aheadLine: [(FileRef, URL, CGFloat?)] = []
    private var aheadAsked: Set<String> = []
    private var aheadRunning = false
    private var aheadGate: AheadGate = { (true, true) }
    nonisolated let imageDir: URL
    let offlineDir: URL

    init() {
        let caches = FileManager.default.urls(for: .cachesDirectory, in: .userDomainMask)[0]
        imageDir = caches.appendingPathComponent("images", isDirectory: true)
        let support = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
        offlineDir = support.appendingPathComponent("offline", isDirectory: true)
        try? FileManager.default.createDirectory(at: imageDir, withIntermediateDirectories: true)
        try? FileManager.default.createDirectory(at: offlineDir, withIntermediateDirectories: true)
        memory.totalCostLimit = 250 * 1024 * 1024
        best.totalCostLimit = 120 * 1024 * 1024
    }

    /// `still`: a video's first frame made here (`still(_:url:maxPixel:)`), not the file itself.
    nonisolated static func key(_ file: FileRef, _ maxPixel: CGFloat?, still: Bool = false) -> String {
        "\(file.sha256)\(still ? "-still" : "")-\(Int(maxPixel ?? 0))"
    }

    /// Already in memory at this size: no waiting.
    nonisolated func cached(_ file: FileRef, maxPixel: CGFloat?, still: Bool = false) -> UIImage? {
        memory.object(forKey: MediaCache.key(file, maxPixel, still: still) as NSString)
    }

    /// The sharpest version of this file already in memory, at any size.
    nonisolated func anyCached(_ sha: String?) -> UIImage? {
        sha.flatMap { best.object(forKey: $0 as NSString) }
    }

    /// An image, downsampled to `maxPixel` on its long side (nil = full size). `url` is the
    /// file's own link; the right size is asked for here.
    func image(_ file: FileRef, url: URL, maxPixel: CGFloat?, priority: TaskPriority = .userInitiated) async -> UIImage? {
        let key = MediaCache.key(file, maxPixel)
        if let hit = memory.object(forKey: key as NSString) { return hit }
        if let task = inflight[key] { return await task.value }
        let dir = imageDir
        let task = Task.detached(priority: priority) { () -> UIImage? in
            guard let source = await MediaCache.source(file, url: url, maxPixel: maxPixel, dir: dir) else { return nil }
            return MediaCache.decode(source, maxPixel: maxPixel)
        }
        inflight[key] = task
        let image = await task.value
        inflight[key] = nil
        if let image { remember(image, key: key, sha: file.sha256) }
        return image
    }

    /// A video's first frame, for a video shared as it is (no poster came with it: `Version.original`):
    /// made here from the file (AVAssetImageGenerator reads just its start), kept beside the images as
    /// `<hash>-still`, so each video's is made once.
    func still(_ file: FileRef, url: URL, maxPixel: CGFloat?) async -> UIImage? {
        let key = MediaCache.key(file, maxPixel, still: true)
        if let hit = memory.object(forKey: key as NSString) { return hit }
        if let task = inflight[key] { return await task.value }
        let made = imageDir.appendingPathComponent("\(file.sha256)-still")
        let task = Task.detached(priority: .userInitiated) { () -> UIImage? in
            if !FileManager.default.fileExists(atPath: made.path) {
                guard let frame = await MediaCache.firstFrame(url) else { return nil }
                MediaCache.writeJPEG(frame, to: made)
            }
            return MediaCache.decode(made, maxPixel: maxPixel)
        }
        inflight[key] = task
        let image = await task.value
        inflight[key] = nil
        if let image { remember(image, key: key, sha: "\(file.sha256)-still") }
        return image
    }

    /// The frame a video starts on, at most 1280 px on its long side; nil when it can't be read.
    nonisolated static func firstFrame(_ url: URL) async -> CGImage? {
        let generator = AVAssetImageGenerator(asset: AVURLAsset(url: url))
        generator.appliesPreferredTrackTransform = true
        generator.maximumSize = CGSize(width: 1280, height: 1280)
        return try? await generator.image(at: .zero).image
    }

    /// Written aside and moved in, so a reader never decodes half a file.
    private nonisolated static func writeJPEG(_ image: CGImage, to url: URL) {
        let part = url.appendingPathExtension("part-\(UUID().uuidString)")
        guard let dest = CGImageDestinationCreateWithURL(part as CFURL, UTType.jpeg.identifier as CFString, 1, nil) else { return }
        CGImageDestinationAddImage(dest, image, [kCGImageDestinationLossyCompressionQuality: 0.85] as CFDictionary)
        if CGImageDestinationFinalize(dest) { try? FileManager.default.moveItem(at: part, to: url) }
        try? FileManager.default.removeItem(at: part)
    }

    private nonisolated func remember(_ image: UIImage, key: String, sha: String) {
        let cost = Int(image.size.width * image.scale * image.size.height * image.scale * 4)
        memory.setObject(image, forKey: key as NSString, cost: cost)
        let px = max(image.size.width, image.size.height) * image.scale
        if let old = best.object(forKey: sha as NSString),
           max(old.size.width, old.size.height) * old.scale >= px { return }
        best.setObject(image, forKey: sha as NSString, cost: cost)
    }

    /// A file on disk to decode: this size if it's been downloaded, else the original or a
    /// bigger size already here (no network), else downloaded now.
    private static func source(_ file: FileRef, url: URL, maxPixel: CGFloat?, dir: URL) async -> URL? {
        let fm = FileManager.default
        let width = Rendition.width(for: file, maxPixel: maxPixel)
        let name = width.map { "\(file.sha256)-\($0)" } ?? file.sha256
        let exact = dir.appendingPathComponent(name)
        if fm.fileExists(atPath: exact.path) { return exact }
        if let width {
            let original = dir.appendingPathComponent(file.sha256)
            if fm.fileExists(atPath: original.path) { return original }
            for w in Rendition.widths where w > width {
                let bigger = dir.appendingPathComponent("\(file.sha256)-\(w)")
                if fm.fileExists(atPath: bigger.path) { return bigger }
            }
        }
        var comps = URLComponents(url: url, resolvingAgainstBaseURL: true)
        if let width {
            let items = comps?.queryItems ?? []
            comps?.queryItems = items + [URLQueryItem(name: "w", value: String(width))]
        }
        guard let remote = comps?.url,
              let (tmp, response) = try? await API.session.download(from: remote),
              (response as? HTTPURLResponse)?.statusCode == 200 else { return nil }
        try? fm.moveItem(at: tmp, to: exact)
        return fm.fileExists(atPath: exact.path) ? exact : nil
    }

    /// Fetch images ahead of being shown (the next pages, the rest of a channel), a few at a
    /// time and after anything on screen.
    func prefetch(_ items: [(FileRef, URL, CGFloat?)]) {
        let wanted = items.filter { cached($0.0, maxPixel: $0.2) == nil && inflight[MediaCache.key($0.0, $0.2)] == nil }
        prefetchQueue.removeAll { q in wanted.contains { $0.0.sha256 == q.0.sha256 && $0.2 == q.2 } }
        prefetchQueue.insert(contentsOf: wanted, at: 0)       // the newest wishes first
        if prefetchQueue.count > 60 { prefetchQueue.removeLast(prefetchQueue.count - 60) }
        pumpPrefetch()
    }

    private func pumpPrefetch() {
        while prefetching < 4, !prefetchQueue.isEmpty {
            let (file, url, px) = prefetchQueue.removeFirst()
            prefetching += 1
            Task {
                _ = await self.image(file, url: url, maxPixel: px, priority: .utility)
                await self.prefetchDone()
            }
        }
    }

    private func prefetchDone() {
        prefetching -= 1
        pumpPrefetch()
    }

    /// New posts' files put on disk before they're opened (MB-1245), the newest first: one at a time, and only while no
    /// picture is being fetched for the screen. Not decoded, so they take no memory until they're shown. `gate` is asked
    /// before each file: the line waits while it's shut (a call, Low Power Mode, Low Data Mode).
    func ahead(_ items: [(FileRef, URL, CGFloat?)], gate: @escaping AheadGate) {
        aheadGate = gate
        aheadLine.insert(contentsOf: items.filter { aheadAsked.insert(MediaCache.key($0.0, $0.2)).inserted }, at: 0)
        if aheadLine.count > 60 { aheadLine.removeLast(aheadLine.count - 60) }
        guard !aheadRunning, !aheadLine.isEmpty else { return }
        aheadRunning = true
        Task(priority: .utility) {
            while !aheadLine.isEmpty {
                let (open, whole) = await aheadGate()
                guard open else { try? await Task.sleep(for: .seconds(1)); continue }
                guard inflight.isEmpty else { try? await Task.sleep(for: .milliseconds(100)); continue }
                let (file, url, px) = aheadLine.removeFirst()
                if px == nil, !whole {       // a document, and the phone has left Wi-Fi since it joined the line
                    aheadAsked.remove(MediaCache.key(file, px))
                } else if await MediaCache.source(file, url: url, maxPixel: px, dir: imageDir) == nil {
                    aheadAsked.remove(MediaCache.key(file, px))      // it failed: again when its post is next read
                }
            }
            aheadRunning = false
        }
    }

    private nonisolated static func decode(_ file: URL, maxPixel: CGFloat?) -> UIImage? {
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
        // here already, fetched ahead (a copy on the same disk takes no space or time)
        if (try? FileManager.default.copyItem(at: imageDir.appendingPathComponent(file.sha256), to: dest)) != nil { return dest }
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
        best.removeAllObjects()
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

/// An image from the server, cached by content hash. It asks for the size it's shown at;
/// while that loads it shows whatever is already in memory for it (or `placeholder`, say
/// the thumbnail the list showed), so opening something never starts from a blank box.
struct RemoteImage: View {
    @Environment(AppModel.self) private var model
    let file: FileRef?
    var maxPixel: CGFloat? = 800
    var contentMode: ContentMode = .fill
    var placeholder: FileRef? = nil
    /// `file` is a video: its first frame, made here (a video shared as it is has no poster)
    var still = false
    @State private var loaded: (key: String, image: UIImage)?
    @State private var failed = false

    private var key: String? { file.map { MediaCache.key($0, maxPixel, still: still) } }

    var body: some View {
        let exact = (loaded?.key == key ? loaded?.image : nil)
            ?? file.flatMap { MediaCache.shared.cached($0, maxPixel: maxPixel, still: still) }
        let shown = exact ?? MediaCache.shared.anyCached(file.map { still ? "\($0.sha256)-still" : $0.sha256 })
            ?? MediaCache.shared.anyCached(placeholder?.sha256)
        ZStack {
            if let shown {
                Image(uiImage: shown).resizable().aspectRatio(contentMode: contentMode)
            } else {
                Rectangle().fill(.quaternary)
                    .overlay {
                        if failed { Image(systemName: "photo").foregroundStyle(.secondary) }
                        else if file != nil { MarkLoader().controlSize(.small) }
                    }
            }
        }
        .task(id: key) {
            guard let file, let key, let api = model.api else { return }
            if exact != nil { return }
            let image = still ? await MediaCache.shared.still(file, url: api.media(file), maxPixel: maxPixel)
                              : await MediaCache.shared.image(file, url: api.url(file.url), maxPixel: maxPixel)
            if let image { loaded = (key, image) }
            failed = image == nil && shown == nil
        }
    }
}

extension API {
    /// Images to fetch ahead: (file, its link, the size it'll be shown at).
    func prefetchImages(_ files: [(FileRef?, CGFloat?)]) {
        let items = files.compactMap { f, px in f.map { ($0, url($0.url), px) } }
        guard !items.isEmpty else { return }
        Task { await MediaCache.shared.prefetch(items) }
    }
}
