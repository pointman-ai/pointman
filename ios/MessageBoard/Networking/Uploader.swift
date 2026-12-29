import AVFoundation
import PhotosUI
import SwiftUI
import UniformTypeIdentifiers

/// A movie from the photo library, copied somewhere we can read it.
struct PickedMovie: Transferable {
    let url: URL

    static var transferRepresentation: some TransferRepresentation {
        FileRepresentation(contentType: .movie) { SentTransferredFile($0.url) } importing: { received in
            let ext = received.file.pathExtension.isEmpty ? "mov" : received.file.pathExtension
            let dest = UploadScratch.file(ext)
            try FileManager.default.copyItem(at: received.file, to: dest)
            return PickedMovie(url: dest)
        }
    }
}

enum UploadError: LocalizedError {
    case unreadable
    var errorDescription: String? { "Couldn't read that file from the photo library." }
}

/// Text longer than a post holds goes as a file beside it (MB-1225).
enum LongText {
    /// The most characters core takes in a post's text (post_create.rs's TEXT_MAX), counted as it counts them.
    static let most = 40_000

    /// What stays in the box and what becomes a file, when typing or pasting took it from `old` to `new`: nil while it
    /// fits, and for a command, whose value may be a secret. Text pasted before or after your words leaves them there;
    /// anything else goes whole, with whoever it mentions still in the box, so they hear of it.
    static func split(from old: String, to new: String) -> (words: String, file: String)? {
        guard new.utf8.count > most else { return nil }
        let (was, now) = (Array(old.unicodeScalars), Array(new.unicodeScalars))
        guard now.count > most, new.first(where: { !$0.isWhitespace }) != "/" else { return nil }
        let added = now.count - was.count
        if !was.isEmpty, added > 1_000 {
            func text(_ s: ArraySlice<Unicode.Scalar>) -> String {
                var view = String.UnicodeScalarView()
                view.append(contentsOf: s)
                return String(view)
            }
            if now.starts(with: was) { return (old, text(now[was.count...])) }
            if now[added...].elementsEqual(was) { return (old, text(now[..<added])) }
        }
        var seen: [String] = []
        for m in new.matches(of: #/(?:^|\s)(@[A-Za-z0-9_\-]+)/#) where !seen.contains(String(m.1)) { seen.append(String(m.1)) }
        return (seen.joined(separator: " "), new)
    }
}

/// Photos and videos picked in the composer become board attachments: resized
/// or re-encoded on the phone, uploaded, then registered as an asset.
@MainActor
enum Uploader {
    static func start(_ item: PhotosPickerItem, api: API, into pending: Binding<[PendingUpload]>) {
        let isMovie = item.supportedContentTypes.contains { $0.conforms(to: .movie) }
        let upload = PendingUpload(name: isMovie ? "video.mp4" : "photo.jpg", kind: isMovie ? "video" : "image")
        pending.wrappedValue.append(upload)
        upload.restart = {
            upload.task = Task {
                do {
                    if isMovie {
                        let going = KeepGoing("Uploading a video")     // from the copy out of the library to the post
                        defer { going.end() }
                        guard let movie = try await item.loadTransferable(type: PickedMovie.self) else { throw UploadError.unreadable }
                        if Task.isCancelled {                          // removed while it was copied (MB-889)
                            try? FileManager.default.removeItem(at: movie.url)
                            throw CancellationError()
                        }
                        upload.result = try await video(movie.url, api: api, upload: upload)
                    } else {
                        guard let data = try await item.loadTransferable(type: Data.self) else { throw UploadError.unreadable }
                        upload.result = try await image(data, api: api, upload: upload)
                    }
                } catch {
                    upload.error = LoadFailure(error).message
                }
            }
        }
        upload.restart?()
    }

    /// An image pasted from the clipboard (the composer's Paste button): uploaded like a picked photo.
    static func start(imageData data: Data, api: API, into pending: Binding<[PendingUpload]>) {
        let upload = PendingUpload(name: "photo.jpg", kind: "image")
        pending.wrappedValue.append(upload)
        upload.restart = {
            upload.task = Task {
                do {
                    upload.result = try await image(data, api: api, upload: upload)
                } catch {
                    upload.error = LoadFailure(error).message
                }
            }
        }
        upload.restart?()
    }

    /// Text too long for a post (LongText), as a .txt beside it: every character, unchanged.
    static func start(text: String, api: API, into pending: Binding<[PendingUpload]>) {
        let name = "pasted-text-\(pending.wrappedValue.count + 1).txt"
        let upload = PendingUpload(name: name, kind: "document")
        pending.wrappedValue.append(upload)
        upload.restart = {
            upload.task = Task {
                do {
                    let data = Data(text.utf8)
                    let sha = try await api.upload(data, mime: "text/plain") { p in Task { @MainActor in upload.progress = p * 0.9 } }
                    upload.result = try await api.createAttachment(name: name, kind: "document", files: [
                        FileBody(role: "document", sha256: sha, name: name, mime: "text/plain", size: data.count,
                                 width: nil, height: nil, duration: nil),
                    ])
                } catch {
                    upload.error = LoadFailure(error).message
                }
            }
        }
        upload.restart?()
    }

    static func image(_ data: Data, api: API, upload: PendingUpload) async throws -> CreatedAttachment {
        guard let original = UIImage(data: data) else { throw UploadError.unreadable }
        let big = original.resized(maxPixel: 4096)
        upload.preview = original.resized(maxPixel: 240)
        let thumb = original.resized(maxPixel: 640)
        guard let bigData = big.jpegData(compressionQuality: 0.88), let thumbData = thumb.jpegData(compressionQuality: 0.8)
        else { throw UploadError.unreadable }
        let name = "photo-\(Self.stamp()).jpg"
        // URLSession says what's sent from its own queue: the ring moves on the main actor (as on the Mac)
        let sha = try await api.upload(bigData, mime: "image/jpeg") { p in Task { @MainActor in upload.progress = p * 0.9 } }
        let tsha = try await api.upload(thumbData, mime: "image/jpeg")
        return try await api.createAttachment(name: name, kind: "image", files: [
            FileBody(role: "image", sha256: sha, name: name, mime: "image/jpeg", size: bigData.count,
                     width: Int(big.pixelSize.width), height: Int(big.pixelSize.height), duration: nil),
            FileBody(role: "thumb", sha256: tsha, name: "thumb.jpg", mime: "image/jpeg", size: thumbData.count,
                     width: Int(thumb.pixelSize.width), height: Int(thumb.pixelSize.height), duration: nil),
        ])
    }

    /// A clip from the library (`url`: the app's own copy, PickedMovie's), as 1080p HEVC with a poster, read from disk
    /// as it goes up (MB-886: James's camera clips, several GB each, were mapped whole and "couldn't be opened").
    static func video(_ url: URL, api: API, upload: PendingUpload) async throws -> CreatedAttachment {
        let out = UploadScratch.file("mp4")
        defer {             // the copy and its 1080p one, whatever happens: Retry copies the clip again
            try? FileManager.default.removeItem(at: out)
            try? FileManager.default.removeItem(at: url)
        }
        let asset = AVURLAsset(url: url)
        let generator = AVAssetImageGenerator(asset: asset)
        generator.appliesPreferredTrackTransform = true
        generator.maximumSize = CGSize(width: 1600, height: 1600)
        let duration = try await asset.load(.duration).seconds
        let (cg, _) = try await generator.image(at: CMTime(seconds: min(1, duration / 2), preferredTimescale: 600))
        let poster = UIImage(cgImage: cg)
        upload.preview = poster.resized(maxPixel: 240)

        // 1080p HEVC keeps uploads reasonable on home Wi-Fi. One clip at a time through the encoder: the first is
        // made and on its way up while the next waits, not every clip part-made when the app leaves the screen.
        var videoURL = url
        if let export = AVAssetExportSession(asset: asset, presetName: AVAssetExportPresetHEVC1920x1080) {
            do {
                try await encoder.run { try await export.export(to: out, as: .mp4) }
                videoURL = UploadScratch.smaller(export: out, original: url)
            } catch {
                try Task.checkCancellation()     // removed (MB-889): not the original instead
                videoURL = url   // the original, then: it goes from disk too
            }
        }
        upload.progress = 0.15
        let bytes = try FileBytes(videoURL).count
        let size = try await AVURLAsset(url: videoURL).loadTracks(withMediaType: .video).first?.load(.naturalSize)
        let name = "video-\(Self.stamp()).\(videoURL.pathExtension.isEmpty ? "mp4" : videoURL.pathExtension)"
        let mime = videoURL.pathExtension.lowercased() == "mov" ? "video/quicktime" : "video/mp4"
        let sha = try await api.upload(file: videoURL, mime: mime) { p in Task { @MainActor in upload.progress = 0.15 + p * 0.8 } }
        guard let posterData = poster.jpegData(compressionQuality: 0.85),
              let thumbData = poster.resized(maxPixel: 640).jpegData(compressionQuality: 0.8) else { throw UploadError.unreadable }
        let psha = try await api.upload(posterData, mime: "image/jpeg")
        let tsha = try await api.upload(thumbData, mime: "image/jpeg")
        return try await api.createAttachment(name: name, kind: "video", files: [
            FileBody(role: "video", sha256: sha, name: name, mime: mime, size: bytes,
                     width: size.map { Int(abs($0.width)) }, height: size.map { Int(abs($0.height)) }, duration: duration),
            FileBody(role: "poster", sha256: psha, name: "poster.jpg", mime: "image/jpeg", size: posterData.count,
                     width: Int(poster.pixelSize.width), height: Int(poster.pixelSize.height), duration: nil),
            FileBody(role: "thumb", sha256: tsha, name: "thumb.jpg", mime: "image/jpeg", size: thumbData.count,
                     width: nil, height: nil, duration: nil),
        ])
    }

    /// The clips' exports, in turn (`video`).
    static let encoder = OneAtATime()

    private static func stamp() -> String {
        let f = DateFormatter()
        f.dateFormat = "HHmmss"
        return f.string(from: Date())
    }
}

/// Work that runs one at a time, in the order it asked: the next starts when the one before ends, however it ended.
@MainActor
final class OneAtATime {
    private var busy = false
    private var waiting: [CheckedContinuation<Void, Never>] = []

    func run<T>(_ work: () async throws -> T) async throws -> T {
        if busy { await withCheckedContinuation { waiting.append($0) } } else { busy = true }
        defer { if waiting.isEmpty { busy = false } else { waiting.removeFirst().resume() } }
        try Task.checkCancellation()        // removed while it waited (MB-889): it passes its turn on, unexported
        return try await work()
    }
}

/// While a video is on its way the phone doesn't lock by itself, and when the app leaves the screen iOS is asked for
/// time to finish (as long as iOS gives, which isn't long): a suspended app's export and upload stop (MB-886).
/// `end` when it's in or failed; the background time also ends by itself when iOS's is up.
@MainActor
final class KeepGoing {
    private static var going = 0
    private var task = UIBackgroundTaskIdentifier.invalid
    private var ended = false

    init(_ name: String) {
        Self.going += 1
        UIApplication.shared.isIdleTimerDisabled = true
        task = UIApplication.shared.beginBackgroundTask(withName: name) { [weak self] in
            MainActor.assumeIsolated { self?.endTask() }
        }
    }

    func end() {
        guard !ended else { return }
        ended = true
        Self.going -= 1
        if Self.going == 0 { UIApplication.shared.isIdleTimerDisabled = false }
        endTask()
    }

    private func endTask() {
        guard task != .invalid else { return }
        UIApplication.shared.endBackgroundTask(task)
        task = .invalid
    }
}

extension UIImage {
    var pixelSize: CGSize { CGSize(width: size.width * scale, height: size.height * scale) }

    func resized(maxPixel: CGFloat) -> UIImage {
        let px = pixelSize
        let factor = min(1, maxPixel / max(px.width, px.height))
        let target = CGSize(width: (px.width * factor).rounded(), height: (px.height * factor).rounded())
        let format = UIGraphicsImageRendererFormat()
        format.scale = 1
        return UIGraphicsImageRenderer(size: target, format: format).image { _ in
            draw(in: CGRect(origin: .zero, size: target))
        }
    }
}
