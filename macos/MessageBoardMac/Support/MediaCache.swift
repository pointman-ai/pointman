import AppKit
import AVFoundation
import Foundation
import ImageIO
import SwiftUI
import UniformTypeIdentifiers

// The Mac's copy of ios/MessageBoard/Networking/MediaCache.swift, with NSImage for UIImage.
// Keep the two in step: same rendition sizes, same on-disk layout, same prefetch rules.

/// The sizes the server resizes images to (`/media/...?w=`), matching server/renditions.py.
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

extension NSImage {
    /// Pixels on the long side, from the decoded bitmap (a rep's pixelsWide is scaled for the screen).
    var longSidePixels: CGFloat {
        guard let cg = cgImage(forProposedRect: nil, context: nil, hints: nil) else { return max(size.width, size.height) }
        return CGFloat(max(cg.width, cg.height))
    }
}

/// Media is content-addressed (sha256), so a file downloaded once is valid forever: images are
/// cached on disk and in memory by hash (and size); files opened in Quick Look or saved stay on disk.
actor MediaCache {
    static let shared = MediaCache()

    nonisolated(unsafe) private let memory = NSCache<NSString, NSImage>()
    /// the biggest image decoded so far for each file: shown while a sharper one loads
    nonisolated(unsafe) private let best = NSCache<NSString, NSImage>()
    private var inflight: [String: Task<NSImage?, Never>] = [:]
    private var prefetching = 0
    private var prefetchQueue: [(FileRef, URL, CGFloat?)] = []
    nonisolated let imageDir: URL
    let offlineDir: URL

    init() {
        // in folders of Pointman's own: out of the sandbox, Caches and Application Support are the whole Mac's
        let caches = FileManager.default.urls(for: .cachesDirectory, in: .userDomainMask)[0]
        imageDir = caches.appendingPathComponent("\(PairedBoard.folder())/images", isDirectory: true)
        let support = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
        offlineDir = support.appendingPathComponent("\(PairedBoard.folder())/offline", isDirectory: true)
        try? FileManager.default.createDirectory(at: imageDir, withIntermediateDirectories: true)
        try? FileManager.default.createDirectory(at: offlineDir, withIntermediateDirectories: true)
        memory.totalCostLimit = 400 * 1024 * 1024
        best.totalCostLimit = 200 * 1024 * 1024
    }

    /// `still`: a video's first frame made here (`still(_:url:maxPixel:)`), not the file itself.
    nonisolated static func key(_ file: FileRef, _ maxPixel: CGFloat?, still: Bool = false) -> String {
        "\(file.sha256)\(still ? "-still" : "")-\(Int(maxPixel ?? 0))"
    }

    /// Already in memory at this size: no waiting.
    nonisolated func cached(_ file: FileRef, maxPixel: CGFloat?, still: Bool = false) -> NSImage? {
        memory.object(forKey: MediaCache.key(file, maxPixel, still: still) as NSString)
    }

    /// The sharpest version of this file already in memory, at any size.
    nonisolated func anyCached(_ sha: String?) -> NSImage? {
        sha.flatMap { best.object(forKey: $0 as NSString) }
    }

    /// An image, downsampled to `maxPixel` on its long side (nil = full size).
    func image(_ file: FileRef, url: URL, maxPixel: CGFloat?, priority: TaskPriority = .userInitiated) async -> NSImage? {
        let key = MediaCache.key(file, maxPixel)
        if let hit = memory.object(forKey: key as NSString) { return hit }
        if let task = inflight[key] { return await task.value }
        let dir = imageDir
        let task = Task.detached(priority: priority) { () -> NSImage? in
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
    func still(_ file: FileRef, url: URL, maxPixel: CGFloat?) async -> NSImage? {
        let key = MediaCache.key(file, maxPixel, still: true)
        if let hit = memory.object(forKey: key as NSString) { return hit }
        if let task = inflight[key] { return await task.value }
        let made = imageDir.appendingPathComponent("\(file.sha256)-still")
        let task = Task.detached(priority: .userInitiated) { () -> NSImage? in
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

    private nonisolated func remember(_ image: NSImage, key: String, sha: String) {
        let px = image.longSidePixels
        let cost = Int(px * px * 4)
        memory.setObject(image, forKey: key as NSString, cost: cost)
        if let old = best.object(forKey: sha as NSString), old.longSidePixels >= px { return }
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

    /// Fetch images ahead of being shown, a few at a time and after anything on screen.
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
                self.prefetchDone()
            }
        }
    }

    private func prefetchDone() {
        prefetching -= 1
        pumpPrefetch()
    }

    private nonisolated static func decode(_ file: URL, maxPixel: CGFloat?) -> NSImage? {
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
        return NSImage(cgImage: cg, size: NSSize(width: cg.width, height: cg.height))
    }

    // MARK: files on disk (Quick Look, saving, 3D)

    nonisolated func offlineURL(for file: FileRef) -> URL {
        let support = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
        let ext = file.fileExtension.isEmpty ? "bin" : file.fileExtension
        return support.appendingPathComponent("\(PairedBoard.folder())/offline/\(file.sha256).\(ext)")
    }

    nonisolated func isOffline(_ file: FileRef) -> Bool {
        FileManager.default.fileExists(atPath: offlineURL(for: file).path)
    }

    /// Download a file (to hand to Quick Look, SceneKit or Save As).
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

    func sizes() -> (images: Int64, offline: Int64) {
        (MediaCache.folderSize(imageDir), MediaCache.folderSize(offlineDir))
    }

    /// The images, in memory and on disk, to be fetched again (View › Force Reload); files saved to open stay.
    func clearImages() {
        memory.removeAllObjects()
        best.removeAllObjects()
        try? FileManager.default.removeItem(at: imageDir)
        try? FileManager.default.createDirectory(at: imageDir, withIntermediateDirectories: true)
    }

    /// Settings › Advanced › Storage, as on iOS: the images, or everything with the files saved to open too.
    func clear(offline: Bool) {
        if offline { clear() } else { clearImages() }
    }

    func clear() {
        memory.removeAllObjects()
        best.removeAllObjects()
        for dir in [imageDir, offlineDir] {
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

/// An image from the server, cached by content hash. It asks for the size it's shown at; while
/// that loads it shows whatever is already in memory for it (or `placeholder`).
struct RemoteImage: View {
    @Environment(AppModel.self) private var model
    let file: FileRef?
    var maxPixel: CGFloat? = 800
    var contentMode: ContentMode = .fill
    var placeholder: FileRef? = nil
    /// `file` is a video: its first frame, made here (a video shared as it is has no poster)
    var still = false
    @State private var loaded: (key: String, image: NSImage)?
    @State private var failed = false

    private var key: String? { file.map { MediaCache.key($0, maxPixel, still: still) } }

    var body: some View {
        let exact = (loaded?.key == key ? loaded?.image : nil)
            ?? file.flatMap { MediaCache.shared.cached($0, maxPixel: maxPixel, still: still) }
        let shown = exact ?? MediaCache.shared.anyCached(file.map { still ? "\($0.sha256)-still" : $0.sha256 })
            ?? MediaCache.shared.anyCached(placeholder?.sha256)
        ZStack {
            if let shown {
                Image(nsImage: shown).resizable().interpolation(.high).aspectRatio(contentMode: contentMode)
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
