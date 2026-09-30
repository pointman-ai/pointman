import AppKit
import AVFoundation
import ImageIO
import Observation
import QuickLookThumbnailing
import SwiftUI
import UniformTypeIdentifiers

/// A file on its way into a post: shown as a chip in the composer while it uploads.
@MainActor
@Observable
final class PendingUpload: Identifiable {
    let id = UUID()
    let name: String
    let kind: String
    var preview: NSImage?
    var progress: Double = 0
    var result: CreatedAttachment?
    var error: String?
    init(name: String, kind: String) { self.name = name; self.kind = kind }
}

enum UploadError: LocalizedError {
    case unreadable(String)
    var errorDescription: String? {
        switch self { case .unreadable(let name): return "Couldn't read \(name)." }
    }
}

/// Files dropped on a thread, pasted or picked become board attachments, as the phone makes
/// them: photos resized to 4096 px JPEG with a 640 px thumbnail, videos re-encoded to 1080p HEVC
/// with a poster, PDFs and text as documents, anything else as a file with a Quick Look thumbnail.
@MainActor
enum Uploader {
    static func start(_ url: URL, api: API, into pending: Binding<[PendingUpload]>) {
        let type = UTType(filenameExtension: url.pathExtension) ?? .data
        let kind = kind(for: type)
        let upload = PendingUpload(name: url.lastPathComponent, kind: kind)
        pending.wrappedValue.append(upload)
        Task {
            let access = url.startAccessingSecurityScopedResource()
            defer { if access { url.stopAccessingSecurityScopedResource() } }
            do {
                switch kind {
                case "image": upload.result = try await image(url, api: api, upload: upload)
                case "video": upload.result = try await video(url, api: api, upload: upload)
                default: upload.result = try await file(url, kind: kind, type: type, api: api, upload: upload)
                }
            } catch {
                upload.error = error.localizedDescription
            }
        }
    }

    /// An image on the clipboard (a screenshot, say), written out as a PNG first.
    static func start(image: NSImage, api: API, into pending: Binding<[PendingUpload]>) {
        guard let tiff = image.tiffRepresentation, let rep = NSBitmapImageRep(data: tiff),
              let png = rep.representation(using: .png, properties: [:]) else { return }
        let url = FileManager.default.temporaryDirectory.appendingPathComponent("pasted-\(stamp()).png")
        guard (try? png.write(to: url)) != nil else { return }
        start(url, api: api, into: pending)
    }

    static func kind(for type: UTType) -> String {
        if type.conforms(to: .image) { return "image" }
        if type.conforms(to: .movie) || type.conforms(to: .video) { return "video" }
        if type.conforms(to: .pdf) || type.conforms(to: .text) || type.conforms(to: .sourceCode) { return "document" }
        if type.conforms(to: .usdz) { return "model" }
        return "other"
    }

    static func image(_ url: URL, api: API, upload: PendingUpload) async throws -> CreatedAttachment {
        let name = url.lastPathComponent
        let (bigData, bigSize, thumbData, thumbSize, preview) = try await Task.detached(priority: .userInitiated) {
            guard let src = CGImageSourceCreateWithURL(url as CFURL, nil),
                  let big = downsample(src, maxPixel: 4096), let thumb = downsample(src, maxPixel: 640),
                  let bigData = jpeg(big, quality: 0.88), let thumbData = jpeg(thumb, quality: 0.8)
            else { throw UploadError.unreadable(name) }
            return (bigData, CGSize(width: big.width, height: big.height), thumbData,
                    CGSize(width: thumb.width, height: thumb.height), downsample(src, maxPixel: 240))
        }.value
        upload.preview = preview.map { NSImage(cgImage: $0, size: .zero) }
        let jpgName = (name as NSString).deletingPathExtension + ".jpg"
        let sha = try await api.upload(bigData, mime: "image/jpeg") { p in Task { @MainActor in upload.progress = p * 0.9 } }
        let tsha = try await api.upload(thumbData, mime: "image/jpeg")
        upload.progress = 1
        return try await api.createAttachment(name: jpgName, kind: "image", files: [
            FileBody(role: "image", sha256: sha, name: jpgName, mime: "image/jpeg", size: bigData.count,
                     width: Int(bigSize.width), height: Int(bigSize.height), duration: nil),
            FileBody(role: "thumb", sha256: tsha, name: "thumb.jpg", mime: "image/jpeg", size: thumbData.count,
                     width: Int(thumbSize.width), height: Int(thumbSize.height), duration: nil),
        ])
    }

    static func video(_ url: URL, api: API, upload: PendingUpload) async throws -> CreatedAttachment {
        let asset = AVURLAsset(url: url)
        let generator = AVAssetImageGenerator(asset: asset)
        generator.appliesPreferredTrackTransform = true
        generator.maximumSize = CGSize(width: 1600, height: 1600)
        let duration = try await asset.load(.duration).seconds
        let (poster, _) = try await generator.image(at: CMTime(seconds: min(1, duration / 2), preferredTimescale: 600))
        upload.preview = NSImage(cgImage: poster, size: .zero)

        // 1080p HEVC keeps uploads reasonable from anywhere
        let out = FileManager.default.temporaryDirectory.appendingPathComponent("\(UUID().uuidString).mp4")
        var videoURL = url
        if let export = AVAssetExportSession(asset: asset, presetName: AVAssetExportPresetHEVC1920x1080) {
            do {
                try await export.export(to: out, as: .mp4)
                videoURL = out
            } catch {
                videoURL = url   // upload the original if the export isn't possible
            }
        }
        defer { try? FileManager.default.removeItem(at: out) }
        upload.progress = 0.15
        let data = try Data(contentsOf: videoURL, options: .alwaysMapped)   // big clips stay on disk, not in RAM
        let size = try await AVURLAsset(url: videoURL).loadTracks(withMediaType: .video).first?.load(.naturalSize)
        let base = (url.lastPathComponent as NSString).deletingPathExtension
        let ext = videoURL.pathExtension.isEmpty ? "mp4" : videoURL.pathExtension
        let name = "\(base).\(ext)"
        let mime = ext.lowercased() == "mov" ? "video/quicktime" : "video/mp4"
        let sha = try await api.upload(data, mime: mime) { p in Task { @MainActor in upload.progress = 0.15 + p * 0.8 } }
        let thumb = downsample(poster, maxPixel: 640)
        guard let posterData = jpeg(poster, quality: 0.85), let thumb, let thumbData = jpeg(thumb, quality: 0.8)
        else { throw UploadError.unreadable(url.lastPathComponent) }
        let psha = try await api.upload(posterData, mime: "image/jpeg")
        let tsha = try await api.upload(thumbData, mime: "image/jpeg")
        upload.progress = 1
        return try await api.createAttachment(name: name, kind: "video", files: [
            FileBody(role: "video", sha256: sha, name: name, mime: mime, size: data.count,
                     width: size.map { Int(abs($0.width)) }, height: size.map { Int(abs($0.height)) }, duration: duration),
            FileBody(role: "poster", sha256: psha, name: "poster.jpg", mime: "image/jpeg", size: posterData.count,
                     width: poster.width, height: poster.height, duration: nil),
            FileBody(role: "thumb", sha256: tsha, name: "thumb.jpg", mime: "image/jpeg", size: thumbData.count,
                     width: thumb.width, height: thumb.height, duration: nil),
        ])
    }

    /// PDFs, text, 3D and anything else: the file as it is, plus a Quick Look thumbnail.
    static func file(_ url: URL, kind: String, type: UTType, api: API, upload: PendingUpload) async throws -> CreatedAttachment {
        let name = url.lastPathComponent
        guard let data = try? Data(contentsOf: url, options: .alwaysMapped) else { throw UploadError.unreadable(name) }
        let mime = type.preferredMIMEType ?? "application/octet-stream"
        let thumb = await quickLookThumbnail(url)
        upload.preview = thumb.map { NSImage(cgImage: $0, size: .zero) }
        let role = switch kind {
        case "document": "document"
        case "model": "usdz"
        default: "file"
        }
        let sha = try await api.upload(data, mime: mime) { p in Task { @MainActor in upload.progress = p * 0.95 } }
        var files = [FileBody(role: role, sha256: sha, name: name, mime: mime, size: data.count,
                              width: nil, height: nil, duration: nil)]
        if let thumb, let thumbData = jpeg(thumb, quality: 0.8) {
            let tsha = try await api.upload(thumbData, mime: "image/jpeg")
            files.append(FileBody(role: "thumb", sha256: tsha, name: "thumb.jpg", mime: "image/jpeg", size: thumbData.count,
                                  width: thumb.width, height: thumb.height, duration: nil))
        }
        upload.progress = 1
        return try await api.createAttachment(name: name, kind: kind, files: files)
    }

    private static func quickLookThumbnail(_ url: URL) async -> CGImage? {
        let request = QLThumbnailGenerator.Request(fileAt: url, size: CGSize(width: 640, height: 640), scale: 1,
                                                   representationTypes: .thumbnail)
        return try? await QLThumbnailGenerator.shared.generateBestRepresentation(for: request).cgImage
    }

    nonisolated static func downsample(_ src: CGImageSource, maxPixel: CGFloat) -> CGImage? {
        let opts: [CFString: Any] = [kCGImageSourceCreateThumbnailFromImageAlways: true,
                                     kCGImageSourceCreateThumbnailWithTransform: true,
                                     kCGImageSourceThumbnailMaxPixelSize: maxPixel]
        return CGImageSourceCreateThumbnailAtIndex(src, 0, opts as CFDictionary)
    }

    nonisolated static func downsample(_ image: CGImage, maxPixel: CGFloat) -> CGImage? {
        guard let data = jpeg(image, quality: 0.95), let src = CGImageSourceCreateWithData(data as CFData, nil) else { return nil }
        return downsample(src, maxPixel: maxPixel)
    }

    nonisolated static func jpeg(_ image: CGImage, quality: CGFloat) -> Data? {
        let data = NSMutableData()
        guard let dest = CGImageDestinationCreateWithData(data, UTType.jpeg.identifier as CFString, 1, nil) else { return nil }
        CGImageDestinationAddImage(dest, image, [kCGImageDestinationLossyCompressionQuality: quality] as CFDictionary)
        return CGImageDestinationFinalize(dest) ? data as Data : nil
    }

    private static func stamp() -> String {
        let f = DateFormatter()
        f.dateFormat = "yyyyMMdd-HHmmss"
        return f.string(from: Date())
    }
}
